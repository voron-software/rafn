//! `rafn bench` — run benchmarks, save a local snapshot, show regressions.
//!
//! Results are compared with the snapshot of the nearest earlier commit on the
//! first-parent history, so the comparison follows git, not the order runs
//! happened in. Nothing is uploaded here; `rafn push` does that.

use anyhow::{Result, bail};
use clap::Args;
use std::path::PathBuf;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::config::{Config, EffectiveConfig, RepoConfig, RepositoryRef};
use crate::env::{ci, git};
use crate::ingest::discovery;
use crate::proto::benchmark::timestamp_now;
use crate::proto::pb::BenchmarkSet;
use crate::runner::framework;
use crate::{comparison, ingest, runner, store};

#[derive(Args, Debug)]
pub struct BenchCommand {
    /// Commit: a SHA, abbreviated hash, branch, tag or other commit-ish
    /// (auto-detected from git if not specified). Results are saved as this
    /// commit's snapshot even with uncommitted changes
    #[arg(long, env = "RAFN_COMMIT")]
    commit: Option<String>,

    /// Branch name (auto-detected from git if not specified)
    #[arg(long, env = "RAFN_BRANCH")]
    branch: Option<String>,

    /// Results directory (auto-detected based on framework)
    #[arg(long)]
    results_dir: Option<PathBuf>,

    /// Regression threshold percentage (overrides rafn.toml [bench].threshold)
    #[arg(long)]
    threshold: Option<f64>,

    /// Show regressions but do not exit non-zero on regression
    #[arg(long)]
    no_fail: bool,

    /// Arguments passed to the detected benchmark framework command
    #[arg(last = true)]
    args: Vec<String>,
}

impl BenchCommand {
    pub async fn execute(self) -> Result<()> {
        let user_config = Config::load()?;
        let repo_config = RepoConfig::load()?;
        let effective = EffectiveConfig::resolve(&repo_config, &user_config);

        let threshold = self.threshold.unwrap_or(effective.bench_threshold);
        comparison::validate_threshold_pct(threshold)?;
        // Snapshots work without a repository identity; `rafn push` asks for
        // one when it uploads them.
        let repository = effective
            .repository
            .clone()
            .unwrap_or_else(RepositoryRef::unpublished);

        let framework_config = framework::detect_framework(&self.args)?;

        info!(
            "Detected {} benchmark framework",
            framework_config.framework
        );

        framework_config.results_strategy.ensure_dir()?;

        for command in &framework_config.commands {
            info!("Running: {}", command.display());
            let result = runner::run_benchmark(command)?;

            if !result.exit_status.success() {
                let bench_exit = result.exit_status.code().unwrap_or(1);
                runner::replay_stderr_on_failure(&result.stderr);
                error!("Benchmark command exited with code {bench_exit}");
                std::process::exit(bench_exit);
            }
        }

        let discovered = discovery::discover_results(
            &framework_config.results_strategy,
            self.results_dir.as_deref(),
        )?;

        if discovered.is_empty() {
            error!("No benchmark results found");
            std::process::exit(1);
        }

        info!("Found {} benchmark result(s)", discovered.len());

        // An explicit commit is the user saying which commit these results
        // belong to, so it is saved even from a modified working tree.
        let commit_given = self.commit.is_some();
        let (commit, branch) = git::GitInfo::resolve(self.commit, self.branch);
        let commit = commit?.to_string();
        let dirty = repo_config
            .project_root
            .as_deref()
            .and_then(git::has_uncommitted_changes)
            .unwrap_or(false);
        // Results of uncommitted code are not results of the commit: saving
        // them under it would make them the baseline for the next commit. CI
        // checkouts are kept as they are, even when the build touched a
        // tracked file such as a lockfile.
        let save = !dirty || commit_given || is_ci();
        let run_uuid = Uuid::new_v4().to_string();
        let run_started_at = timestamp_now();

        let mut benchmark_sets = ingest::parse_discovered(
            &discovered,
            &repository,
            &commit,
            branch.as_deref(),
            &run_uuid,
            run_started_at,
        )?;

        if benchmark_sets.is_empty() {
            bail!("No benchmarks could be parsed from discovered result files");
        }
        for source in benchmark_sets
            .iter_mut()
            .filter_map(|set| set.source.as_mut())
        {
            source.dirty = dirty;
        }

        ci::annotate(&mut benchmark_sets, git::commit_subject(&commit));

        let local_store = store::local_backend(&repo_config);
        let short = git::short_sha(&commit);
        if save {
            local_store.save(&commit, &benchmark_sets)?;
            info!("Saved snapshot of {short}");
        } else {
            warn!(
                "Uncommitted changes: compared, but not saved as {short}'s snapshot. \
                 Commit and run `rafn bench` again to save, or pass --commit to save anyway."
            );
        }

        let Some((base_commit, prev_benches)) = baseline(&local_store, &commit, save)? else {
            if save {
                info!("No snapshot of an earlier commit to compare with yet.");
            } else {
                info!(
                    "No snapshot of {short} or an earlier commit to compare with. To record \
                     one: `git stash && rafn bench && git stash pop`."
                );
            }
            return Ok(());
        };

        info!("Comparing with {}", git::short_sha(&base_commit));
        let base_series = comparison::series::flatten_series(&prev_benches);
        let head_series = comparison::series::flatten_series(&benchmark_sets);
        let mut regressed = false;
        if base_series.is_empty() && head_series.is_empty() {
            info!("No common benchmarks with previous snapshot.");
        } else {
            let report = comparison::compare(&base_series, &head_series, threshold);
            comparison::report::print_report(&report);
            regressed = report.summary.has_regressions;
            if regressed {
                error!("✗ Regression detected (threshold: {threshold:.1}%)");
            }
        }

        if regressed && !self.no_fail {
            std::process::exit(1);
        }

        Ok(())
    }
}

/// The snapshot to compare a run of `commit` with: the nearest first-parent
/// ancestor with a snapshot, or `commit`'s own snapshot when this run was not
/// saved (uncommitted changes are compared with the commit they started from).
/// Falls back to the most recently saved other commit when git cannot walk
/// the history, or when a shallow clone's history holds no saved commit.
fn baseline(
    local_store: &store::LocalBackend,
    commit: &str,
    saved: bool,
) -> Result<Option<(String, Vec<BenchmarkSet>)>> {
    if let Some(history) = git::first_parent_history(commit, git::ANCESTOR_SEARCH_LIMIT) {
        let skip = usize::from(saved);
        let found = local_store.first_saved(history.get(skip..).unwrap_or_default())?;
        if found.is_some() || !git::is_shallow() {
            return Ok(found);
        }
    }
    if !saved && let Some(sets) = local_store.load(commit)? {
        return Ok(Some((commit.to_string(), sets)));
    }
    local_store.previous_before(commit)
}

/// Whether this runs in CI, by the `CI` variable most CI systems set.
fn is_ci() -> bool {
    std::env::var("CI").is_ok_and(|value| !matches!(value.trim(), "" | "0" | "false"))
}
