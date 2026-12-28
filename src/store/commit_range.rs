//! Reading the stored results of a range of commits, one commit at a time.

use std::collections::VecDeque;

use anyhow::Result;

use super::LocalBackend;
use super::remote::RemoteCommitRange;
use crate::proto::pb::BenchmarkSet;

/// The commits of a range that have stored results, in the order asked for.
/// Dropping it early reads no further.
#[derive(Debug)]
pub enum CommitRange {
    Local {
        backend: LocalBackend,
        commits: VecDeque<String>,
    },
    Remote(Box<RemoteCommitRange>),
}

impl CommitRange {
    /// The next commit that has results, and those results.
    pub async fn next(&mut self) -> Result<Option<(String, Vec<BenchmarkSet>)>> {
        match self {
            Self::Local { backend, commits } => {
                while let Some(commit) = commits.pop_front() {
                    if let Some(sets) = backend.load(&commit)? {
                        return Ok(Some((commit, sets)));
                    }
                }
                Ok(None)
            }
            Self::Remote(range) => range.next().await,
        }
    }
}
