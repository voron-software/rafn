//! Local snapshot store.

use anyhow::{Context, Result};
use prost::Message;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::SystemTime;

use crate::comparison;
use crate::proto::benchmark::{
    statistic_mean_ns, statistic_median_ns, statistic_stddev_ns, timestamp_from_system_time,
    timestamp_to_millis,
};
use crate::proto::pb::{BenchmarkSet, PushResultsRequest};

use super::{Backend, CommitRange, TrendDataPoint, TrendQuery};

const SNAPSHOTS_DIR: &str = ".rafn/snapshots";

#[derive(Debug, Clone, Default)]
pub struct LocalBackend {
    root_override: Option<PathBuf>,
}

impl LocalBackend {
    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        Self {
            root_override: Some(root.into()),
        }
    }

    fn snapshots_dir(&self) -> PathBuf {
        self.root_override
            .as_ref()
            .map(|r| r.join(SNAPSHOTS_DIR))
            .unwrap_or_else(|| PathBuf::from(SNAPSHOTS_DIR))
    }

    fn snapshot_path(&self, commit: &str) -> PathBuf {
        self.snapshots_dir().join(format!("{commit}.pb"))
    }

    pub fn save(&self, commit: &str, benchmark_sets: &[BenchmarkSet]) -> Result<()> {
        let dir = self.snapshots_dir();
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Failed to create snapshot directory: {}", dir.display()))?;

        let path = self.snapshot_path(commit);
        let content = PushResultsRequest {
            benchmark_sets: benchmark_sets.to_vec(),
        }
        .encode_to_vec();
        std::fs::write(&path, content)
            .with_context(|| format!("Failed to write snapshot: {}", path.display()))?;

        Ok(())
    }

    pub fn load(&self, commit: &str) -> Result<Option<Vec<BenchmarkSet>>> {
        let path = self.snapshot_path(commit);
        if !path.exists() {
            return Ok(None);
        }
        let content = std::fs::read(&path)
            .with_context(|| format!("Failed to read snapshot: {}", path.display()))?;
        let request = PushResultsRequest::decode(content.as_slice()).with_context(|| {
            format!(
                "Failed to parse snapshot ({}): corrupt protobuf?",
                path.display()
            )
        })?;
        Ok(Some(request.benchmark_sets))
    }

    pub fn list_commits(&self) -> Result<Vec<(String, SystemTime)>> {
        let dir = self.snapshots_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }

        let mut entries: Vec<(String, SystemTime)> = std::fs::read_dir(&dir)
            .with_context(|| format!("Failed to read snapshot directory: {}", dir.display()))?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let path = entry.path();
                let name = path.file_name()?.to_str()?.to_owned();
                let commit = name.strip_suffix(".pb")?.to_owned();
                let mtime = entry.metadata().ok()?.modified().ok()?;
                Some((commit, mtime))
            })
            .collect();

        entries.sort_by_key(|(_, mtime)| *mtime);
        Ok(entries)
    }

    /// The most recently saved snapshot of a commit other than
    /// `current_commit`, with its commit. Only a fallback for when git cannot
    /// say which commits came before: save order need not follow history.
    pub fn previous_before(
        &self,
        current_commit: &str,
    ) -> Result<Option<(String, Vec<BenchmarkSet>)>> {
        let previous = self
            .list_commits()?
            .into_iter()
            .rev()
            .find(|(commit, _)| commit != current_commit);

        match previous {
            Some((commit, _)) => Ok(self.load(&commit)?.map(|sets| (commit, sets))),
            None => Ok(None),
        }
    }

    /// The first commit in `history` (newest first) that has a snapshot,
    /// with the snapshot.
    pub fn first_saved(&self, history: &[String]) -> Result<Option<(String, Vec<BenchmarkSet>)>> {
        for commit in history {
            if let Some(sets) = self.load(commit)? {
                return Ok(Some((commit.clone(), sets)));
            }
        }
        Ok(None)
    }
}

impl Backend for LocalBackend {
    async fn benchmarks_for_commit(&self, commit_sha: &str) -> Result<Vec<BenchmarkSet>> {
        self.load(commit_sha)?.ok_or_else(|| {
            anyhow::Error::new(crate::store::MissingSnapshot(format!(
                "No local snapshot found for commit '{commit_sha}'. \
                 Run `rafn bench` on that commit first."
            )))
        })
    }

    async fn commit_range(&self, commits: &[String]) -> Result<CommitRange> {
        Ok(CommitRange::Local {
            backend: self.clone(),
            commits: VecDeque::from(commits.to_vec()),
        })
    }

    async fn trend(&self, query: TrendQuery) -> Result<Vec<TrendDataPoint>> {
        let mut data_points = Vec::new();

        for (commit, mtime) in &self.list_commits()? {
            let benchmark_sets = match self.load(commit)? {
                Some(b) => b,
                None => continue,
            };
            let fallback_timestamp_ms = timestamp_to_millis(&timestamp_from_system_time(*mtime));

            for set in benchmark_sets {
                let timestamp_ms = set
                    .run_started_at
                    .as_ref()
                    .map(timestamp_to_millis)
                    .unwrap_or(fallback_timestamp_ms);
                for bench in set.benchmarks {
                    if let Some(ref name) = query.benchmark_name
                        && bench.name != *name
                    {
                        continue;
                    }
                    let Some(mean_ns) = statistic_mean_ns(&bench) else {
                        continue;
                    };
                    let median_ns = statistic_median_ns(&bench);
                    let stddev_ns = statistic_stddev_ns(&bench);
                    data_points.push(TrendDataPoint {
                        benchmark_name: bench.name,
                        commit_sha: commit.clone(),
                        timestamp: timestamp_ms,
                        mean_ns,
                        median_ns,
                        stddev_ns,
                    });
                }
            }
        }

        // Oldest first, keeping each benchmark's newest `limit` points, as the
        // cloud's trend query does.
        data_points.sort_by_key(|point| point.timestamp);
        let mut kept_per_benchmark: HashMap<String, u32> = HashMap::new();
        let mut kept = Vec::with_capacity(data_points.len());
        for point in data_points.into_iter().rev() {
            let count = kept_per_benchmark
                .entry(point.benchmark_name.clone())
                .or_default();
            if *count < query.limit {
                *count += 1;
                kept.push(point);
            }
        }
        kept.reverse();
        Ok(kept)
    }

    async fn compare_commits(
        &self,
        base: &str,
        head: &str,
        threshold_pct: f64,
    ) -> Result<comparison::Report> {
        let base_sets = self
            .benchmarks_for_commit(base)
            .await
            .context("Cannot read the base commit")?;
        let head_sets = self
            .benchmarks_for_commit(head)
            .await
            .context("Cannot read the head commit")?;

        Ok(comparison::compare(
            &comparison::series::flatten_series(&base_sets),
            &comparison::series::flatten_series(&head_sets),
            threshold_pct,
        ))
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Context;

    use super::*;
    use crate::config::RepositoryRef;
    use crate::proto::benchmark::{
        benchmark_record, benchmark_set, metric_statistics, statistic_mean_ns,
    };

    fn test_repository() -> RepositoryRef {
        RepositoryRef {
            forge: "github.com".to_string(),
            owner: "test".to_string(),
            repository: "repo".to_string(),
        }
    }

    fn make_set(name: &str, mean_ns: f64) -> BenchmarkSet {
        benchmark_set(
            &test_repository(),
            "abc123",
            None,
            "run-1".to_string(),
            prost_types::Timestamp::default(),
            "rust",
            "criterion",
            vec![benchmark_record(
                name.to_string(),
                metric_statistics(mean_ns, 0.0, 0.0, 0.0, 0.0, None),
            )],
        )
    }

    #[test]
    fn test_save_load_roundtrip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());

        let benches = vec![make_set("foo", 1_000_000.0)];
        store.save("abc123", &benches)?;

        let loaded = store.load("abc123")?.context("expected a snapshot")?;
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].benchmarks[0].name, "foo");
        Ok(())
    }

    #[test]
    fn test_load_missing_returns_none() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());
        let result = store.load("nonexistent")?;
        assert!(result.is_none());
        Ok(())
    }

    #[test]
    fn test_previous_before_picks_correct_commit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());

        store.save("commit1", &[make_set("a", 1.0)])?;
        std::thread::sleep(std::time::Duration::from_millis(10));
        store.save("commit2", &[make_set("a", 2.0)])?;

        let (commit, prev) = store
            .previous_before("commit2")?
            .context("expected a previous commit")?;
        assert_eq!(commit, "commit1");
        assert_eq!(statistic_mean_ns(&prev[0].benchmarks[0]), Some(1.0));
        Ok(())
    }

    #[test]
    fn first_saved_follows_history_order_not_save_order() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());

        store.save("parent", &[make_set("a", 1.0)])?;
        std::thread::sleep(std::time::Duration::from_millis(10));
        // Saved later, but on another branch: not in the history below.
        store.save("other-branch", &[make_set("a", 9.0)])?;

        let history = ["head", "unsaved", "parent", "grandparent"].map(String::from);
        let (commit, sets) = store
            .first_saved(&history)?
            .context("expected a saved ancestor")?;
        assert_eq!(commit, "parent");
        assert_eq!(statistic_mean_ns(&sets[0].benchmarks[0]), Some(1.0));
        Ok(())
    }

    #[test]
    fn first_saved_is_none_without_a_saved_commit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());
        store.save("elsewhere", &[make_set("a", 1.0)])?;

        assert!(store.first_saved(&["head".to_string()])?.is_none());
        Ok(())
    }

    #[test]
    fn test_previous_before_no_other_commit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());

        store.save("only", &[make_set("a", 1.0)])?;
        let prev = store.previous_before("only")?;
        assert!(prev.is_none());
        Ok(())
    }

    #[test]
    fn test_list_commits_empty_dir() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());
        let commits = store.list_commits()?;
        assert!(commits.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn test_trend_filters_by_benchmark_name() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());

        store.save(
            "commit1",
            &[make_set("kept", 1.0), make_set("filtered", 2.0)],
        )?;

        let points = store
            .trend(TrendQuery {
                benchmark_name: Some("kept".to_string()),
                limit: 50,
            })
            .await?;

        assert_eq!(points.len(), 1);
        assert_eq!(points[0].benchmark_name, "kept");
        Ok(())
    }

    #[tokio::test]
    async fn test_trend_keeps_each_benchmarks_newest_points_up_to_the_limit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());

        store.save("older", &[make_set("a", 1.0), make_set("b", 1.0)])?;
        std::thread::sleep(std::time::Duration::from_millis(10));
        store.save("newer", &[make_set("a", 2.0), make_set("b", 2.0)])?;

        let points = store
            .trend(TrendQuery {
                benchmark_name: None,
                limit: 1,
            })
            .await?;

        let mut kept: Vec<(&str, &str)> = points
            .iter()
            .map(|p| (p.benchmark_name.as_str(), p.commit_sha.as_str()))
            .collect();
        kept.sort();
        assert_eq!(kept, [("a", "newer"), ("b", "newer")]);
        Ok(())
    }

    #[tokio::test]
    async fn test_compare_commits_over_two_snapshots() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());

        store.save("base", &[make_set("foo", 1_000_000.0)])?;
        store.save("head", &[make_set("foo", 1_100_000.0)])?;

        let report = store.compare_commits("base", "head", 5.0).await?;

        assert_eq!(report.comparisons.len(), 1);
        assert_eq!(report.summary.regressed, 1);
        assert!(report.summary.has_regressions);
        Ok(())
    }

    #[tokio::test]
    async fn test_compare_commits_missing_snapshot_errors() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalBackend::with_root(dir.path());
        store.save("base", &[make_set("foo", 1_000_000.0)])?;

        let error = store
            .compare_commits("base", "missing", 5.0)
            .await
            .err()
            .context("expected an error")?;
        assert!(
            error
                .downcast_ref::<crate::store::MissingSnapshot>()
                .is_some()
        );
        Ok(())
    }
}
