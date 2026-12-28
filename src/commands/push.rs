//! `rafn push` — upload local snapshots to the rafn cloud service.
//!
//! Pushing always means the cloud, whatever `[backend] type = "auto"` would
//! read from, so it needs a credential. When `[backend] type = "local"` is set
//! in `rafn.toml`, this command is a no-op (snapshots are meant to stay local).
//! `rafn push --all` uploads every local snapshot, which is how a project that
//! started locally moves its history to the cloud.

use anyhow::{Context as _, Result, bail};
use clap::Args;
use tracing::{error, info, warn};

use crate::config::{BackendType, Config, EffectiveConfig, RepoConfig, RepositoryRef};
use crate::env::git;
use crate::proto::pb::BenchmarkSet;
use crate::store::{self, remote::is_unavailable};

#[derive(Args, Debug)]
pub struct PushCommand {
    /// Commit to push: a SHA, abbreviated hash, branch, tag or other
    /// commit-ish (auto-detected from git if not specified).
    /// Push all stored snapshots with --all.
    #[arg(long, env = "RAFN_COMMIT")]
    commit: Option<String>,

    /// Push every stored snapshot, not just the current commit
    #[arg(long)]
    all: bool,

    /// Parse and validate but do not submit
    #[arg(long)]
    dry_run: bool,
}

impl PushCommand {
    pub async fn execute(self) -> Result<()> {
        let repo_config = RepoConfig::load()?;

        if repo_config.backend.backend_type == BackendType::Local {
            info!(
                "rafn.toml sets `type = \"local\"` under [backend], so snapshots stay on \
                 this machine. To upload them, remove that line, set RAFN_API_KEY, and run \
                 `rafn push --all`."
            );
            return Ok(());
        }
        let user_config = Config::load().unwrap_or_default();
        let repository = EffectiveConfig::resolve(&repo_config, &user_config).repository;

        let local_store = store::local_backend(&repo_config);
        // Built up front so a missing credential or bad API URL fails before
        // any work is done, but skipped on --dry-run, which never contacts the
        // service and so should not demand credentials (or fetch a GitHub
        // Actions OIDC token).
        let remote = if self.dry_run {
            None
        } else {
            Some(store::remote_backend_for_push(repo_config).await?)
        };

        // Collect the commits to push.
        let commits: Vec<String> = if self.all {
            local_store
                .list_commits()?
                .into_iter()
                .map(|(commit, _)| commit)
                .collect()
        } else {
            let commit = match self.commit {
                Some(rev) => git::resolve_commit(&rev)?,
                None => git::detect_git_info().commit_sha.ok_or_else(|| {
                    anyhow::anyhow!("Could not detect commit SHA. Use --commit or set RAFN_COMMIT")
                })?,
            };
            vec![commit.to_string()]
        };

        if commits.is_empty() {
            info!("No snapshots found to push.");
            return Ok(());
        }

        if self.dry_run {
            info!("Dry run — snapshots will not be submitted.");
        }

        if let Some(remote) = &remote {
            info!("Pushing to {}", remote.endpoint());
        }

        let mut total_submitted = 0u32;
        let mut failed_commits = Vec::new();
        for commit in &commits {
            let benchmark_sets = match local_store.load(commit)? {
                Some(b) => with_repository(b, repository.as_ref())?,
                None => {
                    warn!("No snapshot found for commit {commit}, skipping");
                    continue;
                }
            };
            let benchmark_count: usize =
                benchmark_sets.iter().map(|set| set.benchmarks.len()).sum();

            info!(
                "Pushing snapshot for {commit} ({} benchmark sets, {} benchmarks)",
                benchmark_sets.len(),
                benchmark_count
            );

            if let Some(remote) = &remote {
                match remote.push(benchmark_sets).await {
                    Ok(count) => {
                        total_submitted += count;
                        info!("Submitted snapshot for {commit} ({count} pushed)");
                    }
                    // Every other snapshot would wait for the same answer.
                    Err(e) if is_unavailable(&e) => {
                        return Err(e.context(format!(
                            "Could not push {commit}. Snapshots not pushed yet are kept \
                             on this machine; run `rafn push` again later"
                        )));
                    }
                    Err(e) => {
                        error!("Error pushing {commit}: {e:#}");
                        failed_commits.push(commit.clone());
                    }
                }
            } else {
                info!("Skipped snapshot for {commit} (dry run)");
            }
        }

        if !self.dry_run {
            info!("Total benchmarks submitted: {total_submitted}");
        }

        if !failed_commits.is_empty() {
            bail!(
                "Failed to push {} snapshot(s): {}",
                failed_commits.len(),
                failed_commits.join(", ")
            );
        }

        Ok(())
    }
}

/// Fill in the repository identity of sets recorded without one (see
/// [`RepositoryRef::unpublished`]). Sets that name a repository keep it.
fn with_repository(
    mut sets: Vec<BenchmarkSet>,
    repository: Option<&RepositoryRef>,
) -> Result<Vec<BenchmarkSet>> {
    for source in sets.iter_mut().filter_map(|set| set.source.as_mut()) {
        if !RepositoryRef::is_unpublished_source(source) {
            continue;
        }
        let repository = repository.context(
            "These snapshots were taken without a repository identity. Add a git remote \
             named origin, or set [project.repository] in rafn.toml, then push again.",
        )?;
        source.forge.clone_from(&repository.forge);
        source.owner.clone_from(&repository.owner);
        source.repository.clone_from(&repository.repository);
    }
    Ok(sets)
}

#[cfg(test)]
mod tests {
    use anyhow::Result;

    use super::*;
    use crate::proto::benchmark::benchmark_set;

    fn repository(owner: &str) -> RepositoryRef {
        RepositoryRef {
            forge: "github.com".to_string(),
            owner: owner.to_string(),
            repository: "widgets".to_string(),
        }
    }

    fn set_for(repository: &RepositoryRef) -> BenchmarkSet {
        benchmark_set(
            repository,
            "3aa1aaeb3bda42cee1be288ae596b3b6c5e2d98a",
            None,
            "run".to_string(),
            prost_types::Timestamp::default(),
            "rust",
            "criterion",
            Vec::new(),
        )
    }

    fn owner(set: &BenchmarkSet) -> Option<&str> {
        set.source.as_ref().map(|source| source.owner.as_str())
    }

    #[test]
    fn fills_in_the_repository_of_unpublished_sets() -> Result<()> {
        let sets = vec![set_for(&RepositoryRef::unpublished())];
        let sets = with_repository(sets, Some(&repository("acme")))?;
        assert_eq!(sets.first().and_then(owner), Some("acme"));
        Ok(())
    }

    #[test]
    fn keeps_the_repository_a_set_already_names() -> Result<()> {
        let sets = vec![set_for(&repository("recorded"))];
        let sets = with_repository(sets, Some(&repository("configured")))?;
        assert_eq!(sets.first().and_then(owner), Some("recorded"));
        Ok(())
    }

    #[test]
    fn refuses_unpublished_sets_without_a_repository() {
        let sets = vec![set_for(&RepositoryRef::unpublished())];
        assert!(with_repository(sets, None).is_err());
    }
}
