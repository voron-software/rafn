//! Git repository detection utilities.

use anyhow::{Context as _, Result, ensure};
use std::fmt;
use std::path::PathBuf;
use std::process::Command;
use url::Url;

use crate::config::RepositoryRef;

/// Git repository information.
#[derive(Debug)]
pub struct GitInfo {
    pub repository: Option<RepositoryRef>,
    pub commit_sha: Option<CommitSha>,
    pub branch: Option<String>,
}

impl GitInfo {
    /// Merge CLI-provided overrides with autodetected git info.
    /// Returns resolved (commit, branch) with an error for a missing commit or
    /// an override that does not name a commit.
    pub fn resolve(
        commit: Option<String>,
        branch: Option<String>,
    ) -> (Result<CommitSha>, Option<String>) {
        let git_info = detect_git_info();

        let commit_sha = match commit {
            Some(rev) => resolve_commit(&rev),
            None => git_info
                .commit_sha
                .context("Could not detect commit. Use --commit or set RAFN_COMMIT"),
        };
        let branch_resolved = branch.or(git_info.branch);

        (commit_sha, branch_resolved)
    }
}

/// Detect git repository information from the current directory.
pub fn detect_git_info() -> GitInfo {
    GitInfo {
        repository: detect_repository(),
        commit_sha: detect_commit_sha(),
        branch: detect_branch(),
    }
}

/// Detect the repository identity from the `origin` remote URL, parsing the
/// host as `forge` and the remaining path as `owner/repository`.
pub fn detect_repository() -> Option<RepositoryRef> {
    let output = Command::new("git")
        .args(["remote", "get-url", "origin"])
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let url = String::from_utf8_lossy(&output.stdout).trim().to_string();
    extract_repo_from_url(&url)
}

/// A commit's full object name: 40 hex digits (SHA-1) or 64 (SHA-256),
/// lowercase as git prints it. The service keys results by this exact form,
/// so an abbreviated hash or a ref name never reaches it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CommitSha(String);

impl CommitSha {
    /// `Some` only for a full-length hex object name.
    pub fn parse(s: &str) -> Option<Self> {
        let full_length = matches!(s.len(), 40 | 64);
        (full_length && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| Self(s.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CommitSha {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Resolve a commit-ish (abbreviated hash, branch, tag, `HEAD~2`, ...) to the
/// full SHA of the commit it names, using the git repository in the cwd.
pub fn resolve_commit(rev: &str) -> Result<CommitSha> {
    resolve_commit_in(rev, None)
}

/// [`resolve_commit`] against the repository at `dir`, or the cwd for `None`.
fn resolve_commit_in(rev: &str, dir: Option<&std::path::Path>) -> Result<CommitSha> {
    // A full SHA is taken as given: CI checkouts are often shallow, so the
    // commit may be one the local clone never fetched, and some runs happen
    // outside any git checkout at all.
    if let Some(sha) = CommitSha::parse(rev) {
        return Ok(sha);
    }
    let mut git = Command::new("git");
    if let Some(dir) = dir {
        git.arg("-C").arg(dir);
    }
    let output = git
        .args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
        .arg(format!("{rev}^{{commit}}"))
        .output()
        .with_context(|| format!("Failed to run git to resolve `{rev}` to a commit"))?;
    ensure!(
        output.status.success(),
        "`{rev}` does not name a commit in this git repository. \
         Pass a full commit SHA, or a ref or abbreviated hash git can resolve here"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    CommitSha::parse(stdout.trim())
        .with_context(|| format!("git resolved `{rev}` to an unexpected object name"))
}

/// The subject line of `commit`'s message, or `None` when git does not have
/// the commit (a shallow CI checkout, or no repository at all). GitHub's
/// synthetic pull request merge commits ("Merge <sha> into <sha>") say
/// nothing about the change, so they count as having no subject.
pub fn commit_subject(commit: &str) -> Option<String> {
    commit_subject_in(commit, None)
}

fn commit_subject_in(commit: &str, dir: Option<&std::path::Path>) -> Option<String> {
    let mut git = Command::new("git");
    if let Some(dir) = dir {
        git.arg("-C").arg(dir);
    }
    let output = git
        .args(["log", "-1", "--format=%s", "--end-of-options", commit])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let subject = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!subject.is_empty() && !is_synthetic_merge_subject(&subject)).then_some(subject)
}

fn is_synthetic_merge_subject(subject: &str) -> bool {
    let mut words = subject.split(' ');
    matches!(
        (words.next(), words.next(), words.next(), words.next(), words.next()),
        (Some("Merge"), Some(a), Some("into"), Some(b), None)
            if CommitSha::parse(a).is_some() && CommitSha::parse(b).is_some()
    )
}

fn detect_commit_sha() -> Option<CommitSha> {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;

    if output.status.success() {
        CommitSha::parse(String::from_utf8_lossy(&output.stdout).trim())
    } else {
        None
    }
}

/// Whether the working tree has uncommitted changes to tracked files that
/// can affect benchmark results. Untracked files are ignored, since build
/// output is routinely left untracked, and so are `rafn.toml` and
/// `.gitignore` in `project_root`, which `rafn init` writes. `None` outside a
/// git repository.
pub fn has_uncommitted_changes(project_root: &std::path::Path) -> Option<bool> {
    let output = Command::new("git")
        .arg("-C")
        .arg(project_root)
        .args([
            "status",
            "--porcelain",
            "--untracked-files=no",
            "--",
            ":/",
            ":(exclude)rafn.toml",
            ":(exclude).gitignore",
        ])
        .output()
        .ok()?;
    output.status.success().then_some(!output.stdout.is_empty())
}

/// Whether the repository in the cwd is a shallow clone, whose history stops
/// short of the real one.
pub fn is_shallow() -> bool {
    Command::new("git")
        .args(["rev-parse", "--is-shallow-repository"])
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout.starts_with(b"true"))
}

/// How far back `rafn bench` looks for an earlier commit's snapshot.
pub const ANCESTOR_SEARCH_LIMIT: usize = 1000;

/// `commit` and up to `limit - 1` of its first-parent ancestors, newest
/// first. `None` when git cannot walk the history, for example outside a
/// repository or for a commit a shallow clone does not have.
pub fn first_parent_history(commit: &str, limit: usize) -> Option<Vec<String>> {
    let output = Command::new("git")
        .args(["rev-list", "--first-parent"])
        .arg(format!("--max-count={limit}"))
        .arg("--end-of-options")
        .arg(commit)
        .output()
        .ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_string)
            .collect()
    })
}

/// First 12 characters of a commit SHA, for messages and tables.
pub fn short_sha(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

/// Absolute path of the git repository root containing the cwd, via
/// `git rev-parse --show-toplevel`. `None` when not inside a git repo.
pub fn detect_git_root() -> Option<PathBuf> {
    let output = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()))
}

fn detect_branch() -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()?;

    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        None
    }
}

/// Parse a git remote URL into a [`RepositoryRef`], taking the host as
/// `forge` and the remaining path as `owner/repository`.
fn extract_repo_from_url(url: &str) -> Option<RepositoryRef> {
    // Git's SCP-like syntax (`[user@]host:path`, e.g.
    // `git@github.com:owner/repo.git`) isn't a URL; rewrite it to the
    // equivalent `ssh://` form so it can go through the same parser as
    // `https://`/`ssh://` remotes.
    let normalized = if url.contains("://") {
        url.to_string()
    } else {
        let (host_part, path_part) = url.split_once(':')?;
        format!("ssh://{host_part}/{path_part}")
    };

    let parsed = Url::parse(&normalized).ok()?;
    let forge = parsed.host_str()?.to_string();

    let path = parsed
        .path()
        .trim_start_matches('/')
        .trim_end_matches(".git");
    let (owner, repository) = path.split_once('/')?;

    Some(RepositoryRef {
        forge,
        owner: owner.to_string(),
        repository: repository.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA1: &str = "3aa1aaeb3bda42cee1be288ae596b3b6c5e2d98a";

    #[test]
    fn commit_sha_accepts_full_sha1_and_sha256_names_lowercased() {
        assert_eq!(
            CommitSha::parse(&SHA1.to_ascii_uppercase()).map(|s| s.to_string()),
            Some(SHA1.to_string())
        );
        let sha256 = "a".repeat(64);
        assert_eq!(
            CommitSha::parse(&sha256).map(|s| s.to_string()),
            Some(sha256)
        );
    }

    #[test]
    fn commit_sha_rejects_abbreviations_refs_and_non_hex() {
        for rev in [
            "",
            "3aa1aae",
            &SHA1[..39],
            &format!("{SHA1}0"),
            "main",
            &"g".repeat(40),
        ] {
            assert_eq!(CommitSha::parse(rev), None, "{rev:?}");
        }
    }

    /// A repository with two commits on `main`, the first tagged `v1`.
    struct Repo {
        dir: tempfile::TempDir,
        first: String,
        second: String,
    }

    impl Repo {
        fn new() -> Result<Self> {
            let dir = tempfile::TempDir::new()?;
            let git = |args: &[&str]| -> Result<String> {
                let output = Command::new("git")
                    .arg("-C")
                    .arg(dir.path())
                    .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                    .args(args)
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .output()?;
                ensure!(output.status.success(), "git {args:?} failed");
                Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
            };
            git(&["init", "--quiet", "--initial-branch=main"])?;
            git(&["commit", "--quiet", "--allow-empty", "-m", "first"])?;
            git(&["tag", "-a", "v1", "-m", "v1"])?;
            let first = git(&["rev-parse", "HEAD"])?;
            git(&["commit", "--quiet", "--allow-empty", "-m", "second"])?;
            let second = git(&["rev-parse", "HEAD"])?;
            Ok(Self { dir, first, second })
        }

        fn resolve(&self, rev: &str) -> Result<String> {
            resolve_commit_in(rev, Some(self.dir.path())).map(|sha| sha.to_string())
        }
    }

    #[test]
    fn resolve_commit_expands_commit_ish_to_the_full_sha() -> Result<()> {
        let repo = Repo::new()?;
        assert_eq!(repo.resolve(&repo.second[..7])?, repo.second);
        assert_eq!(repo.resolve("main")?, repo.second);
        assert_eq!(repo.resolve("HEAD")?, repo.second);
        assert_eq!(repo.resolve("HEAD~1")?, repo.first);
        // An annotated tag names a tag object; the commit it points at is meant.
        assert_eq!(repo.resolve("v1")?, repo.first);
        Ok(())
    }

    #[test]
    fn commit_subject_reads_the_first_line_and_skips_unknown_commits() -> Result<()> {
        let repo = Repo::new()?;
        let dir = Some(repo.dir.path());
        assert_eq!(
            commit_subject_in(&repo.first, dir).as_deref(),
            Some("first")
        );
        assert_eq!(commit_subject_in("HEAD", dir).as_deref(), Some("second"));
        assert_eq!(commit_subject_in(SHA1, dir), None);
        Ok(())
    }

    #[test]
    fn synthetic_pull_request_merge_subjects_are_skipped() {
        let merge = format!("Merge {SHA1} into {}", "b".repeat(40));
        assert!(is_synthetic_merge_subject(&merge));
        for subject in [
            "Merge branch 'main' into feature",
            "Merge pull request #12 from owner/branch",
            &format!("Merge {SHA1} into main"),
        ] {
            assert!(!is_synthetic_merge_subject(subject), "{subject:?}");
        }
    }

    #[test]
    fn resolve_commit_takes_a_full_sha_as_given_even_if_unknown_locally() -> Result<()> {
        let repo = Repo::new()?;
        assert_eq!(repo.resolve(SHA1)?, SHA1);
        Ok(())
    }

    #[test]
    fn resolve_commit_rejects_revisions_that_name_no_commit() -> Result<()> {
        let repo = Repo::new()?;
        for rev in ["no-such-branch", "", "--all", "HEAD^{tree}"] {
            let err = repo.resolve(rev).err().map(|e| e.to_string());
            assert!(
                err.as_deref()
                    .is_some_and(|e| e.contains("does not name a commit")),
                "{rev:?}: {err:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn test_extract_repo_ssh() {
        assert_eq!(
            extract_repo_from_url("git@github.com:owner/repo.git"),
            Some(RepositoryRef {
                forge: "github.com".to_string(),
                owner: "owner".to_string(),
                repository: "repo".to_string(),
            })
        );
    }

    #[test]
    fn test_extract_repo_https() {
        assert_eq!(
            extract_repo_from_url("https://github.com/owner/repo.git"),
            Some(RepositoryRef {
                forge: "github.com".to_string(),
                owner: "owner".to_string(),
                repository: "repo".to_string(),
            })
        );
    }

    #[test]
    fn test_extract_repo_https_no_git_suffix() {
        assert_eq!(
            extract_repo_from_url("https://github.com/owner/repo"),
            Some(RepositoryRef {
                forge: "github.com".to_string(),
                owner: "owner".to_string(),
                repository: "repo".to_string(),
            })
        );
    }

    #[test]
    fn test_extract_repo_https_with_credentials() {
        assert_eq!(
            extract_repo_from_url("https://x-access-token@github.com/owner/repo.git"),
            Some(RepositoryRef {
                forge: "github.com".to_string(),
                owner: "owner".to_string(),
                repository: "repo".to_string(),
            })
        );
    }

    #[test]
    fn test_extract_repo_gitlab_ssh() {
        assert_eq!(
            extract_repo_from_url("git@gitlab.com:owner/repo.git"),
            Some(RepositoryRef {
                forge: "gitlab.com".to_string(),
                owner: "owner".to_string(),
                repository: "repo".to_string(),
            })
        );
    }
}
