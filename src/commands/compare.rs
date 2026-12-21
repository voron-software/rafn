//! `rafn compare` — compare benchmarks between two commits.
//!
//! With `[backend] type = "local"` (rafn.toml) snapshots are read from the
//! local store. With `[backend] type = "cloud"` (default) the rafn cloud
//! service is queried.
//!
//! Exit codes are part of the contract, so scripts and CI can act on the
//! outcome without parsing output (see [`CompareExit`]).

use std::process::ExitCode;

use anyhow::{Context as _, Result};
use clap::Args;
use tracing::{error, info};

use crate::comparison::{self, Report};
use crate::config::{Config, EffectiveConfig, RepoConfig, Storage};
use crate::env::git;
use crate::store::{self, Backend, MissingSnapshot, RemoteBackend, SelectedBackend};

#[derive(Args, Debug)]
pub struct CompareCommand {
    /// Base commit: a SHA, abbreviated hash, branch, tag or other commit-ish
    #[arg(long)]
    base: String,

    /// Head commit: a SHA, abbreviated hash, branch, tag or other commit-ish
    #[arg(long)]
    head: String,

    /// Regression threshold percentage (overrides rafn.toml [bench].threshold)
    #[arg(long)]
    threshold: Option<f64>,

    /// Show regressions but do not exit non-zero on regression
    #[arg(long)]
    no_fail: bool,

    /// Output format
    #[arg(short, long, default_value = "table")]
    format: OutputFormat,
}

#[derive(Clone, Debug, clap::ValueEnum)]
pub enum OutputFormat {
    Table,
    Json,
    Markdown,
}

/// How `rafn compare` ended. 2 is left to clap, which exits with it on a
/// usage error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareExit {
    /// Compared, with no regression (or `--no-fail`).
    Compared,
    /// Any error other than the ones below.
    Failed,
    /// Compared, and at least one series regressed.
    Regressed,
    /// The base or head commit has no results to compare.
    MissingSnapshot,
}

impl From<CompareExit> for ExitCode {
    fn from(exit: CompareExit) -> Self {
        ExitCode::from(match exit {
            CompareExit::Compared => 0,
            CompareExit::Failed => 1,
            CompareExit::Regressed => 3,
            CompareExit::MissingSnapshot => 4,
        })
    }
}

impl CompareCommand {
    pub async fn execute(self) -> ExitCode {
        let no_fail = self.no_fail;
        let exit = match self.run().await {
            Ok(report) if report.summary.has_regressions && !no_fail => CompareExit::Regressed,
            Ok(_) => CompareExit::Compared,
            Err(err) => {
                error!("{err:#}");
                if err.downcast_ref::<MissingSnapshot>().is_some() {
                    CompareExit::MissingSnapshot
                } else {
                    CompareExit::Failed
                }
            }
        };
        exit.into()
    }

    async fn run(self) -> Result<Report> {
        let CompareCommand {
            base,
            head,
            threshold,
            no_fail: _,
            format,
        } = self;

        let repo_config = RepoConfig::load()?;
        let user_config = Config::load()?;
        let effective = EffectiveConfig::resolve(&repo_config, &user_config);
        let threshold_pct = threshold.unwrap_or(effective.bench_threshold);
        comparison::validate_threshold_pct(threshold_pct)?;
        // Resolved before anything else so a typo fails without a network
        // round trip, and because both backends key snapshots by full SHA.
        let base = git::resolve_commit(&base).context("Invalid --base")?;
        let head = git::resolve_commit(&head).context("Invalid --head")?;

        let backend = match effective.storage {
            Storage::Local => SelectedBackend::Local(store::local_backend(&repo_config)),
            Storage::Cloud => {
                SelectedBackend::Remote(RemoteBackend::from_effective(effective).await?)
            }
        };

        if backend.is_remote() {
            info!("Comparing commits: base={base}, head={head}");
        }

        let report = backend
            .compare_commits(base.as_str(), head.as_str(), threshold_pct)
            .await?;

        output_report(format, &report)?;
        Ok(report)
    }
}

// stdout is this CLI's output contract, not debug noise — users pipe/read it
// directly, unlike `tracing`'s log lines.
#[allow(clippy::print_stdout)]
fn output_report(format: OutputFormat, report: &Report) -> Result<()> {
    match format {
        OutputFormat::Table => comparison::report::print_report(report),
        OutputFormat::Json => {
            let json = serde_json::to_string_pretty(report)?;
            println!("{json}");
        }
        OutputFormat::Markdown => print!("{}", comparison::report::render_markdown(report)),
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_are_distinct_and_leave_2_to_clap() {
        assert_eq!(ExitCode::from(CompareExit::Compared), ExitCode::from(0));
        assert_eq!(ExitCode::from(CompareExit::Failed), ExitCode::from(1));
        assert_eq!(ExitCode::from(CompareExit::Regressed), ExitCode::from(3));
        assert_eq!(
            ExitCode::from(CompareExit::MissingSnapshot),
            ExitCode::from(4)
        );
    }
}
