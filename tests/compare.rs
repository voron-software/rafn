//! `rafn compare` resolves commit-ish arguments in the cwd's git repository.

use std::path::Path;
use std::process::{Command, Output};

use anyhow::{Context, Result, ensure};
use tempfile::TempDir;

/// A local-backend project in a git repository with two commits, each with
/// a (benchmark-free) snapshot stored under its full SHA.
struct Project {
    dir: TempDir,
    first: String,
    second: String,
}

impl Project {
    fn new() -> Result<Self> {
        let dir = TempDir::new()?;
        std::fs::write(
            dir.path().join("rafn.toml"),
            "[backend]\ntype = \"local\"\n\
             [project.repository]\nforge = \"github.com\"\nowner = \"acme\"\n\
             repository = \"widgets\"\n",
        )?;
        git(dir.path(), &["init", "--quiet", "--initial-branch=main"])?;
        git(
            dir.path(),
            &["commit", "--quiet", "--allow-empty", "-m", "first"],
        )?;
        let first = git(dir.path(), &["rev-parse", "HEAD"])?;
        git(
            dir.path(),
            &["commit", "--quiet", "--allow-empty", "-m", "second"],
        )?;
        let second = git(dir.path(), &["rev-parse", "HEAD"])?;

        let snapshots = dir.path().join(".rafn/snapshots");
        std::fs::create_dir_all(&snapshots)?;
        for commit in [&first, &second] {
            // An empty `PushResultsRequest` encodes to zero bytes.
            std::fs::write(snapshots.join(format!("{commit}.pb")), [])?;
        }
        Ok(Self { dir, first, second })
    }

    fn compare(&self, base: &str, head: &str) -> Result<Output> {
        let home = self.dir.path().join("home");
        Command::new(env!("CARGO_BIN_EXE_rafn"))
            .args([
                "compare", "--base", base, "--head", head, "--format", "json",
            ])
            .current_dir(self.dir.path())
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .context("failed to run rafn")
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()?;
    ensure!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[test]
fn refs_and_abbreviated_hashes_find_the_full_sha_snapshots() -> Result<()> {
    let project = Project::new()?;
    for (base, head) in [
        ("HEAD~1", "main"),
        (&project.first[..7], &project.second[..10]),
        (project.first.as_str(), project.second.as_str()),
    ] {
        let output = project.compare(base, head)?;
        assert!(
            output.status.success(),
            "{base}..{head}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

#[test]
fn a_revision_that_names_no_commit_is_rejected() -> Result<()> {
    let project = Project::new()?;
    let output = project.compare("no-such-branch", "HEAD")?;
    assert!(!output.status.success());
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(log.contains("Invalid --base"), "{log}");
    assert!(log.contains("does not name a commit"), "{log}");
    Ok(())
}
