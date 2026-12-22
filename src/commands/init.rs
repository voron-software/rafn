//! `rafn init` — scaffold `rafn.toml` for a project.
//!
//! `--backend` picks where snapshots go. The default leaves `[backend] type`
//! unset, at its `auto` default, so the project works locally with no account
//! and moves to the cloud once a credential is provided, without editing the
//! file. `--backend local` or `--backend cloud` pins it. The file documents the
//! settings a user is likely to change, commented out at their defaults.

use anyhow::{Context, Result, bail};
use clap::{Args, ValueEnum};
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::config::{BackendType, RepoConfig};
use crate::runner::framework;

const HEADER: &str = "# rafn: https://github.com/voron-software/rafn\n#\n";
const BENCH_SECTION: &str =
    "\n# [bench]\n# threshold = 5.0   # percent slower that counts as a regression\n";
const GITIGNORE_ENTRY: &str = ".rafn/snapshots";

#[derive(Args, Debug)]
pub struct InitCommand {
    /// Where to keep snapshots
    #[arg(long, value_enum, default_value_t = InitBackend::Auto)]
    backend: InitBackend,
}

/// `[backend] type` for the new `rafn.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum InitBackend {
    /// Local, or the rafn cloud once a credential is set
    Auto,
    /// Local only; never upload
    Local,
    /// The rafn cloud only; needs a credential
    Cloud,
}

impl From<InitBackend> for BackendType {
    fn from(backend: InitBackend) -> Self {
        match backend {
            InitBackend::Auto => Self::Auto,
            InitBackend::Local => Self::Local,
            InitBackend::Cloud => Self::Cloud,
        }
    }
}

impl InitCommand {
    pub async fn execute(self) -> Result<()> {
        init_in(&std::env::current_dir()?, self.backend)
    }
}

/// Contents of the `rafn.toml` that `rafn init --backend <backend>` writes.
fn rafn_toml(backend: InitBackend) -> String {
    let backend_section = match backend {
        InitBackend::Auto => {
            "# Snapshots are kept in .rafn/snapshots. When RAFN_API_KEY is set (or in GitHub\n\
             # Actions with `id-token: write`), rafn uses the rafn cloud instead.\n\
             #\n\
             # [backend]\n\
             # type = \"auto\"   # or \"local\" to never use the cloud, \"cloud\" to always use it\n"
        }
        InitBackend::Local => {
            "# Snapshots are kept in .rafn/snapshots and never uploaded. For the rafn\n\
             # cloud, set type to \"auto\" or \"cloud\", then run `rafn push --all`.\n\
             \n\
             [backend]\n\
             type = \"local\"\n"
        }
        InitBackend::Cloud => {
            "# Results are read from the rafn cloud, which needs RAFN_API_KEY (or in\n\
             # GitHub Actions, `id-token: write`). `rafn push` uploads them.\n\
             \n\
             [backend]\n\
             type = \"cloud\"\n"
        }
    };
    format!("{HEADER}{backend_section}{BENCH_SECTION}")
}

// stdout is this CLI's output contract, not debug noise — users pipe/read it
// directly, unlike `tracing`'s log lines.
#[allow(clippy::print_stdout)]
fn init_in(dir: &Path, backend: InitBackend) -> Result<()> {
    // Walk up the same way `RepoConfig::load` does: a `rafn.toml` in an
    // ancestor directory already governs this subdirectory, so scaffolding a
    // nested one here would silently shadow it instead of extending it.
    if let Some(existing) = RepoConfig::find_toml(dir) {
        bail!(
            "{} already exists; refusing to overwrite",
            existing.display()
        );
    }

    let rafn_toml_path = dir.join("rafn.toml");
    fs::write(&rafn_toml_path, rafn_toml(backend))
        .with_context(|| format!("Failed to write {}", rafn_toml_path.display()))?;
    match backend {
        InitBackend::Auto => println!("Created rafn.toml"),
        InitBackend::Local => println!("Created rafn.toml (backend: local)"),
        InitBackend::Cloud => println!("Created rafn.toml (backend: cloud)"),
    }

    if is_git_repo(dir) {
        if update_gitignore(dir)? {
            println!("Added {GITIGNORE_ENTRY} to .gitignore");
        }
    } else {
        println!("Not inside a git repository; skipping .gitignore update");
    }

    match framework::detect_framework_from(dir.to_path_buf(), &[]) {
        Ok(found) => println!("Found {} benchmarks.", found.framework),
        Err(err) => println!("No supported benchmarks found yet: {err:#}"),
    }

    let later = match backend {
        InitBackend::Auto => {
            "To use the rafn cloud later: set RAFN_API_KEY and run `rafn push --all`."
        }
        InitBackend::Local => {
            "To use the rafn cloud later: set type to \"auto\" in rafn.toml, set \
             RAFN_API_KEY and run `rafn push --all`."
        }
        InitBackend::Cloud => "Set RAFN_API_KEY, and run `rafn push` after `rafn bench`.",
    };
    println!(
        "\nNext:\n  \
         rafn bench    run the benchmarks and save a snapshot of this commit\n  \
         git commit    commit rafn.toml and your next change\n  \
         rafn bench    after the next commit: compare with this one\n\n\
         {later}"
    );
    Ok(())
}

/// Whether `dir` is inside a git working tree. Checked directly against
/// `dir` (rather than the process's cwd) so this stays independently
/// testable.
fn is_git_repo(dir: &Path) -> bool {
    Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(dir)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Add `.rafn/snapshots` to `dir`'s `.gitignore`, creating the file if it
/// doesn't exist. Returns whether the file was changed.
fn update_gitignore(dir: &Path) -> Result<bool> {
    let gitignore_path = dir.join(".gitignore");

    let existing = if gitignore_path.exists() {
        fs::read_to_string(&gitignore_path)
            .with_context(|| format!("Failed to read {}", gitignore_path.display()))?
    } else {
        String::new()
    };

    if existing.lines().any(|line| line.trim() == GITIGNORE_ENTRY) {
        return Ok(false);
    }

    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(GITIGNORE_ENTRY);
    updated.push('\n');

    fs::write(&gitignore_path, updated)
        .with_context(|| format!("Failed to write {}", gitignore_path.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use std::process::Command;

    use super::*;

    fn git_init(dir: &Path) -> Result<()> {
        let status = Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(dir)
            .status()?;
        assert!(status.success());
        Ok(())
    }

    #[test]
    fn test_writes_the_chosen_backend() -> Result<()> {
        for (backend, expected) in [
            (InitBackend::Auto, BackendType::Auto),
            (InitBackend::Local, BackendType::Local),
            (InitBackend::Cloud, BackendType::Cloud),
        ] {
            let dir = tempfile::tempdir()?;
            init_in(dir.path(), backend)?;

            let contents = fs::read_to_string(dir.path().join("rafn.toml"))?;
            assert_eq!(contents, rafn_toml(backend));
            let parsed: RepoConfig = toml::from_str(&contents)?;
            assert_eq!(parsed.backend.backend_type, expected, "{backend:?}");
        }
        Ok(())
    }

    #[test]
    fn test_auto_leaves_the_backend_unset() {
        assert!(!rafn_toml(InitBackend::Auto).contains("\n[backend]"));
    }

    #[test]
    fn test_commented_settings_parse_when_uncommented() -> Result<()> {
        // Settings are the commented lines that hold a table or a `key = value`.
        let uncommented: String = rafn_toml(InitBackend::Auto)
            .lines()
            .filter_map(|line| line.strip_prefix("# "))
            .filter(|line| line.starts_with('[') || line.contains(" = "))
            .collect::<Vec<_>>()
            .join("\n");
        let parsed: RepoConfig = toml::from_str(&uncommented)?;
        assert_eq!(parsed.backend.backend_type, BackendType::Auto);
        assert_eq!(parsed.bench_threshold(), 5.0);
        Ok(())
    }

    #[test]
    fn test_refuses_to_overwrite_existing_rafn_toml() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("rafn.toml");
        fs::write(&path, "[backend]\ntype = \"local\"\n")?;

        let result = init_in(dir.path(), InitBackend::Auto);
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&path)?, "[backend]\ntype = \"local\"\n");
        Ok(())
    }

    #[test]
    fn test_refuses_when_ancestor_has_rafn_toml() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::write(root.join("rafn.toml"), "[backend]\ntype = \"local\"\n")?;
        let sub = root.join("a").join("b");
        fs::create_dir_all(&sub)?;

        let result = init_in(&sub, InitBackend::Auto);
        assert!(result.is_err());
        assert!(!sub.join("rafn.toml").exists());
        Ok(())
    }

    #[test]
    fn test_skips_gitignore_in_non_git_directory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        init_in(dir.path(), InitBackend::Auto)?;

        assert!(!dir.path().join(".gitignore").exists());
        Ok(())
    }

    #[test]
    fn test_creates_gitignore_in_git_directory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        git_init(dir.path())?;

        init_in(dir.path(), InitBackend::Auto)?;

        let contents = fs::read_to_string(dir.path().join(".gitignore"))?;
        assert_eq!(contents, ".rafn/snapshots\n");
        Ok(())
    }

    #[test]
    fn test_appends_to_existing_gitignore_without_trailing_newline() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join(".gitignore"), "/target")?;

        assert!(update_gitignore(dir.path())?);

        let contents = fs::read_to_string(dir.path().join(".gitignore"))?;
        assert_eq!(contents, "/target\n.rafn/snapshots\n");
        Ok(())
    }

    #[test]
    fn test_gitignore_update_is_idempotent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join(".gitignore"), "/target\n.rafn/snapshots\n")?;

        assert!(!update_gitignore(dir.path())?);

        let contents = fs::read_to_string(dir.path().join(".gitignore"))?;
        assert_eq!(contents, "/target\n.rafn/snapshots\n");
        Ok(())
    }

    #[test]
    fn test_is_git_repo_false_for_plain_directory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(!is_git_repo(dir.path()));
        Ok(())
    }

    #[test]
    fn test_is_git_repo_true_after_git_init() -> Result<()> {
        let dir = tempfile::tempdir()?;
        git_init(dir.path())?;
        assert!(is_git_repo(dir.path()));
        Ok(())
    }
}
