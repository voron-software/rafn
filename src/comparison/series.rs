//! Snapshot benchmark sets flattened into the per-series means [`compare`]
//! takes, keyed like the rafn-backend side.
//!
//! [`compare`]: super::compare

use crate::proto::benchmark::statistic_mean_ns;
use crate::proto::pb::{Benchmark, BenchmarkSet, Unit, parameter_value};

use super::{SeriesKey, SeriesMean};

/// Map the proto `Unit` enum to the lowercase string [`compare`](super::compare) operates on
/// (e.g. `UNIT_NANOSECONDS` -> `"nanoseconds"`), matching the string
/// `db::rows::unit_name` produces on the rafn-backend side.
pub fn unit_name(unit: i32) -> String {
    Unit::try_from(unit)
        .map(|u| u.as_str_name())
        .unwrap_or("UNIT_UNSPECIFIED")
        .strip_prefix("UNIT_")
        .unwrap_or("UNSPECIFIED")
        .to_ascii_lowercase()
}

fn parameter_value_json(value: &crate::proto::pb::ParameterValue) -> serde_json::Value {
    match value.value.as_ref() {
        Some(parameter_value::Value::IntValue(v)) => serde_json::json!(v),
        Some(parameter_value::Value::DoubleValue(v)) => serde_json::json!(v),
        Some(parameter_value::Value::BoolValue(v)) => serde_json::json!(v),
        Some(parameter_value::Value::StringValue(v)) => serde_json::json!(v),
        None => serde_json::Value::Null,
    }
}

/// Canonical JSON for a benchmark's parameter bindings, matching
/// `db::rows::parameters_json` on the rafn-backend side (both rely on
/// `serde_json::Map`'s default `BTreeMap` backing for deterministic,
/// sorted-key output — neither crate enables the `preserve_order` feature).
fn parameters_json(benchmark: &Benchmark) -> String {
    let parameters = benchmark
        .parameters
        .iter()
        .map(|(name, value)| (name.clone(), parameter_value_json(value)))
        .collect::<serde_json::Map<_, _>>();
    serde_json::to_string(&parameters).unwrap_or_else(|_| "{}".to_string())
}

/// Flatten a snapshot's benchmark sets into per-series means, keyed the same
/// way as a `CompareCommits` response, so a local comparison and a remote one
/// read identically.
pub fn flatten_series(sets: &[BenchmarkSet]) -> Vec<SeriesMean> {
    sets.iter()
        .flat_map(|set| {
            let unit = unit_name(set.unit);
            let branch = set
                .source
                .as_ref()
                .and_then(|s| s.branch.clone())
                .unwrap_or_default();
            set.benchmarks.iter().filter_map(move |benchmark| {
                let mean = statistic_mean_ns(benchmark)?;
                Some(SeriesMean {
                    key: SeriesKey {
                        benchmark_name: benchmark.name.clone(),
                        metric_name: set.metric_name.clone(),
                        parameters_json: parameters_json(benchmark),
                        branch: branch.clone(),
                    },
                    unit: unit.clone(),
                    mean,
                })
            })
        })
        .collect()
}
