//! `rafn config` reads and writes the user configuration under `$HOME`.

use std::process::Command;

use anyhow::{Result, ensure};
use tempfile::TempDir;

fn rafn_config(home: &TempDir, args: &[&str]) -> Result<std::process::Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_rafn"))
        .arg("config")
        .args(args)
        .env("HOME", home.path())
        .env_remove("XDG_CONFIG_HOME")
        .output()?)
}

#[test]
fn config_get_reads_a_known_key_and_refuses_an_unknown_one() -> Result<()> {
    let home = TempDir::new()?;

    let known = rafn_config(&home, &["get", "cloud.api_url"])?;
    ensure!(known.status.success(), "known key failed: {known:?}");
    ensure!(!String::from_utf8_lossy(&known.stdout).trim().is_empty());

    let unknown = rafn_config(&home, &["get", "no.such.key"])?;
    ensure!(
        !unknown.status.success(),
        "unknown key succeeded: {unknown:?}"
    );
    let stderr = String::from_utf8_lossy(&unknown.stderr);
    ensure!(
        stderr.contains("Unknown configuration key: no.such.key"),
        "stderr: {stderr}"
    );
    ensure!(
        !stderr.contains("rafn::"),
        "error line names a module: {stderr}"
    );
    Ok(())
}
