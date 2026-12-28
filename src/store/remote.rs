//! Remote benchmark store backed entirely by gRPC.
//!
//! Every RPC goes through `channel::connect`, which owns TLS and the
//! interceptor that authenticates the call, and every failed RPC is mapped
//! through `auth::RpcError`. Nothing in this module builds a channel or
//! interprets a `Status` on its own.

use anyhow::{Context, Result};
use tonic::{Status, Streaming};

use crate::comparison;
use crate::config::{
    Credential, CredentialError, CredentialKind, CredentialSource, EffectiveConfig, RepositoryRef,
};
use crate::proto::benchmark::timestamp_to_millis;
use crate::proto::pb::{
    BenchmarkComparison, BenchmarkSet, CompareCommitsRequest, CompareCommitsResponse,
    ComparisonSummary, GetBenchmarkTrendRequest, GetCommitBenchmarksRequest,
    GetCommitRangeBenchmarksRequest, GetCommitRangeBenchmarksResponse, GetRepositoryTrendsRequest,
    PushResultsRequest, RepositoryReference, SeriesKey, Verdict, benchmark_comparison,
};

use super::{Backend, CommitRange, TrendDataPoint, TrendQuery, require_repository};
use auth::RpcError;
use channel::{Client, ServiceUrl};

mod auth;
mod channel;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub struct RemoteBackend {
    url: ServiceUrl,
    credential: Credential,
    repository: Option<RepositoryRef>,
}

impl RemoteBackend {
    /// Build a backend for read operations (trend/compare), which require a
    /// resolved repository identity and a credential: `RAFN_API_KEY`, or inside
    /// GitHub Actions the job's OIDC token (see [`CredentialSource`]).
    pub async fn from_effective(effective: EffectiveConfig) -> Result<Self> {
        Self::from_effective_with_source(effective, CredentialSource::from_env()).await
    }

    /// Build a backend for `rafn push`, which reads repository identity from
    /// each snapshot's `SourceInformation` rather than from config.
    pub async fn for_push(effective: EffectiveConfig) -> Result<Self> {
        Self::for_push_with_source(effective, CredentialSource::from_env()).await
    }

    // The `_with_source` variants take the already-chosen credential source so
    // tests can cover the missing/invalid cases without mutating the process
    // environment.
    async fn from_effective_with_source(
        effective: EffectiveConfig,
        source: Result<CredentialSource, CredentialError>,
    ) -> Result<Self> {
        let repository = require_repository(&effective)?;
        Self::new(&effective.endpoint, source, Some(repository)).await
    }

    async fn for_push_with_source(
        effective: EffectiveConfig,
        source: Result<CredentialSource, CredentialError>,
    ) -> Result<Self> {
        Self::new(&effective.endpoint, source, None).await
    }

    async fn new(
        endpoint: &str,
        source: Result<CredentialSource, CredentialError>,
        repository: Option<RepositoryRef>,
    ) -> Result<Self> {
        // Everything that can fail without I/O comes first, in the order a
        // user is likely to hit it: the credential source is the failure a
        // fresh install or a fork PR meets, and its message says how to fix
        // it. Only then does `resolve` make the one network request, if the
        // credential needs it (a GitHub Actions OIDC token). So credential and
        // URL problems still surface before any connection to the service, and
        // a bad URL never costs a token request.
        let source = source?;
        let url = ServiceUrl::parse(endpoint)?;
        let credential = source.resolve().await?;
        Ok(Self {
            url,
            credential,
            repository,
        })
    }

    pub fn repository(&self) -> Option<&RepositoryRef> {
        self.repository.as_ref()
    }

    pub fn endpoint(&self) -> String {
        self.url.to_string()
    }

    pub async fn connect_push(&self) -> Result<BenchmarkClient> {
        Ok(BenchmarkClient {
            inner: self.connect().await?,
            url: self.url.clone(),
            credential: self.credential.kind(),
        })
    }

    async fn connect(&self) -> Result<Client> {
        channel::connect(&self.url, &self.credential).await
    }

    /// Adapter for `map_err` on an RPC result, naming the call for the error.
    fn rpc_error(&self, rpc: &'static str) -> impl FnOnce(Status) -> RpcError + '_ {
        move |status| RpcError::from_status(status, rpc, &self.url, self.credential.kind())
    }
}

fn repository_ref(repository: Option<&RepositoryRef>) -> Option<RepositoryReference> {
    repository.map(RepositoryRef::to_proto)
}

const COMMIT_RANGE_RPC: &str = "get_commit_range_benchmarks";

/// A range of commits as the service streams it, one message per commit.
#[derive(Debug)]
pub struct RemoteCommitRange {
    messages: Streaming<GetCommitRangeBenchmarksResponse>,
    /// Names the service when the stream fails partway.
    backend: RemoteBackend,
}

impl RemoteCommitRange {
    pub async fn next(&mut self) -> Result<Option<(String, Vec<BenchmarkSet>)>> {
        let message = self
            .messages
            .message()
            .await
            .map_err(self.backend.rpc_error(COMMIT_RANGE_RPC))?;
        Ok(message.map(|commit| (commit.commit_sha, commit.benchmark_sets)))
    }
}

impl Backend for RemoteBackend {
    async fn benchmarks_for_commit(&self, commit_sha: &str) -> Result<Vec<BenchmarkSet>> {
        let mut client = self.connect().await?;

        let response = client
            .get_commit_benchmarks(GetCommitBenchmarksRequest {
                repository: repository_ref(self.repository.as_ref()),
                commit_sha: commit_sha.to_string(),
                metric_name: Some("wall_time".to_string()),
                benchmark_name: None,
            })
            .await
            .map_err(self.rpc_error("get_commit_benchmarks"))?;

        Ok(response.into_inner().benchmark_sets)
    }

    async fn commit_range(&self, commits: &[String]) -> Result<CommitRange> {
        let mut client = self.connect().await?;

        let messages = client
            .get_commit_range_benchmarks(GetCommitRangeBenchmarksRequest {
                repository: repository_ref(self.repository.as_ref()),
                commit_shas: commits.to_vec(),
                metric_name: Some("wall_time".to_string()),
                benchmark_name: None,
            })
            .await
            .map_err(self.rpc_error(COMMIT_RANGE_RPC))?
            .into_inner();

        Ok(CommitRange::Remote(Box::new(RemoteCommitRange {
            messages,
            backend: self.clone(),
        })))
    }

    async fn trend(&self, query: TrendQuery) -> Result<Vec<TrendDataPoint>> {
        let mut client = self.connect().await?;

        let mut data_points: Vec<TrendDataPoint> = if let Some(name) = query.benchmark_name {
            let response = client
                .get_benchmark_trend(GetBenchmarkTrendRequest {
                    repository: repository_ref(self.repository.as_ref()),
                    benchmark_name: name.clone(),
                    metric_name: "wall_time".to_string(),
                    limit: Some(query.limit),
                    // Not yet exposed as CLI flags; `None` keeps the
                    // all-bindings/all-branches behavior `rafn trend` has today.
                    parameters_json: None,
                    branch: None,
                })
                .await
                .map_err(self.rpc_error("get_benchmark_trend"))?;

            response
                .into_inner()
                .trend
                .map(|trend| {
                    trend
                        .points
                        .iter()
                        .map(|p| TrendDataPoint {
                            benchmark_name: trend.benchmark_name.clone(),
                            commit_sha: p.commit_sha.clone(),
                            timestamp: p.timestamp.as_ref().map(timestamp_to_millis).unwrap_or(0),
                            mean_ns: p.statistics.as_ref().and_then(|s| s.mean).unwrap_or(0.0),
                            median_ns: p.statistics.as_ref().and_then(|s| s.median).unwrap_or(0.0),
                            stddev_ns: p.statistics.as_ref().and_then(|s| s.stddev).unwrap_or(0.0),
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            let response = client
                .get_repository_trends(GetRepositoryTrendsRequest {
                    repository: repository_ref(self.repository.as_ref()),
                    metric_name: Some("wall_time".to_string()),
                    limit: Some(query.limit),
                })
                .await
                .map_err(self.rpc_error("get_repository_trends"))?;

            response
                .into_inner()
                .trends
                .iter()
                .flat_map(|trend| {
                    trend.points.iter().map(|p| TrendDataPoint {
                        benchmark_name: trend.benchmark_name.clone(),
                        commit_sha: p.commit_sha.clone(),
                        timestamp: p.timestamp.as_ref().map(timestamp_to_millis).unwrap_or(0),
                        mean_ns: p.statistics.as_ref().and_then(|s| s.mean).unwrap_or(0.0),
                        median_ns: p.statistics.as_ref().and_then(|s| s.median).unwrap_or(0.0),
                        stddev_ns: p.statistics.as_ref().and_then(|s| s.stddev).unwrap_or(0.0),
                    })
                })
                .collect()
        };

        data_points.reverse();
        Ok(data_points)
    }

    async fn compare_commits(
        &self,
        base: &str,
        head: &str,
        threshold_pct: f64,
    ) -> Result<comparison::Report> {
        let mut client = self.connect().await?;

        let response = client
            .compare_commits(CompareCommitsRequest {
                repository: repository_ref(self.repository.as_ref()),
                base_commit_sha: base.to_string(),
                head_commit_sha: head.to_string(),
                regression_threshold_pct: Some(threshold_pct),
            })
            .await
            .map_err(|status| {
                // The service answers NOT_FOUND when either commit has no
                // results; its message names which one.
                if status.code() == tonic::Code::NotFound {
                    anyhow::Error::new(crate::store::MissingSnapshot(status.message().to_string()))
                } else {
                    anyhow::Error::new(self.rpc_error("compare_commits")(status))
                }
            })?;

        report_from_proto(response.into_inner())
    }
}

/// Map a `CompareCommitsResponse` back into the CLI's local [`comparison::Report`],
/// the reverse of rafn-backend's `proto_comparison`/`proto_summary` mapping
/// (`crates/api/src/grpc/benchmark_service.rs`).
fn report_from_proto(response: CompareCommitsResponse) -> Result<comparison::Report> {
    let comparisons = response
        .comparisons
        .into_iter()
        .map(comparison_from_proto)
        .collect::<Result<Vec<_>>>()?;
    let summary = response
        .summary
        .context("compare_commits response is missing its summary")?;

    Ok(comparison::Report {
        comparisons,
        summary: summary_from_proto(summary),
    })
}

fn comparison_from_proto(comparison: BenchmarkComparison) -> Result<comparison::Comparison> {
    let key = comparison
        .key
        .context("benchmark comparison is missing its key")?;
    let outcome = comparison
        .outcome
        .context("benchmark comparison is missing its outcome")?;

    Ok(comparison::Comparison {
        key: series_key_from_proto(key),
        outcome: outcome_from_proto(outcome),
    })
}

fn series_key_from_proto(key: SeriesKey) -> comparison::SeriesKey {
    comparison::SeriesKey {
        benchmark_name: key.benchmark_name,
        metric_name: key.metric_name,
        parameters_json: key.parameters_json,
        branch: key.branch,
    }
}

fn verdict_from_proto(verdict: i32) -> comparison::Verdict {
    match Verdict::try_from(verdict).unwrap_or(Verdict::Unchanged) {
        Verdict::Regressed => comparison::Verdict::Regressed,
        Verdict::Improved => comparison::Verdict::Improved,
        Verdict::Unchanged | Verdict::Unspecified => comparison::Verdict::Unchanged,
    }
}

fn outcome_from_proto(outcome: benchmark_comparison::Outcome) -> comparison::Outcome {
    match outcome {
        benchmark_comparison::Outcome::Compared(delta) => comparison::Outcome::Compared {
            unit: comparison::series::unit_name(delta.unit),
            base_mean: delta.base_mean,
            head_mean: delta.head_mean,
            diff: delta.diff,
            diff_pct: delta.diff_pct,
            verdict: verdict_from_proto(delta.verdict),
        },
        benchmark_comparison::Outcome::Added(point) => comparison::Outcome::Added {
            unit: comparison::series::unit_name(point.unit),
            head_mean: point.mean,
        },
        benchmark_comparison::Outcome::Removed(point) => comparison::Outcome::Removed {
            unit: comparison::series::unit_name(point.unit),
            base_mean: point.mean,
        },
        benchmark_comparison::Outcome::Incomparable(mismatch) => {
            comparison::Outcome::Incomparable {
                base_unit: comparison::series::unit_name(mismatch.base_unit),
                head_unit: comparison::series::unit_name(mismatch.head_unit),
            }
        }
        benchmark_comparison::Outcome::Invalid(invalid) => comparison::Outcome::Invalid {
            reason: invalid.reason,
        },
    }
}

fn summary_from_proto(summary: ComparisonSummary) -> comparison::Summary {
    comparison::Summary {
        regressed: summary.regressed,
        improved: summary.improved,
        unchanged: summary.unchanged,
        added: summary.added,
        removed: summary.removed,
        unassessable: summary.unassessable,
        threshold_pct: summary.threshold_pct,
        has_regressions: summary.has_regressions,
    }
}

#[derive(Debug)]
pub struct BenchmarkClient {
    inner: Client,
    url: ServiceUrl,
    /// Only to word a refusal; the credential itself lives in the interceptor.
    credential: CredentialKind,
}

impl BenchmarkClient {
    pub async fn submit(&mut self, benchmark_sets: Vec<BenchmarkSet>) -> Result<u32> {
        let response = self
            .inner
            .push_results(PushResultsRequest { benchmark_sets })
            .await
            .map_err(|status| {
                RpcError::from_status(status, "push_results", &self.url, self.credential)
            })?;

        Ok(response.into_inner().benchmarks_pushed)
    }
}
