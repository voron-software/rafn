//! Repository-local configuration loaded from `rafn.toml`.
//!
//! `rafn.toml` is discovered by walking up from the current directory toward
//! the filesystem root, stopping at the first match — the same pattern used
//! by `.gitignore`, `Cargo.toml`, `pyproject.toml`, etc. No git repository is
//! required for discovery.
//!
//! Loaded via the `config` crate so values layer file < env
//! (`RAFN_BACKEND__CLOUD__API_URL`, `RAFN_PROJECT__REPOSITORY__OWNER`, etc.),
//! with compiled defaults as the final fallback.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use super::RepositoryRef;

/// Which storage backend to use for snapshot reads and writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BackendType {
    /// The rafn cloud service when a credential is available (`RAFN_API_KEY`,
    /// or the GitHub Actions OIDC token), otherwise the local `.rafn/`
    /// directory. Lets rafn work with no account and no configuration, and
    /// switch to the cloud by providing a credential.
    #[default]
    Auto,
    /// Store and read snapshots from the local `.rafn/` directory.
    Local,
    /// Push snapshots to and read history from the rafn cloud service.
    Cloud,
}

/// `[backend.cloud]` section — rafn cloud service endpoint.
///
/// `api_key` is intentionally not a field here: it is always sourced from the
/// `RAFN_API_KEY` environment variable, never from `rafn.toml` (see
/// [`ApiKey`](super::ApiKey)).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CloudConfig {
    /// Base URL of the rafn cloud API.
    pub api_url: Option<String>,
}

/// `[backend]` section.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BackendSection {
    #[serde(rename = "type", default)]
    pub backend_type: BackendType,

    pub cloud: Option<CloudConfig>,
}

/// `[project]` section.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectConfig {
    /// Repository identity, used to resolve the remote backend's
    /// `RepositoryReference`/`SourceInformation`.
    pub repository: Option<RepositoryRef>,
}

/// `[bench]` section.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BenchConfig {
    /// Regression threshold percentage. A benchmark must be slower by more
    /// than this percentage before `rafn bench` treats it as a regression.
    pub threshold: Option<f64>,
}

/// Repo-level configuration from `rafn.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RepoConfig {
    #[serde(default)]
    pub backend: BackendSection,

    pub project: Option<ProjectConfig>,

    pub bench: Option<BenchConfig>,

    /// Directory that anchors snapshot storage and other repo-relative
    /// state. Resolved once during [`load`](Self::load): the directory
    /// containing the discovered `rafn.toml`, falling back to the git
    /// repository root, falling back to the current directory.
    #[serde(skip)]
    pub project_root: Option<PathBuf>,
}

impl RepoConfig {
    /// Load `rafn.toml` by walking from `cwd` toward the filesystem root,
    /// stopping at the first match, layered with `RAFN_`-prefixed
    /// environment variables. Falls back to compiled defaults when no
    /// `rafn.toml` is found.
    pub fn load() -> Result<Self> {
        let cwd = std::env::current_dir()?;
        let found = find_rafn_toml(&cwd);

        let mut config = Self::build(found.as_deref())?;

        config.project_root = found
            .as_ref()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .or_else(crate::env::git::detect_git_root)
            .or(Some(cwd));

        Ok(config)
    }

    /// Build the layered config from an optional `rafn.toml` path plus the
    /// given environment source.
    fn build_with_env(toml_path: Option<&Path>, env: config::Environment) -> Result<Self> {
        let mut builder = config::Config::builder();
        if let Some(path) = toml_path {
            builder = builder.add_source(config::File::from(path).required(false));
        }
        builder = builder.add_source(env);

        builder
            .build()
            .context("Failed to build configuration")?
            .try_deserialize()
            .context("Failed to parse configuration")
    }

    /// Build the layered config from an optional `rafn.toml` path plus
    /// `RAFN_`-prefixed environment variables (`__` as the nesting
    /// separator).
    fn build(toml_path: Option<&Path>) -> Result<Self> {
        Self::build_with_env(
            toml_path,
            config::Environment::with_prefix("RAFN")
                .prefix_separator("_")
                .separator("__"),
        )
    }

    /// Base URL from `[backend.cloud].api_url`, if set.
    pub fn cloud_api_url(&self) -> Option<&str> {
        self.backend
            .cloud
            .as_ref()
            .and_then(|c| c.api_url.as_deref())
    }

    /// Repository identity from `[project.repository]`, if set.
    pub fn project_repository(&self) -> Option<&RepositoryRef> {
        self.project.as_ref().and_then(|p| p.repository.as_ref())
    }

    /// Regression threshold from `[bench].threshold`, defaulting to 5 %.
    pub fn bench_threshold(&self) -> f64 {
        self.bench.as_ref().and_then(|b| b.threshold).unwrap_or(5.0)
    }

    /// Find the `rafn.toml` that [`load`](Self::load) would discover from
    /// `dir`, without loading it. Used by `rafn init` to detect an
    /// already-configured ancestor directory before scaffolding a new file.
    pub fn find_toml(dir: &Path) -> Option<PathBuf> {
        find_rafn_toml(dir)
    }
}

/// Walk up from `start` looking for `rafn.toml`, stopping at the first match.
/// Returns `None` once the filesystem root is reached without a match.
fn find_rafn_toml(start: &Path) -> Option<PathBuf> {
    let mut dir = start;
    loop {
        let candidate = dir.join("rafn.toml");
        if candidate.exists() {
            return Some(candidate);
        }
        dir = dir.parent()?;
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use std::fs;

    use super::*;

    #[test]
    fn test_find_rafn_toml_at_start() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::write(root.join("rafn.toml"), "")?;
        assert_eq!(find_rafn_toml(root), Some(root.join("rafn.toml")));
        Ok(())
    }

    #[test]
    fn test_find_rafn_toml_in_ancestor() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let sub = root.join("a").join("b");
        fs::create_dir_all(&sub)?;
        fs::write(root.join("rafn.toml"), "")?;
        assert_eq!(find_rafn_toml(&sub), Some(root.join("rafn.toml")));
        Ok(())
    }

    #[test]
    fn test_find_rafn_toml_not_found() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let sub = dir.path().join("a").join("b");
        fs::create_dir_all(&sub)?;
        // No rafn.toml anywhere in `dir`'s ancestry (assumed for a fresh tempdir).
        assert_eq!(find_rafn_toml(&sub), None);
        Ok(())
    }

    #[test]
    fn test_default_is_auto() {
        let cfg = RepoConfig::default();
        assert_eq!(cfg.backend.backend_type, BackendType::Auto);
        assert!(cfg.cloud_api_url().is_none());
    }

    #[test]
    fn test_api_key_env_var_is_never_loaded_into_the_config() -> Result<()> {
        // `RAFN_API_KEY` matches the `RAFN_` prefix this loader scans, so pin
        // that it is ignored rather than becoming repo config that could be
        // serialized back into a committed `rafn.toml`.
        let mut env = config::Map::new();
        env.insert(
            "RAFN_API_KEY".to_string(),
            "rk_live_supersecret".to_string(),
        );
        let env_source = config::Environment::with_prefix("RAFN")
            .prefix_separator("_")
            .separator("__")
            .source(Some(env));

        let cfg = RepoConfig::build_with_env(None, env_source)?;
        assert!(!toml::to_string_pretty(&cfg)?.contains("supersecret"));
        Ok(())
    }

    #[test]
    fn test_parse_auto_backend() -> Result<()> {
        let cfg: RepoConfig = toml::from_str("[backend]\ntype = \"auto\"\n")?;
        assert_eq!(cfg.backend.backend_type, BackendType::Auto);
        Ok(())
    }

    #[test]
    fn test_parse_local_backend() -> Result<()> {
        let toml = r#"
[backend]
type = "local"
"#;
        let cfg: RepoConfig = toml::from_str(toml)?;
        assert_eq!(cfg.backend.backend_type, BackendType::Local);
        Ok(())
    }

    #[test]
    fn test_parse_cloud_api_url() -> Result<()> {
        let toml = r#"
[backend]
type = "cloud"

[backend.cloud]
api_url = "https://api.rafn.dev"
"#;
        let cfg: RepoConfig = toml::from_str(toml)?;
        assert_eq!(cfg.backend.backend_type, BackendType::Cloud);
        assert_eq!(cfg.cloud_api_url(), Some("https://api.rafn.dev"));
        Ok(())
    }

    #[test]
    fn test_parse_project_repository() -> Result<()> {
        let toml = r#"
[project.repository]
owner = "acme"
repository = "perf-suite"
"#;
        let cfg: RepoConfig = toml::from_str(toml)?;
        assert_eq!(
            cfg.project_repository(),
            Some(&RepositoryRef {
                forge: "github.com".to_string(),
                owner: "acme".to_string(),
                repository: "perf-suite".to_string(),
            })
        );
        Ok(())
    }

    #[test]
    fn test_parse_project_repository_with_forge() -> Result<()> {
        let toml = r#"
[project.repository]
forge = "gitlab.com"
owner = "acme"
repository = "perf-suite"
"#;
        let cfg: RepoConfig = toml::from_str(toml)?;
        assert_eq!(
            cfg.project_repository().map(|r| r.forge.as_str()),
            Some("gitlab.com")
        );
        Ok(())
    }

    #[test]
    fn test_parse_bench_threshold() -> Result<()> {
        let toml = r#"
[bench]
threshold = 10.0
"#;
        let cfg: RepoConfig = toml::from_str(toml)?;
        assert_eq!(cfg.bench_threshold(), 10.0);
        Ok(())
    }

    #[test]
    fn test_default_bench_threshold() {
        let cfg = RepoConfig::default();
        assert_eq!(cfg.bench_threshold(), 5.0);
    }

    #[test]
    fn test_missing_optional_sections() -> Result<()> {
        let toml = r#"
[backend]
type = "local"
"#;
        let cfg: RepoConfig = toml::from_str(toml)?;
        assert!(cfg.cloud_api_url().is_none());
        assert!(cfg.project_repository().is_none());
        assert_eq!(cfg.bench_threshold(), 5.0);
        Ok(())
    }

    #[test]
    fn test_invalid_backend_type_rejected() {
        let toml = r#"
[backend]
type = "remote"
"#;
        let result: std::result::Result<RepoConfig, _> = toml::from_str(toml);
        assert!(result.is_err());
    }

    #[test]
    fn test_build_with_no_file_uses_defaults() -> Result<()> {
        let cfg = RepoConfig::build(None)?;
        assert_eq!(cfg.backend.backend_type, BackendType::Auto);
        assert!(cfg.project_repository().is_none());
        Ok(())
    }

    #[test]
    fn test_build_reads_toml_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("rafn.toml");
        fs::write(
            &path,
            r#"
[backend]
type = "local"

[project.repository]
owner = "acme"
repository = "perf-suite"
"#,
        )?;

        let cfg = RepoConfig::build(Some(&path))?;
        assert_eq!(cfg.backend.backend_type, BackendType::Local);
        assert_eq!(
            cfg.project_repository().map(|r| r.owner.as_str()),
            Some("acme")
        );
        Ok(())
    }

    #[test]
    fn test_env_override_for_project_repository_owner() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("rafn.toml");
        fs::write(
            &path,
            r#"
[project.repository]
owner = "from-file"
repository = "perf-suite"
"#,
        )?;

        // Inject a fake environment rather than mutating real process env
        // vars, so this test can't race with others reading RAFN_* vars.
        let mut env = config::Map::new();
        env.insert(
            "RAFN_PROJECT__REPOSITORY__OWNER".to_string(),
            "from-env".to_string(),
        );
        let env_source = config::Environment::with_prefix("RAFN")
            .prefix_separator("_")
            .separator("__")
            .source(Some(env));

        let cfg = RepoConfig::build_with_env(Some(&path), env_source)?;
        assert_eq!(
            cfg.project_repository().map(|r| r.owner.as_str()),
            Some("from-env")
        );
        Ok(())
    }
}
