//! Picks `rafn bisect`'s good commit from stored benchmark history when
//! `--good` is omitted.
//!
//! Stored numbers usually come from another machine, so they only suggest
//! where to start: bisect still benchmarks both endpoints itself before it
//! searches between them.

use anyhow::{Context, Result, bail};
use tracing::info;

use super::{average_runs, filter_series};
use crate::comparison::{self, SeriesMean};
use crate::env::git;
use crate::store::{self, Backend, MissingSnapshot};

/// How many first-parent commits are searched. Each one costs a request with
/// the cloud backend.
const SEARCH_LIMIT: usize = 200;

/// The newest first-parent ancestor of `bad` whose stored results are faster
/// by more than `threshold_pct` than the ones stored nearest `bad`.
pub(super) async fn pick_good(
    bad: &str,
    benchmark_filter: Option<&str>,
    threshold_pct: f64,
) -> Result<String> {
    let backend = store::selected_backend()
        .await
        .context("Cannot read stored history to pick a good commit; pass --good")?;
    let history = git::first_parent_history(bad, SEARCH_LIMIT)
        .with_context(|| format!("Cannot list the ancestors of {bad}; pass --good"))?;
    info!("Looking for a good commit in stored benchmark history");

    let picked = search(&backend, &history, benchmark_filter, threshold_pct)
        .await
        .context("Failed to read stored history to pick a good commit; pass --good")?;
    match picked {
        Pick::Found { good, reference } => {
            info!(
                "Picked good commit {}: its stored results are faster than those of {}",
                git::short_sha(&good),
                git::short_sha(&reference)
            );
            Ok(good)
        }
        Pick::NothingFaster { reference } => bail!(
            "No stored results among the last {} commits are more than {threshold_pct:.1}% \
             faster than those of {}{}. Pass --good to choose a commit yourself",
            history.len(),
            git::short_sha(&reference),
            shallow_note(),
        ),
        Pick::NoResults => bail!(
            "No stored benchmark results match among the last {} commits{}. \
             Pass --good to choose a commit yourself",
            history.len(),
            shallow_note(),
        ),
    }
}

fn shallow_note() -> &'static str {
    if git::is_shallow() {
        " (this is a shallow clone; `git fetch --unshallow` gets the rest)"
    } else {
        ""
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Pick {
    Found {
        good: String,
        /// The commit whose stored results stood in for the bad commit's.
        reference: String,
    },
    NothingFaster {
        reference: String,
    },
    NoResults,
}

/// `history` is newest first and starts at the bad commit.
async fn search(
    backend: &impl Backend,
    history: &[String],
    benchmark_filter: Option<&str>,
    threshold_pct: f64,
) -> Result<Pick> {
    let mut reference: Option<(&String, Vec<SeriesMean>)> = None;
    for commit in history {
        let series = stored_series(backend, commit, benchmark_filter).await?;
        if series.is_empty() {
            continue;
        }
        let Some((reference_commit, slow)) = &reference else {
            reference = Some((commit, series));
            continue;
        };
        if comparison::compare(&series, slow, threshold_pct)
            .summary
            .has_regressions
        {
            return Ok(Pick::Found {
                good: commit.clone(),
                reference: (*reference_commit).clone(),
            });
        }
    }
    Ok(match reference {
        Some((commit, _)) => Pick::NothingFaster {
            reference: commit.clone(),
        },
        None => Pick::NoResults,
    })
}

/// The means stored for `commit`, averaged over its runs. Empty when it has
/// no stored results.
async fn stored_series(
    backend: &impl Backend,
    commit: &str,
    benchmark_filter: Option<&str>,
) -> Result<Vec<SeriesMean>> {
    let sets = match backend.benchmarks_for_commit(commit).await {
        Ok(sets) => sets,
        Err(err) if err.is::<MissingSnapshot>() => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut series = filter_series(comparison::series::flatten_series(&sets), benchmark_filter);
    // Runs of one commit may name different branches, which would keep them
    // apart when averaging.
    for s in &mut series {
        s.key.branch.clear();
    }
    Ok(average_runs(vec![series]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RepositoryRef;
    use crate::proto::benchmark::{benchmark_record, benchmark_set, metric_statistics};
    use crate::proto::pb::BenchmarkSet;
    use crate::store::LocalBackend;

    fn run_on(branch: &str, benchmarks: &[(&str, f64)]) -> BenchmarkSet {
        benchmark_set(
            &RepositoryRef::unpublished(),
            "commit",
            Some(branch.to_string()),
            "run".to_string(),
            prost_types::Timestamp::default(),
            "rust",
            "criterion",
            benchmarks
                .iter()
                .map(|(name, mean)| {
                    benchmark_record(
                        name.to_string(),
                        metric_statistics(*mean, 0.0, 0.0, 0.0, 0.0, None),
                    )
                })
                .collect(),
        )
    }

    /// Searches a history, newest first, given as each commit's stored runs.
    async fn pick(history: &[&[BenchmarkSet]], filter: Option<&str>) -> Result<Pick> {
        let dir = tempfile::tempdir()?;
        let backend = LocalBackend::with_root(dir.path());
        let mut commits = Vec::new();
        for (i, runs) in history.iter().enumerate() {
            let commit = format!("c{i}");
            if !runs.is_empty() {
                backend.save(&commit, runs)?;
            }
            commits.push(commit);
        }
        search(&backend, &commits, filter, 5.0).await
    }

    fn found(good: &str, reference: &str) -> Pick {
        Pick::Found {
            good: good.to_string(),
            reference: reference.to_string(),
        }
    }

    #[tokio::test]
    async fn picks_the_newest_commit_beyond_the_threshold() -> Result<()> {
        let picked = pick(
            &[
                &[run_on("main", &[("a", 200.0)])],
                &[run_on("main", &[("a", 196.0)])],
                &[run_on("main", &[("a", 100.0)])],
                &[run_on("main", &[("a", 50.0)])],
            ],
            None,
        )
        .await?;
        assert_eq!(picked, found("c2", "c0"));
        Ok(())
    }

    #[tokio::test]
    async fn commits_without_results_are_passed_over() -> Result<()> {
        let picked = pick(
            &[
                &[],
                &[run_on("main", &[("a", 200.0)])],
                &[],
                &[run_on("main", &[("a", 100.0)])],
            ],
            None,
        )
        .await?;
        assert_eq!(picked, found("c3", "c1"));
        Ok(())
    }

    #[tokio::test]
    async fn only_filtered_benchmarks_count() -> Result<()> {
        let picked = pick(
            &[
                &[run_on("main", &[("parse", 200.0), ("encode", 200.0)])],
                &[run_on("main", &[("parse", 200.0), ("encode", 100.0)])],
                &[run_on("main", &[("parse", 100.0), ("encode", 100.0)])],
            ],
            Some("parse"),
        )
        .await?;
        assert_eq!(picked, found("c2", "c0"));
        Ok(())
    }

    #[tokio::test]
    async fn runs_of_one_commit_are_averaged_across_branches() -> Result<()> {
        // Neither the first nor the last run of c0 alone decides: both
        // commits average 150.
        let picked = pick(
            &[
                &[
                    run_on("main", &[("a", 100.0)]),
                    run_on("topic", &[("a", 200.0)]),
                ],
                &[run_on("main", &[("a", 150.0)])],
            ],
            None,
        )
        .await?;
        assert_eq!(
            picked,
            Pick::NothingFaster {
                reference: "c0".to_string()
            }
        );
        Ok(())
    }

    #[tokio::test]
    async fn no_matching_results_are_told_apart_from_nothing_faster() -> Result<()> {
        let history: &[&[BenchmarkSet]] = &[&[run_on("main", &[("a", 200.0)])], &[]];
        assert_eq!(pick(history, Some("other")).await?, Pick::NoResults);
        assert_eq!(
            pick(history, None).await?,
            Pick::NothingFaster {
                reference: "c0".to_string()
            }
        );
        Ok(())
    }
}
