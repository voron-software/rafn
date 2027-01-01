//! Running benchmarks: which framework a project uses and the commands
//! that run it ([`framework`]), and running those commands.

mod echo;
pub mod framework;

use anyhow::{Context, Result};
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, ExitStatus, Stdio};
use tracing::{Level, enabled, error};

use echo::RepeatFilter;
use framework::ProcessCommand;

/// Result of running a benchmark command.
#[allow(dead_code)]
#[derive(Debug)]
pub struct RunResult {
    pub exit_status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

/// Run a benchmark command, streaming output in real-time.
pub fn run_benchmark(command: &ProcessCommand) -> Result<RunResult> {
    let mut child = Command::new(&command.program)
        .args(&command.args)
        .current_dir(&command.current_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Failed to spawn: {}", command.display()))?;

    // `Stdio::piped()` above guarantees these are `Some` on first `take()`.
    let stdout_pipe = child
        .stdout
        .take()
        .context("child stdout pipe missing despite Stdio::piped()")?;
    let stderr_pipe = child
        .stderr
        .take()
        .context("child stderr pipe missing despite Stdio::piped()")?;

    let stdout_handle = std::thread::spawn(move || relay(stdout_pipe));
    let stderr_handle = std::thread::spawn(move || relay(stderr_pipe));

    let status = child.wait().context("Failed to wait for child process")?;
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();

    Ok(RunResult {
        exit_status: status,
        stdout,
        stderr,
    })
}

/// Echo the child's output as it arrives, less floods of similar lines (see
/// [`echo`]), and return all of it.
fn relay(pipe: impl Read) -> String {
    let mut captured = String::new();
    let mut filter = RepeatFilter::default();
    // Everything is shown when asked for with `RUST_LOG=debug`.
    let show_all = enabled!(Level::DEBUG);
    for line in BufReader::new(pipe).lines() {
        let Ok(line) = line else { break };
        let verdict = filter.next(&line);
        if show_all {
            echo_child_line(&line);
        } else {
            echo_hidden(verdict.hidden_before);
            if verdict.show {
                echo_child_line(&line);
            }
        }
        captured.push_str(&line);
        captured.push('\n');
    }
    if !show_all {
        echo_hidden(filter.hidden());
    }
    captured
}

fn echo_hidden(count: usize) {
    if count > 0 {
        echo_child_line(&format!(
            "[rafn: {count} more lines like these hidden; RUST_LOG=debug shows them]"
        ));
    }
}

/// Show one line of the benchmark's own output as it printed it, without a
/// log-level prefix, so it reads the same as running the benchmark directly.
/// Goes to stderr: rafn's stdout carries its own results. Hidden when INFO is
/// filtered out (`RUST_LOG=warn`), as rafn's own progress lines are.
// The child's output is the point here, not diagnostics: print it verbatim.
#[allow(clippy::print_stderr)]
fn echo_child_line(line: &str) {
    if enabled!(Level::INFO) {
        eprintln!("{line}");
    }
}

/// Re-emit captured child stderr at ERROR level when INFO, which echoes it
/// live, is filtered out.
///
/// A run under `RUST_LOG=warn` or stricter would otherwise report only an
/// exit code and drop the compiler or benchmark diagnostics explaining the
/// failure. Nothing is re-emitted when INFO is enabled, since the lines have
/// already been shown once.
pub fn replay_stderr_on_failure(stderr: &str) {
    if enabled!(Level::INFO) {
        return;
    }
    for line in stderr.lines() {
        error!("{line}");
    }
}

// The tests drive a real subprocess through `sh`, so they only apply on unix.
#[cfg(all(test, unix))]
mod tests {
    use anyhow::Result;
    use std::path::PathBuf;
    use tempfile::TempDir;

    use super::*;

    fn shell_command(script: &str, current_dir: PathBuf) -> ProcessCommand {
        ProcessCommand {
            program: "sh".to_string(),
            args: vec!["-c".to_string(), script.to_string()],
            current_dir,
        }
    }

    #[test]
    fn captures_stdout_and_stderr_separately() -> Result<()> {
        let tmp = TempDir::new()?;
        let command = shell_command(
            "echo to-stdout; echo to-stderr >&2",
            tmp.path().to_path_buf(),
        );

        let result = run_benchmark(&command)?;

        assert!(result.exit_status.success());
        assert_eq!(result.stdout, "to-stdout\n");
        assert_eq!(result.stderr, "to-stderr\n");
        Ok(())
    }

    #[test]
    fn hidden_lines_are_still_captured() -> Result<()> {
        let tmp = TempDir::new()?;
        let command = shell_command(
            "for i in $(seq 1 500); do echo line $i; done",
            tmp.path().to_path_buf(),
        );

        let result = run_benchmark(&command)?;

        assert_eq!(result.stdout.lines().count(), 500);
        Ok(())
    }

    #[test]
    fn reports_non_zero_exit_status_without_failing() -> Result<()> {
        let tmp = TempDir::new()?;
        let command = shell_command("exit 3", tmp.path().to_path_buf());

        let result = run_benchmark(&command)?;

        assert!(!result.exit_status.success());
        assert_eq!(result.exit_status.code(), Some(3));
        Ok(())
    }

    #[test]
    fn spawn_failure_is_reported_as_error() -> Result<()> {
        let tmp = TempDir::new()?;
        let command = shell_command("true", tmp.path().join("does-not-exist"));

        let err = run_benchmark(&command)
            .err()
            .context("expected spawn to fail")?;

        assert!(err.to_string().contains("Failed to spawn"));
        Ok(())
    }
}
