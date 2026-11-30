//! `rafn compare` resolves commit-ish arguments in the cwd's git repository,
//! and reports its outcome through documented exit codes and formats.

use std::path::Path;
use std::process::{Command, Output};

use anyhow::{Context, Result, ensure};
use rafn::config::RepositoryRef;
use rafn::proto::benchmark::{benchmark_record, benchmark_set, metric_statistics};
use rafn::proto::pb::BenchmarkSet;
use rafn::store::LocalBackend;
use tempfile::TempDir;

fn set(mean_ns: f64) -> BenchmarkSet {
    let repository = RepositoryRef {
        forge: "github.com".to_string(),
        owner: "acme".to_string(),
        repository: "widgets".to_string(),
    };
    benchmark_set(
        &repository,
        "0000000000000000000000000000000000000000",
        None,
        "run-1".to_string(),
        prost_types::Timestamp::default(),
        "rust",
        "criterion",
        vec![benchmark_record(
            "parse".to_string(),
            metric_statistics(mean_ns, 0.0, 0.0, 0.0, 0.0, None),
        )],
    )
}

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
        self.rafn(&[
            "compare", "--base", base, "--head", head, "--format", "json",
        ])
    }

    /// Replaces both commits' snapshots with one benchmark each, `base_ns`
    /// at the first commit and `head_ns` at the second.
    fn with_means(self, base_ns: f64, head_ns: f64) -> Result<Self> {
        let store = LocalBackend::with_root(self.dir.path());
        store.save(&self.first, &[set(base_ns)])?;
        store.save(&self.second, &[set(head_ns)])?;
        Ok(self)
    }

    fn rafn(&self, args: &[&str]) -> Result<Output> {
        let home = self.dir.path().join("home");
        Command::new(env!("CARGO_BIN_EXE_rafn"))
            .args(args)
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

#[test]
fn a_commit_without_a_snapshot_exits_4() -> Result<()> {
    let project = Project::new()?;
    std::fs::remove_file(
        project
            .dir
            .path()
            .join(format!(".rafn/snapshots/{}.pb", project.first)),
    )?;
    let output = project.compare(&project.first, &project.second)?;
    assert_eq!(output.status.code(), Some(4));
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(log.contains("base commit"), "{log}");
    Ok(())
}

#[test]
fn a_regression_exits_3_unless_no_fail() -> Result<()> {
    let project = Project::new()?.with_means(1_000_000.0, 2_000_000.0)?;
    let (base, head) = (project.first.clone(), project.second.clone());

    let output = project.compare(&base, &head)?;
    assert_eq!(output.status.code(), Some(3));

    let output = project.rafn(&["compare", "--base", &base, "--head", &head, "--no-fail"])?;
    assert_eq!(output.status.code(), Some(0));
    Ok(())
}

#[test]
fn no_regression_exits_0() -> Result<()> {
    let project = Project::new()?.with_means(1_000_000.0, 1_000_000.0)?;
    let output = project.compare(&project.first, &project.second)?;
    assert_eq!(output.status.code(), Some(0));
    Ok(())
}

#[test]
fn markdown_format_renders_a_table() -> Result<()> {
    let project = Project::new()?.with_means(1_000_000.0, 2_000_000.0)?;
    let output = project.rafn(&[
        "compare",
        "--base",
        &project.first,
        "--head",
        &project.second,
        "--format",
        "markdown",
    ])?;
    assert_eq!(output.status.code(), Some(3));
    let md = String::from_utf8(output.stdout)?;
    assert!(md.starts_with("**1 regressed**"), "{md}");
    assert!(
        md.contains("| Benchmark | Base | Head | Diff | Change | Verdict |"),
        "{md}"
    );
    assert!(
        md.contains("| parse (wall_time) | 1.000 ms | 2.000 ms |"),
        "{md}"
    );
    assert!(md.contains("+100.0% | ❌ regressed |"), "{md}");
    assert!(!md.contains('\x1b'), "no terminal colors: {md:?}");
    Ok(())
}
