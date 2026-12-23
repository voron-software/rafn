//! End-to-end `rafn bisect` runs against a throwaway git repository.
//!
//! The repository poses as a Google Benchmark project: `cmake` on PATH is a
//! no-op stub and the committed `build/bench` script reports the time stored
//! in the committed `perf` file, so each commit's "performance" is data.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, ensure};
use tempfile::TempDir;

const BENCH_SCRIPT: &str = r#"#!/bin/sh
[ -f broken ] && { echo "does not compile" >&2; exit 1; }
for arg in "$@"; do
  case "$arg" in --benchmark_out=*) out="${arg#--benchmark_out=}" ;; esac
done
t=$(cat perf)
cat > "$out" <<JSON
{"context":{},"benchmarks":[{"name":"BM_Work","run_type":"iteration","iterations":1000,"real_time":$t,"cpu_time":$t,"time_unit":"ns"}]}
JSON
"#;

struct Fixture {
    repo: TempDir,
    stub_bin: TempDir,
    commits: Vec<String>,
}

impl Fixture {
    /// One commit per entry: `Some(ns)` sets the benchmark time, `None`
    /// commits a build that fails.
    fn new(history: &[Option<u32>]) -> Result<Self> {
        let repo = TempDir::new()?;
        let stub_bin = TempDir::new()?;
        write_executable(&stub_bin.path().join("cmake"), "#!/bin/sh\nexit 0\n")?;

        let fixture = Self {
            repo,
            stub_bin,
            commits: Vec::new(),
        };
        fixture.git(&["init", "--quiet", "--initial-branch=main"])?;
        fixture.git(&["config", "user.name", "Test Author"])?;
        fixture.git(&["config", "user.email", "author@example.com"])?;
        std::fs::write(
            fixture.path().join("CMakeLists.txt"),
            "add_executable(bench bench.cpp)\ntarget_link_libraries(bench benchmark::benchmark)\n",
        )?;
        std::fs::write(fixture.path().join(".gitignore"), ".rafn/\n")?;
        write_executable(&fixture.path().join("build/bench"), BENCH_SCRIPT)?;

        let mut fixture = fixture;
        for (i, entry) in history.iter().enumerate() {
            let broken = fixture.path().join("broken");
            match entry {
                Some(ns) => {
                    std::fs::write(fixture.path().join("perf"), ns.to_string())?;
                    if broken.exists() {
                        std::fs::remove_file(&broken)?;
                    }
                }
                None => std::fs::write(&broken, "")?,
            }
            fixture.git(&["add", "--all"])?;
            fixture.git(&[
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                &format!("commit {i}"),
            ])?;
            fixture.commits.push(fixture.git(&["rev-parse", "HEAD"])?);
        }
        Ok(fixture)
    }

    /// Checks out each commit and records its results with `rafn bench`.
    fn store_results(&self, commits: &[usize]) -> Result<()> {
        for &i in commits {
            self.git(&["checkout", "--quiet", &self.commits[i]])?;
            let output = self.rafn(&["bench", "--no-fail"])?;
            ensure!(output.status.success(), "{}", describe(&output));
        }
        self.git(&["checkout", "--quiet", "main"])?;
        Ok(())
    }

    fn write_session(&self, bisect: Option<(usize, usize)>) -> Result<()> {
        let bisect = match bisect {
            Some((bad, good)) => format!(
                r#"{{"bad":"{}","good":"{}"}}"#,
                self.commits[bad], self.commits[good]
            ),
            None => "null".to_string(),
        };
        let state = self.state_dir()?;
        std::fs::create_dir_all(state.join("steps"))?;
        std::fs::write(
            state.join("session.json"),
            format!(r#"{{"original_head":{{"Branch":"main"}},"bisect":{bisect}}}"#),
        )?;
        Ok(())
    }

    fn state_dir(&self) -> Result<PathBuf> {
        Ok(self
            .path()
            .join(self.git(&["rev-parse", "--git-path", "rafn/bisect"])?))
    }

    fn path(&self) -> &Path {
        self.repo.path()
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let output = isolated_git_env(Command::new("git").args(args))
            .current_dir(self.path())
            .output()?;
        ensure!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    fn rafn(&self, args: &[&str]) -> Result<Output> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![self.stub_bin.path().to_path_buf()];
        paths.extend(std::env::split_paths(&path));
        Ok(
            isolated_git_env(Command::new(env!("CARGO_BIN_EXE_rafn")).args(args))
                .current_dir(self.path())
                .env("PATH", std::env::join_paths(paths)?)
                // Keep the developer's own rafn config from leaking in.
                .env("HOME", self.path())
                .env("XDG_CONFIG_HOME", self.path().join(".config"))
                // With no credential, results are stored locally.
                .env_remove("RAFN_API_KEY")
                .env_remove("ACTIONS_ID_TOKEN_REQUEST_URL")
                .env_remove("ACTIONS_ID_TOKEN_REQUEST_TOKEN")
                .output()?,
        )
    }

    fn bisect(&self, good: usize, bad: usize) -> Result<Output> {
        self.bisect_with(good, bad, &[])
    }

    fn bisect_with(&self, good: usize, bad: usize, extra: &[&str]) -> Result<Output> {
        let mut args = vec![
            "bisect",
            "--good",
            &self.commits[good],
            "--bad",
            &self.commits[bad],
            "--threshold",
            "10",
        ];
        args.extend_from_slice(extra);
        self.rafn(&args)
    }

    fn assert_restored(&self) -> Result<()> {
        assert_eq!(self.git(&["symbolic-ref", "--short", "HEAD"])?, "main");
        let bisect_start = self.git(&["rev-parse", "--git-path", "BISECT_START"])?;
        assert!(
            !self.path().join(bisect_start).exists(),
            "git bisect still in progress"
        );
        assert!(!self.state_dir()?.exists(), "bisect state left behind");
        assert_eq!(
            self.git(&["status", "--porcelain", "--untracked-files=no"])?,
            "",
            "tracked files left modified"
        );
        Ok(())
    }
}

/// Machine-wide git config and identity (commit signing, hooks, author) must not
/// change how the fixture repository behaves.
fn isolated_git_env(command: &mut Command) -> &mut Command {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_AUTHOR_NAME")
        .env_remove("GIT_AUTHOR_EMAIL")
        .env_remove("GIT_COMMITTER_NAME")
        .env_remove("GIT_COMMITTER_EMAIL")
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
fn finds_first_bad_commit_and_skips_broken_builds() -> Result<()> {
    // git bisect first tests commit 3 of this history, so the broken build
    // is guaranteed to be visited and must be skipped, not classified.
    let fixture = Fixture::new(&[
        Some(100),
        Some(100),
        Some(100),
        None,
        Some(100),
        Some(200),
        Some(200),
        Some(200),
    ])?;

    // A clean-build step must not wipe rafn's own bisect state.
    let output = fixture.bisect_with(0, 7, &["--build-cmd", "git clean -fdxq"])?;

    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("First bad commit: {}", fixture.commits[5])),
        "{}",
        describe(&output)
    );
    assert!(
        stdout.contains("Test Author <author@example.com>"),
        "{}",
        describe(&output)
    );
    assert!(stdout.contains("commit 5"));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!("Skipping {}", fixture.commits[3])),
        "{}",
        describe(&output)
    );
    fixture.assert_restored()
}

#[test]
fn noise_above_the_threshold_does_not_mislead_the_search() -> Result<()> {
    // Commits 1-3 sit 15% above good: over the 10% threshold, yet far nearer
    // good than the 100% regression that commit 4 introduces.
    let fixture = Fixture::new(&[
        Some(100),
        Some(115),
        Some(115),
        Some(115),
        Some(200),
        Some(200),
        Some(200),
        Some(200),
    ])?;

    let output = fixture.bisect(0, 7)?;

    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("First bad commit: {}", fixture.commits[4])),
        "{}",
        describe(&output)
    );
    fixture.assert_restored()
}

#[test]
fn bad_defaults_to_head_and_stdout_holds_only_results() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(100), Some(200), Some(200)])?;

    let output = fixture.rafn(&["bisect", "--good", &fixture.commits[0], "--threshold", "10"])?;

    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("First bad commit: {}", fixture.commits[2])),
        "{}",
        describe(&output)
    );
    // git's own progress and verdict go to stderr with the step logs.
    assert!(
        !stdout.contains("is the first bad commit"),
        "{}",
        describe(&output)
    );
    assert!(!stdout.contains("Bisecting:"), "{}", describe(&output));
    fixture.assert_restored()
}

#[test]
fn good_defaults_to_the_newest_faster_commit_in_stored_history() -> Result<()> {
    let fixture = Fixture::new(&[
        Some(50),
        Some(100),
        Some(100),
        Some(200),
        Some(200),
        Some(200),
    ])?;
    // HEAD has no results: commit 4's stand in for them.
    fixture.store_results(&[0, 1, 4])?;

    let output = fixture.rafn(&["bisect", "--threshold", "10"])?;

    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!("Benchmarking good commit {}", fixture.commits[1])),
        "{}",
        describe(&output)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains(&format!("First bad commit: {}", fixture.commits[3])),
        "{}",
        describe(&output)
    );
    fixture.assert_restored()
}

#[test]
fn asks_for_good_when_stored_history_has_no_faster_commit() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(200), Some(200)])?;

    let nothing_stored = fixture.rafn(&["bisect", "--threshold", "10"])?;
    fixture.store_results(&[1, 2])?;
    let nothing_faster = fixture.rafn(&["bisect", "--threshold", "10"])?;

    for (output, reason) in [
        (nothing_stored, "No stored benchmark results"),
        (nothing_faster, "faster than those of"),
    ] {
        assert_eq!(output.status.code(), Some(3), "{}", describe(&output));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(reason), "{}", describe(&output));
        assert!(stderr.contains("Pass --good"), "{}", describe(&output));
        assert!(!stderr.contains("Benchmarking"), "{}", describe(&output));
    }
    fixture.assert_restored()
}

#[test]
fn a_stored_difference_this_machine_does_not_reproduce_exits_1() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(200)])?;
    fixture.store_results(&[0, 1])?;
    // Another machine's results: the stored gap is not in the code.
    let snapshots = fixture.path().join(".rafn/snapshots");
    let flat = Fixture::new(&[Some(100), Some(100)])?;
    let target = flat.path().join(".rafn/snapshots");
    std::fs::create_dir_all(&target)?;
    for i in 0..2 {
        std::fs::copy(
            snapshots.join(format!("{}.pb", fixture.commits[i])),
            target.join(format!("{}.pb", flat.commits[i])),
        )?;
    }

    let output = flat.rafn(&["bisect", "--threshold", "10"])?;

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("does not reproduce"),
        "{}",
        describe(&output)
    );
    flat.assert_restored()
}

#[test]
fn exits_1_when_there_is_no_regression() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(102), Some(101)])?;

    let output = fixture.bisect(0, 2)?;

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert!(String::from_utf8_lossy(&output.stderr).contains("nothing to bisect"));
    fixture.assert_restored()
}

#[test]
fn hints_at_swapped_endpoints() -> Result<()> {
    let fixture = Fixture::new(&[Some(200), Some(100)])?;

    let output = fixture.bisect(0, 1)?;

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("swapped"),
        "{}",
        describe(&output)
    );
    fixture.assert_restored()
}

#[test]
fn exits_2_on_dirty_tree_without_checking_anything_out() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(200)])?;
    std::fs::write(fixture.path().join("perf"), "999")?;

    let output = fixture.bisect(0, 1)?;

    assert_eq!(output.status.code(), Some(2), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("  perf"),
        "{}",
        describe(&output)
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"])?, fixture.commits[1]);
    assert_eq!(std::fs::read_to_string(fixture.path().join("perf"))?, "999");
    Ok(())
}

#[test]
fn exits_2_on_a_staged_change_the_worktree_reverts() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(200)])?;
    std::fs::write(fixture.path().join("perf"), "999")?;
    fixture.git(&["add", "perf"])?;
    std::fs::write(fixture.path().join("perf"), "200")?;

    let output = fixture.bisect(0, 1)?;

    assert_eq!(output.status.code(), Some(2), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("  perf"),
        "{}",
        describe(&output)
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"])?, fixture.commits[1]);
    Ok(())
}

#[test]
fn reset_cleans_up_an_interrupted_session() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(100), Some(200), Some(200)])?;
    // State an interrupted `rafn bisect` leaves behind mid-search.
    fixture.write_session(Some((3, 0)))?;
    fixture.git(&["bisect", "start", &fixture.commits[3], &fixture.commits[0]])?;

    let output = fixture.rafn(&["bisect", "--reset"])?;

    assert!(output.status.success(), "{}", describe(&output));
    fixture.assert_restored()
}

#[test]
fn reset_restores_checkout_after_interruption_during_baseline() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(200)])?;
    fixture.write_session(None)?;
    fixture.git(&["checkout", "--quiet", "--detach", &fixture.commits[0]])?;

    let output = fixture.rafn(&["bisect", "--reset"])?;

    assert!(output.status.success(), "{}", describe(&output));
    fixture.assert_restored()
}

#[test]
fn reset_leaves_a_manual_bisect_alone_despite_stale_session() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(100), Some(200)])?;
    // rafn's own bisect covered 2..0; the user later started 2..1 by hand.
    fixture.write_session(Some((2, 0)))?;
    fixture.git(&["bisect", "start", &fixture.commits[2], &fixture.commits[1]])?;

    let output = fixture.rafn(&["bisect", "--reset"])?;

    assert_eq!(output.status.code(), Some(3), "{}", describe(&output));
    let bisect_start = fixture.git(&["rev-parse", "--git-path", "BISECT_START"])?;
    assert!(fixture.path().join(bisect_start).exists());
    Ok(())
}

#[test]
fn refuses_to_start_over_an_interrupted_session() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(200)])?;
    fixture.write_session(None)?;

    let output = fixture.bisect(0, 1)?;

    assert_eq!(output.status.code(), Some(3), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("rafn bisect --reset"),
        "{}",
        describe(&output)
    );
    assert!(fixture.state_dir()?.join("session.json").exists());
    Ok(())
}

#[test]
fn reset_leaves_a_foreign_git_bisect_alone() -> Result<()> {
    let fixture = Fixture::new(&[Some(100), Some(100), Some(200)])?;
    fixture.git(&["bisect", "start", &fixture.commits[2], &fixture.commits[0]])?;

    let output = fixture.rafn(&["bisect", "--reset"])?;

    assert_eq!(output.status.code(), Some(3), "{}", describe(&output));
    let bisect_start = fixture.git(&["rev-parse", "--git-path", "BISECT_START"])?;
    assert!(fixture.path().join(bisect_start).exists());
    Ok(())
}
