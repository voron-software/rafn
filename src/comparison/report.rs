//! How a [`Report`] is shown: a terminal table and Markdown.

use colored::Colorize;
use tabled::{Table, Tabled};

use super::{Outcome, Report, SeriesKey, Summary, Verdict, is_duration_unit, to_nanoseconds};

pub fn format_duration(ns: &f64) -> String {
    let v = *ns;
    if v.abs() < 1_000.0 {
        format!("{v:.3} ns")
    } else if v.abs() < 1_000_000.0 {
        format!("{:.3} µs", v / 1_000.0)
    } else if v.abs() < 1_000_000_000.0 {
        format!("{:.3} ms", v / 1_000_000.0)
    } else {
        format!("{:.3} s", v / 1_000_000_000.0)
    }
}

pub fn format_diff(ns: &f64) -> String {
    let v = *ns;
    let sign = if v > 0.0 { "+" } else { "" };
    if v.abs() < 1_000.0 {
        format!("{sign}{v:.3} ns")
    } else if v.abs() < 1_000_000.0 {
        format!("{sign}{:.3} µs", v / 1_000.0)
    } else if v.abs() < 1_000_000_000.0 {
        format!("{sign}{:.3} ms", v / 1_000_000.0)
    } else {
        format!("{sign}{:.3} s", v / 1_000_000_000.0)
    }
}

/// Colors by `verdict`, not by `pct`'s raw sign: for a higher-is-better unit
/// (`count_per_second`, `bits_per_second`, `ratio`) a regression is a
/// negative percentage, and coloring by sign alone would show it green next
/// to a red `Regressed` verdict (review finding on VRN-43).
pub fn format_percent(pct: &f64, verdict: Verdict) -> String {
    let s = if *pct > 0.0 {
        format!("+{pct:.1}%")
    } else {
        format!("{pct:.1}%")
    };
    match verdict {
        Verdict::Regressed => s.red().to_string(),
        Verdict::Improved => s.green().to_string(),
        Verdict::Unchanged => s,
    }
}

pub(crate) fn format_value(value: f64, unit: &str) -> String {
    if is_duration_unit(unit) {
        // `Added`/`Removed` pass the series' own stored unit (e.g. "seconds"),
        // not the "nanoseconds" `compare_pair` normalizes `Compared` rows to
        // - so unlike those, `value` here is not already in nanoseconds and
        // must go through `to_nanoseconds` first (review finding on VRN-43).
        format_duration(&to_nanoseconds(value, unit))
    } else {
        format!("{value:.3} {unit}")
    }
}

fn format_value_diff(value: f64, unit: &str) -> String {
    if is_duration_unit(unit) {
        format_diff(&value)
    } else {
        let sign = if value > 0.0 { "+" } else { "" };
        format!("{sign}{value:.3} {unit}")
    }
}

pub(super) fn format_change_pct(pct: Option<f64>, verdict: Verdict) -> String {
    match pct {
        Some(pct) => format_percent(&pct, verdict),
        None => "unbounded".to_string(),
    }
}

fn format_verdict(verdict: Verdict) -> String {
    match verdict {
        Verdict::Regressed => "✗ regressed".red().to_string(),
        Verdict::Improved => "✓ improved".green().to_string(),
        Verdict::Unchanged => "unchanged".to_string(),
    }
}

/// Includes `metric_name`, not just `benchmark_name`: series identity
/// ([`identity`]) is keyed on both, so two metrics of the same benchmark
/// (e.g. wall time and CPU time, common in remote `CompareCommits`
/// responses) are different series and must render as different rows
/// (review finding on VRN-43).
pub(crate) fn display_name(key: &SeriesKey) -> String {
    let name = format!("{} ({})", key.benchmark_name, key.metric_name);
    if key.parameters_json.is_empty() || key.parameters_json == "{}" {
        name
    } else {
        format!("{name} {}", key.parameters_json)
    }
}

#[derive(Debug, Clone, Tabled)]
struct ComparedRow {
    #[tabled(rename = "Benchmark")]
    benchmark: String,
    #[tabled(rename = "Base")]
    base: String,
    #[tabled(rename = "Head")]
    head: String,
    #[tabled(rename = "Diff")]
    diff: String,
    #[tabled(rename = "Change %")]
    change_pct: String,
    #[tabled(rename = "Verdict")]
    verdict: String,
}

/// The headline counts on one line. Zero counts are left out, so the ones that
/// matter stand out; without regressions the line says so in words.
fn summary_line(summary: &Summary, markdown: bool) -> String {
    let headline = match summary.regressed {
        0 => "No regressions".to_string(),
        n if markdown => format!("**{n} regressed**"),
        n => format!("{n} regressed"),
    };
    let counts = [
        (summary.improved, "improved"),
        (summary.unchanged, "unchanged"),
        (summary.added, "added"),
        (summary.removed, "removed"),
        (summary.unassessable, "unassessable"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, label)| format!("{count} {label}"));

    let parts: Vec<String> = std::iter::once(headline).chain(counts).collect();
    let separator = if markdown { " · " } else { ", " };
    format!(
        "{} (threshold {:.2}%)",
        parts.join(separator),
        summary.threshold_pct
    )
}

/// Print a comparison report to stdout: a table of directly-compared series,
/// a line per added/removed/incomparable/invalid series, and a summary line.
// stdout is this CLI's output contract, not debug noise — users pipe/read it
// directly, unlike `tracing`'s log lines.
#[allow(clippy::print_stdout)]
pub fn print_report(report: &Report) {
    let compared_rows: Vec<ComparedRow> = report
        .comparisons
        .iter()
        .filter_map(|comparison| match &comparison.outcome {
            Outcome::Compared {
                unit,
                base_mean,
                head_mean,
                diff,
                diff_pct,
                verdict,
            } => Some(ComparedRow {
                benchmark: display_name(&comparison.key),
                base: format_value(*base_mean, unit),
                head: format_value(*head_mean, unit),
                diff: format_value_diff(*diff, unit),
                change_pct: format_change_pct(*diff_pct, *verdict),
                verdict: format_verdict(*verdict),
            }),
            _ => None,
        })
        .collect();

    if !compared_rows.is_empty() {
        println!("{}", Table::new(&compared_rows));
        println!();
    }

    for comparison in &report.comparisons {
        let name = display_name(&comparison.key);
        match &comparison.outcome {
            Outcome::Added { unit, head_mean } => {
                println!("+ {name} added: {}", format_value(*head_mean, unit));
            }
            Outcome::Removed { unit, base_mean } => {
                println!("- {name} removed: {}", format_value(*base_mean, unit));
            }
            Outcome::Incomparable {
                base_unit,
                head_unit,
            } => {
                println!("? {name} incomparable: {base_unit} vs {head_unit}");
            }
            Outcome::Invalid { reason } => {
                println!("! {name} invalid: {reason}");
            }
            Outcome::Compared { .. } => {}
        }
    }

    println!();
    println!("{}", summary_line(&report.summary, false));
}

/// Render a comparison report as GitHub-flavored Markdown, for a CI job
/// summary or a pull request comment: the same rows and summary as
/// [`print_report`], without terminal colors.
pub fn render_markdown(report: &Report) -> String {
    use std::fmt::Write as _;

    // A `|` inside a cell would end it; parameters_json can hold one.
    fn cell(s: &str) -> String {
        s.replace('|', "\\|")
    }

    let mut out = String::new();
    let _ = writeln!(out, "{}\n", summary_line(&report.summary, true));

    let mut table = String::new();
    let mut others = String::new();
    for comparison in &report.comparisons {
        let name = cell(&display_name(&comparison.key));
        match &comparison.outcome {
            Outcome::Compared {
                unit,
                base_mean,
                head_mean,
                diff,
                diff_pct,
                verdict,
            } => {
                let change = match diff_pct {
                    Some(pct) if *pct > 0.0 => format!("+{pct:.1}%"),
                    Some(pct) => format!("{pct:.1}%"),
                    None => "unbounded".to_string(),
                };
                let verdict = match verdict {
                    Verdict::Regressed => "❌ regressed",
                    Verdict::Improved => "✅ improved",
                    Verdict::Unchanged => "unchanged",
                };
                let _ = writeln!(
                    table,
                    "| {name} | {} | {} | {} | {change} | {verdict} |",
                    format_value(*base_mean, unit),
                    format_value(*head_mean, unit),
                    format_value_diff(*diff, unit),
                );
            }
            Outcome::Added { unit, head_mean } => {
                let _ = writeln!(
                    others,
                    "- `+` {name} added: {}",
                    format_value(*head_mean, unit)
                );
            }
            Outcome::Removed { unit, base_mean } => {
                let _ = writeln!(
                    others,
                    "- `-` {name} removed: {}",
                    format_value(*base_mean, unit)
                );
            }
            Outcome::Incomparable {
                base_unit,
                head_unit,
            } => {
                let _ = writeln!(
                    others,
                    "- `?` {name} incomparable: {base_unit} vs {head_unit}"
                );
            }
            Outcome::Invalid { reason } => {
                let _ = writeln!(others, "- `!` {name} invalid: {}", cell(reason));
            }
        }
    }

    if !table.is_empty() {
        out.push_str("| Benchmark | Base | Head | Diff | Change | Verdict |\n");
        out.push_str("| --- | ---: | ---: | ---: | ---: | --- |\n");
        out.push_str(&table);
        out.push('\n');
    }
    out.push_str(&others);
    out
}

#[cfg(test)]
mod tests {
    use colored::Colorize;

    use super::*;

    #[test]
    fn strip_ansi_removes_color_codes() {
        assert_eq!(strip_ansi("\x1b[31m-20.0%\x1b[0m"), "-20.0%");
    }

    #[test]
    fn non_duration_diff_keeps_its_unit_and_sign() {
        assert_eq!(format_value_diff(2.0, "bytes"), "+2.000 bytes");
        assert_eq!(format_value_diff(-2.0, "bytes"), "-2.000 bytes");
        assert_eq!(format_change_pct(None, Verdict::Regressed), "unbounded");
    }

    fn strip_ansi(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                for c in chars.by_ref() {
                    if c == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn format_duration_selects_ns_below_1000() {
        assert_eq!(format_duration(&0.0), "0.000 ns");
        assert_eq!(format_duration(&999.9), "999.900 ns");
    }

    #[test]
    fn format_duration_selects_us_below_1_000_000() {
        assert_eq!(format_duration(&1_000.0), "1.000 µs");
        assert_eq!(format_duration(&2_338.271), "2.338 µs");
    }

    #[test]
    fn format_duration_selects_ms_below_1_000_000_000() {
        assert_eq!(format_duration(&1_000_000.0), "1.000 ms");
        assert_eq!(format_duration(&17_356_000.0), "17.356 ms");
    }

    #[test]
    fn format_duration_selects_s_above_1_000_000_000() {
        assert_eq!(format_duration(&1_000_000_000.0), "1.000 s");
        assert_eq!(format_duration(&2_500_000_000.0), "2.500 s");
    }

    #[test]
    fn format_diff_prefixes_positive_with_plus() {
        assert_eq!(format_diff(&17.720), "+17.720 ns");
        assert_eq!(format_diff(&1_500_000.0), "+1.500 ms");
        assert_eq!(format_diff(&2_500_000_000.0), "+2.500 s");
    }

    #[test]
    fn format_diff_no_plus_for_negative_or_zero() {
        assert_eq!(format_diff(&-1_149.582), "-1.150 µs");
        assert_eq!(format_diff(&0.0), "0.000 ns");
        assert_eq!(format_diff(&-2_500_000_000.0), "-2.500 s");
    }

    #[test]
    fn format_percent_regressed_is_red_with_plus_for_positive_pct() {
        assert_eq!(
            strip_ansi(&format_percent(&10.0, Verdict::Regressed)),
            "+10.0%"
        );
    }

    #[test]
    fn format_percent_improved_is_green_without_plus_for_negative_pct() {
        assert_eq!(
            strip_ansi(&format_percent(&-7.5, Verdict::Improved)),
            "-7.5%"
        );
    }

    #[test]
    fn format_percent_unchanged_is_plain() {
        let out = format_percent(&0.0, Verdict::Unchanged);
        assert_eq!(out, "0.0%");
        assert!(
            !out.contains("\x1b["),
            "an unchanged verdict should have no ANSI codes"
        );
    }

    #[test]
    fn format_percent_colors_by_verdict_not_by_raw_sign() {
        // Forced on: `colored` no-ops in this (non-tty) test environment by
        // default, which would make every branch below produce identical
        // plain text and defeat the assertions regardless of which is
        // correct. No other test in this crate touches `colored::control`,
        // so this doesn't race.
        colored::control::set_override(true);

        // Same magnitude and sign, opposite verdicts - e.g. a throughput
        // regression (higher-is-better, so a drop is a negative diff_pct)
        // versus a duration improvement (lower-is-better, so a drop is also
        // a negative diff_pct but a good thing). Coloring by sign alone
        // would render both identically green (review finding on VRN-43).
        let regressed = format_percent(&-20.0, Verdict::Regressed);
        let improved = format_percent(&-20.0, Verdict::Improved);
        assert_eq!(regressed, "-20.0%".red().to_string());
        assert_eq!(improved, "-20.0%".green().to_string());
        assert_ne!(regressed, improved);

        colored::control::unset_override();
    }

    fn summary(regressed: u32, improved: u32, unassessable: u32) -> Summary {
        Summary {
            regressed,
            improved,
            unchanged: 0,
            added: 0,
            removed: 0,
            unassessable,
            threshold_pct: 5.0,
            has_regressions: regressed > 0,
        }
    }

    #[test]
    fn summary_line_leaves_out_zero_counts() {
        let only_regressed = summary(5, 0, 0);
        assert_eq!(
            summary_line(&only_regressed, true),
            "**5 regressed** (threshold 5.00%)"
        );
        assert_eq!(
            summary_line(&only_regressed, false),
            "5 regressed (threshold 5.00%)"
        );
        assert_eq!(
            summary_line(&summary(1, 2, 3), true),
            "**1 regressed** · 2 improved · 3 unassessable (threshold 5.00%)"
        );
    }

    #[test]
    fn summary_line_without_regressions_says_so() {
        assert_eq!(
            summary_line(&summary(0, 2, 0), false),
            "No regressions, 2 improved (threshold 5.00%)"
        );
        assert_eq!(
            summary_line(&summary(0, 0, 0), true),
            "No regressions (threshold 5.00%)"
        );
    }
}
