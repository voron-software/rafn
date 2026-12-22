//! rafn used standalone: no `rafn.toml`, no git remote, no credential.
//!
//! The repository poses as a Google Benchmark project, as in `bisect.rs`:
//! `cmake` on PATH is a no-op stub and the committed `build/bench` script
//! reports the time stored in the `perf` file.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, ensure};
use tempfile::TempDir;

const BENCH_SCRIPT: &str = r#"#!/bin/sh
for arg in "$@"; do
  case "$arg" in --benchmark_out=*) out="${arg#--benchmark_out=}" ;; esac
done
t=$(cat perf)
cat > "$out" <<JSON
{"context":{},"benchmarks":[{"name":"BM_Work","run_type":"iteration","iterations":1000,"real_time":$t,"cpu_time":$t,"time_unit":"ns"}]}
JSON
"#;

struct Project {
    repo: TempDir,
    stub_bin: TempDir,
}

impl Project {
    /// A git repository with no remote and no `rafn.toml`, and one commit
    /// whose benchmark takes `ns`.
    fn new(ns: u32) -> Result<Self> {
        let project = Self {
            repo: TempDir::new()?,
            stub_bin: TempDir::new()?,
        };
        write_executable(
            &project.stub_bin.path().join("cmake"),
            "#!/bin/sh\nexit 0\n",
        )?;
        project.git(&["init", "--quiet", "--initial-branch=main"])?;
        project.git(&["config", "user.name", "Test Author"])?;
        project.git(&["config", "user.email", "author@example.com"])?;
        std::fs::write(
            project.path().join("CMakeLists.txt"),
            "add_executable(bench bench.cpp)\ntarget_link_libraries(bench benchmark::benchmark)\n",
        )?;
        std::fs::write(project.path().join(".gitignore"), ".rafn/\n")?;
        write_executable(&project.path().join("build/bench"), BENCH_SCRIPT)?;
        project.commit(ns)?;
        Ok(project)
    }

    fn path(&self) -> &Path {
        self.repo.path()
    }

    fn set_perf(&self, ns: u32) -> Result<()> {
        Ok(std::fs::write(self.path().join("perf"), ns.to_string())?)
    }

    /// Commit with the benchmark taking `ns`; returns the commit's SHA.
    fn commit(&self, ns: u32) -> Result<String> {
        self.set_perf(ns)?;
        self.git(&["add", "--all"])?;
        self.git(&["commit", "--quiet", "--allow-empty", "-m", &format!("{ns}")])?;
        self.git(&["rev-parse", "HEAD"])
    }

    fn snapshot(&self, commit: &str) -> PathBuf {
        self.path().join(format!(".rafn/snapshots/{commit}.pb"))
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let output = isolated(Command::new("git").args(args))
            .current_dir(self.path())
            .output()?;
        ensure!(
            output.status.success(),
            "git {args:?}: {}",
            describe(&output)
        );
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    /// Run rafn in the project root with no credential and outside CI.
    fn rafn(&self, args: &[&str]) -> Result<Output> {
        self.rafn_in(self.path(), args)
    }

    /// Run rafn in `dir` with no credential and outside CI.
    fn rafn_in(&self, dir: &Path, args: &[&str]) -> Result<Output> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![self.stub_bin.path().to_path_buf()];
        paths.extend(std::env::split_paths(&path));
        isolated(Command::new(env!("CARGO_BIN_EXE_rafn")).args(args))
            .current_dir(dir)
            .env("PATH", std::env::join_paths(paths)?)
            .env("HOME", self.path())
            .env("XDG_CONFIG_HOME", self.path().join(".config"))
            .output()
            .context("failed to run rafn")
    }
}

fn isolated(command: &mut Command) -> &mut Command {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_AUTHOR_NAME")
        .env_remove("GIT_AUTHOR_EMAIL")
        .env_remove("GIT_COMMITTER_NAME")
        .env_remove("GIT_COMMITTER_EMAIL")
        .env_remove("RAFN_API_KEY")
        .env_remove("ACTIONS_ID_TOKEN_REQUEST_URL")
        .env_remove("ACTIONS_ID_TOKEN_REQUEST_TOKEN")
        .env_remove("GITHUB_ACTIONS")
        .env_remove("CI")
        .env_remove("RAFN_COMMIT")
        .env_remove("RAFN_BRANCH")
}

fn write_executable(path: &PathBuf, content: &str) -> Result<()> {
    std::fs::create_dir_all(path.parent().context("path has a parent")?)?;
    std::fs::write(path, content)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

fn describe(output: &Output) -> String {
    format!(
        "status: {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn works_with_no_config_remote_or_credential() -> Result<()> {
    let project = Project::new(100)?;
    let first = project.git(&["rev-parse", "HEAD"])?;

    let output = project.rafn(&["bench"])?;
    ensure!(output.status.success(), "{}", describe(&output));
    ensure!(project.snapshot(&first).exists(), "{}", describe(&output));

    let second = project.commit(200)?;
    let output = project.rafn(&["bench"])?;
    ensure!(
        output.status.code() == Some(1),
        "a slower commit regresses: {}",
        describe(&output)
    );

    for args in [
        &["trend"][..],
        &["compare", "--base", "HEAD~1", "--head", "HEAD", "--no-fail"][..],
    ] {
        let output = project.rafn(args)?;
        ensure!(output.status.success(), "{args:?}: {}", describe(&output));
        ensure!(
            String::from_utf8_lossy(&output.stdout).contains("BM_Work"),
            "{args:?}: {}",
            describe(&output)
        );
    }
    ensure!(project.snapshot(&second).exists());
    Ok(())
}

#[test]
fn compares_with_the_nearest_ancestor_not_the_latest_run() -> Result<()> {
    let project = Project::new(100)?;
    let output = project.rafn(&["bench"])?;
    ensure!(output.status.success(), "{}", describe(&output));

    // A slower commit on another branch, benchmarked after the base.
    project.git(&["checkout", "--quiet", "-b", "slow"])?;
    project.commit(500)?;
    let output = project.rafn(&["bench", "--no-fail"])?;
    ensure!(output.status.success(), "{}", describe(&output));

    // Back on main, a commit as fast as the base: no regression, because
    // the slow branch is not in its history.
    project.git(&["checkout", "--quiet", "main"])?;
    project.commit(100)?;
    let output = project.rafn(&["bench"])?;
    ensure!(output.status.success(), "{}", describe(&output));
    Ok(())
}

#[test]
fn uncommitted_changes_are_compared_with_head_but_not_saved() -> Result<()> {
    let project = Project::new(100)?;
    let head = project.git(&["rev-parse", "HEAD"])?;
    let output = project.rafn(&["bench"])?;
    ensure!(output.status.success(), "{}", describe(&output));
    let saved = std::fs::read(project.snapshot(&head))?;

    project.set_perf(500)?;
    let output = project.rafn(&["bench"])?;
    ensure!(
        output.status.code() == Some(1),
        "compared with HEAD's snapshot: {}",
        describe(&output)
    );
    ensure!(
        std::fs::read(project.snapshot(&head))? == saved,
        "HEAD's snapshot must keep the committed results"
    );
    ensure!(
        String::from_utf8_lossy(&output.stderr).contains("not saved"),
        "{}",
        describe(&output)
    );
    Ok(())
}

#[test]
fn rafn_init_does_not_count_as_an_uncommitted_change() -> Result<()> {
    let project = Project::new(100)?;
    let head = project.git(&["rev-parse", "HEAD"])?;
    // `rafn init` writes rafn.toml and edits the tracked .gitignore.
    let output = project.rafn(&["init"])?;
    ensure!(output.status.success(), "{}", describe(&output));

    let output = project.rafn(&["bench"])?;
    ensure!(output.status.success(), "{}", describe(&output));
    ensure!(project.snapshot(&head).exists(), "{}", describe(&output));
    Ok(())
}

#[test]
fn rafn_init_backend_local_keeps_snapshots_local_with_a_credential() -> Result<()> {
    let project = Project::new(100)?;
    let output = project.rafn(&["init", "--backend", "local"])?;
    ensure!(output.status.success(), "{}", describe(&output));
    let toml = std::fs::read_to_string(project.path().join("rafn.toml"))?;
    ensure!(toml.contains("\n[backend]\ntype = \"local\"\n"), "{toml}");

    let output = project.rafn(&["bench"])?;
    ensure!(output.status.success(), "{}", describe(&output));
    // A credential would make `auto` read from the cloud; `local` ignores it.
    let output = isolated(Command::new(env!("CARGO_BIN_EXE_rafn")).arg("trend"))
        .current_dir(project.path())
        .env("HOME", project.path())
        .env("RAFN_API_KEY", "rk_test")
        .output()?;
    ensure!(output.status.success(), "{}", describe(&output));
    ensure!(
        String::from_utf8_lossy(&output.stdout).contains("BM_Work"),
        "{}",
        describe(&output)
    );
    Ok(())
}

#[test]
fn rafn_init_in_a_subdirectory_does_not_count_as_an_uncommitted_change() -> Result<()> {
    let project = Project::new(100)?;
    let sub = project.path().join("suite");
    std::fs::create_dir_all(&sub)?;
    std::fs::write(sub.join(".gitignore"), "*.tmp\n")?;
    let head = project.commit(100)?;

    // Edits the tracked suite/.gitignore and writes suite/rafn.toml.
    let output = project.rafn_in(&sub, &["init"])?;
    ensure!(output.status.success(), "{}", describe(&output));

    let output = project.rafn_in(&sub, &["bench"])?;
    ensure!(output.status.success(), "{}", describe(&output));
    ensure!(
        sub.join(format!(".rafn/snapshots/{head}.pb")).exists(),
        "{}",
        describe(&output)
    );
    Ok(())
}

#[test]
fn a_shallow_clone_compares_with_a_snapshot_its_history_does_not_reach() -> Result<()> {
    let project = Project::new(100)?;
    let output = project.rafn(&["bench"])?;
    ensure!(output.status.success(), "{}", describe(&output));
    project.commit(500)?;

    // A depth-1 clone holds only the slower commit, with the snapshots of
    // earlier runs restored, as a CI cache would.
    let clone = TempDir::new()?;
    let url = format!("file://{}", project.path().display());
    let target = clone.path().join("repo");
    project.git(&[
        "clone",
        "--quiet",
        "--depth",
        "1",
        &url,
        &target.to_string_lossy(),
    ])?;
    copy_dir(&project.path().join(".rafn"), &target.join(".rafn"))?;

    let output = project.rafn_in(&target, &["bench"])?;
    ensure!(
        output.status.code() == Some(1),
        "compared with the restored snapshot: {}",
        describe(&output)
    );
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[test]
fn push_without_a_repository_identity_says_how_to_add_one() -> Result<()> {
    let project = Project::new(100)?;
    let output = project.rafn(&["bench"])?;
    ensure!(output.status.success(), "{}", describe(&output));

    let output = project.rafn(&["push", "--dry-run"])?;
    ensure!(!output.status.success(), "{}", describe(&output));
    ensure!(
        String::from_utf8_lossy(&output.stderr).contains("[project.repository]"),
        "{}",
        describe(&output)
    );

    project.git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/acme/widgets.git",
    ])?;
    let output = project.rafn(&["push", "--dry-run"])?;
    ensure!(output.status.success(), "{}", describe(&output));
    Ok(())
}
