//! Finding the result files a benchmark run wrote, per framework.

use anyhow::{Context, Result};
use serde_json::Value;
use std::path::Path;

use crate::runner::framework::ResultsStrategy;

#[derive(Debug)]
pub struct BenchmarkResult {
    pub name: String,
    pub data: Value,
}

pub fn discover_results(
    strategy: &ResultsStrategy,
    results_dir_override: Option<&Path>,
) -> Result<Vec<BenchmarkResult>> {
    match strategy {
        ResultsStrategy::CriterionDirectory(default_dir) => {
            let dir = results_dir_override.unwrap_or(default_dir);
            scan_criterion_directory(dir)
        }
        ResultsStrategy::JsonFile(default_file) => {
            if let Some(dir) = results_dir_override
                && dir.is_dir()
            {
                return scan_json_directory(dir, None);
            }
            let path = results_dir_override.unwrap_or(default_file);
            read_json_file(path)
                .map(|result| vec![result])
                .or_else(|err| {
                    if path.exists() {
                        Err(err)
                    } else {
                        Ok(Vec::new())
                    }
                })
        }
        ResultsStrategy::JsonDirectory {
            dir,
            required_suffix,
        } => {
            let dir = results_dir_override.unwrap_or(dir);
            scan_json_directory(dir, required_suffix.as_deref())
        }
    }
}

fn scan_criterion_directory(dir: &Path) -> Result<Vec<BenchmarkResult>> {
    let mut results = Vec::new();

    if !dir.exists() {
        return Ok(results);
    }

    walk_criterion_directory(dir, &mut results)?;
    Ok(results)
}

/// Recursively walks a Criterion output tree collecting benchmark results.
///
/// Criterion writes benchmark_group("grp") + bench_function("b") into
/// `<criterion_dir>/grp/b/new/`, producing a two-level nesting that a
/// flat read_dir loop would miss. We treat a directory as a benchmark
/// leaf when it contains both `new/estimates.json` and `new/benchmark.json`
/// and do not descend further into it (avoiding Criterion's own `new/`,
/// `base/`, `change/`, and `report/` sub-directories).
fn walk_criterion_directory(dir: &Path, results: &mut Vec<BenchmarkResult>) -> Result<()> {
    for entry in
        std::fs::read_dir(dir).with_context(|| format!("Failed to read {}", dir.display()))?
    {
        let path = entry?.path();
        if !path.is_dir() {
            continue;
        }

        let estimates_file = path.join("new").join("estimates.json");
        let benchmark_file = path.join("new").join("benchmark.json");

        if estimates_file.exists() && benchmark_file.exists() {
            results.push(parse_criterion_benchmark(
                &path,
                &estimates_file,
                &benchmark_file,
            )?);
        } else {
            // Not a benchmark leaf — recurse to find grouped benchmarks one level deeper.
            walk_criterion_directory(&path, results)?;
        }
    }

    Ok(())
}

fn parse_criterion_benchmark(
    path: &Path,
    estimates_file: &Path,
    benchmark_file: &Path,
) -> Result<BenchmarkResult> {
    let estimates: Value = serde_json::from_str(
        &std::fs::read_to_string(estimates_file).context("Failed to read estimates.json")?,
    )
    .context("Failed to parse estimates.json")?;

    let benchmark_info: Value = serde_json::from_str(
        &std::fs::read_to_string(benchmark_file).context("Failed to read benchmark.json")?,
    )
    .context("Failed to parse benchmark.json")?;

    let full_id = match benchmark_info["full_id"].as_str() {
        Some(id) => id.to_string(),
        // Criterion's benchmark.json omits `full_id` on older versions; the
        // leaf directory name is the same identifier in that case.
        None => path
            .file_name()
            .and_then(|name| name.to_str())
            .with_context(|| format!("could not determine benchmark id for {}", path.display()))?
            .to_string(),
    };

    let sample_file = path.join("new").join("sample.json");
    let total_iterations: u64 = if sample_file.exists() {
        let sample: Value = serde_json::from_str(
            &std::fs::read_to_string(&sample_file).context("Failed to read sample.json")?,
        )
        .context("Failed to parse sample.json")?;

        sample["iters"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_f64())
                    .map(|v| v as u64)
                    .sum()
            })
            .unwrap_or(0)
    } else {
        0
    };

    let data = serde_json::json!({
        "id": full_id,
        "mean": estimates["mean"],
        "median": estimates["median"],
        "std_dev": estimates["std_dev"],
        "total_iterations": total_iterations,
    });

    Ok(BenchmarkResult {
        name: full_id,
        data,
    })
}

fn scan_json_directory(dir: &Path, required_suffix: Option<&str>) -> Result<Vec<BenchmarkResult>> {
    let mut results = Vec::new();

    if !dir.exists() {
        return Ok(results);
    }

    for entry in std::fs::read_dir(dir)
        .with_context(|| format!("Failed to read JSON results directory {}", dir.display()))?
    {
        let path = entry?.path();
        if !path.is_file() || path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if let Some(suffix) = required_suffix {
            let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !file_name.ends_with(suffix) {
                continue;
            }
        }
        results.push(read_json_file(&path)?);
    }

    Ok(results)
}

fn read_json_file(path: &Path) -> Result<BenchmarkResult> {
    let data = serde_json::from_str(
        &std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read benchmark result {}", path.display()))?,
    )
    .with_context(|| format!("Failed to parse benchmark result {}", path.display()))?;

    Ok(BenchmarkResult {
        name: path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("benchmark result")
            .to_string(),
        data,
    })
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use tempfile::TempDir;

    use super::*;

    fn write_criterion_benchmark(dir: &Path, bench_name: &str, full_id: &str) -> Result<()> {
        let new_dir = dir.join(bench_name).join("new");
        std::fs::create_dir_all(&new_dir)?;
        std::fs::write(
            new_dir.join("estimates.json"),
            r#"{"mean":{"point_estimate":1000.0,"confidence_interval":{"lower_bound":900.0,"upper_bound":1100.0}},"median":{"point_estimate":990.0,"confidence_interval":{"lower_bound":880.0,"upper_bound":1080.0}},"std_dev":{"point_estimate":50.0,"confidence_interval":{"lower_bound":40.0,"upper_bound":60.0}}}"#,
        )?;
        std::fs::write(
            new_dir.join("benchmark.json"),
            format!(
                r#"{{"full_id":"{full_id}","group_id":null,"function_id":null,"value_str":null,"throughput":[]}}"#
            ),
        )?;
        Ok(())
    }

    #[test]
    fn criterion_scan_finds_flat_benchmarks() -> Result<()> {
        let tmp = TempDir::new()?;
        let criterion_dir = tmp.path().join("target/criterion");
        write_criterion_benchmark(&criterion_dir, "my_bench", "my_bench")?;

        let results = discover_results(&ResultsStrategy::CriterionDirectory(criterion_dir), None)?;

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "my_bench");
        Ok(())
    }

    #[test]
    fn criterion_scan_finds_grouped_benchmarks() -> Result<()> {
        // Criterion writes benchmark_group("grp") + bench_function("sub") as:
        //   target/criterion/grp/sub/new/estimates.json
        // The old one-level scan missed these entirely.
        let tmp = TempDir::new()?;
        let criterion_dir = tmp.path().join("target/criterion");

        // flat benchmark at depth 1
        write_criterion_benchmark(&criterion_dir, "flat_bench", "flat_bench")?;

        // grouped benchmark at depth 2
        write_criterion_benchmark(&criterion_dir.join("grp"), "sub", "grp/sub")?;

        // decoy: a directory with no estimates.json (e.g. Criterion's report dir)
        std::fs::create_dir_all(criterion_dir.join("report"))?;

        let results = discover_results(&ResultsStrategy::CriterionDirectory(criterion_dir), None)?;

        assert_eq!(
            results.len(),
            2,
            "expected flat + grouped benchmark, got {:?}",
            results.iter().map(|r| &r.name).collect::<Vec<_>>()
        );
        let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
        assert!(names.contains(&"flat_bench"), "flat benchmark missing");
        assert!(names.contains(&"grp/sub"), "grouped benchmark missing");
        Ok(())
    }

    #[test]
    fn discovers_json_file() -> Result<()> {
        let tmp = TempDir::new()?;
        let path = tmp.path().join("jmh.json");
        std::fs::write(
            &path,
            r#"[{"benchmark":"x","primaryMetric":{"score":1.0,"scoreError":0.0,"scoreUnit":"ns/op"}}]"#,
        )?;

        let results = discover_results(&ResultsStrategy::JsonFile(path), None)?;

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "jmh.json");
        Ok(())
    }

    #[test]
    fn discovers_json_directory_with_suffix() -> Result<()> {
        let tmp = TempDir::new()?;
        std::fs::write(
            tmp.path().join("keep-report-full.json"),
            r#"{"Benchmarks":[]}"#,
        )?;
        std::fs::write(tmp.path().join("skip.json"), r#"{"Benchmarks":[]}"#)?;

        let results = discover_results(
            &ResultsStrategy::JsonDirectory {
                dir: tmp.path().to_path_buf(),
                required_suffix: Some("-report-full.json".into()),
            },
            None,
        )?;

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "keep-report-full.json");
        Ok(())
    }

    #[test]
    fn json_file_strategy_accepts_directory_override() -> Result<()> {
        let tmp = TempDir::new()?;
        std::fs::write(tmp.path().join("result.json"), r#"{"benchmarks":[]}"#)?;

        let results = discover_results(
            &ResultsStrategy::JsonFile(tmp.path().join("default.json")),
            Some(tmp.path()),
        )?;

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "result.json");
        Ok(())
    }
}
