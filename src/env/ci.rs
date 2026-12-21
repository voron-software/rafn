//! What the CI run around `rafn bench` tells about the benchmarked change.
//!
//! On GitHub Actions the runner sets `GITHUB_*` variables and writes the
//! triggering event to `GITHUB_EVENT_PATH`. A pull request event carries the
//! pull request's number, title and target branch, which the service stores
//! with the run so people can find it by pull request. Other CI providers
//! report nothing yet.

use std::path::Path;

use serde_json::Value;

use crate::proto::pb::{BenchmarkSet, CiInformation};

/// Fill each set's commit subject (from git) and CI information (from the
/// environment). Fields that cannot be determined stay unset.
pub fn annotate(benchmark_sets: &mut [BenchmarkSet], commit_subject: Option<String>) {
    let ci = github_actions(
        |name| std::env::var(name).ok(),
        |path| std::fs::read_to_string(path).ok(),
    );
    for set in benchmark_sets {
        if let Some(source) = set.source.as_mut() {
            source.commit_message.clone_from(&commit_subject);
        }
        set.ci.clone_from(&ci);
    }
}

/// CI information for a GitHub Actions job, or `None` outside one.
/// `env` reads an environment variable and `read` a file's contents.
fn github_actions(
    env: impl Fn(&str) -> Option<String>,
    read: impl Fn(&Path) -> Option<String>,
) -> Option<CiInformation> {
    if env("GITHUB_ACTIONS").as_deref() != Some("true") {
        return None;
    }
    let non_empty = |name: &str| env(name).filter(|v| !v.is_empty());
    let build_id = non_empty("GITHUB_RUN_ID");
    let run_url = match (
        non_empty("GITHUB_SERVER_URL"),
        non_empty("GITHUB_REPOSITORY"),
        &build_id,
    ) {
        (Some(server), Some(repository), Some(run)) => {
            Some(format!("{server}/{repository}/actions/runs/{run}"))
        }
        _ => None,
    };
    let pull_request = non_empty("GITHUB_EVENT_PATH")
        .and_then(|path| read(Path::new(&path)))
        .and_then(|event| serde_json::from_str::<Value>(&event).ok())
        .and_then(|mut event| event.get_mut("pull_request").map(Value::take))
        .filter(Value::is_object);
    let pr_field = |pointer: &str| {
        pull_request
            .as_ref()
            .and_then(|pr| pr.pointer(pointer))
            .and_then(|v| match v {
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
    };
    Some(CiInformation {
        provider: "github_actions".to_string(),
        job_id: non_empty("GITHUB_JOB"),
        pull_request_id: pr_field("/number"),
        target_branch: pr_field("/base/ref"),
        build_id,
        run_url,
        pull_request_title: pr_field("/title"),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use anyhow::Context as _;

    use super::*;

    fn ci_for(vars: &[(&str, &str)], event: Option<&str>) -> Option<CiInformation> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        github_actions(
            |name| vars.get(name).cloned(),
            |path| (path == Path::new("/event.json")).then(|| event.map(str::to_string))?,
        )
    }

    const ACTIONS: [(&str, &str); 6] = [
        ("GITHUB_ACTIONS", "true"),
        ("GITHUB_JOB", "bench"),
        ("GITHUB_RUN_ID", "42"),
        ("GITHUB_SERVER_URL", "https://github.com"),
        ("GITHUB_REPOSITORY", "owner/repo"),
        ("GITHUB_EVENT_PATH", "/event.json"),
    ];

    #[test]
    fn annotate_sets_the_commit_subject_on_every_set() {
        let mut sets = vec![
            BenchmarkSet {
                source: Some(Default::default()),
                ..Default::default()
            };
            2
        ];
        annotate(&mut sets, Some("Faster parser".to_string()));
        for set in &sets {
            let message = set
                .source
                .as_ref()
                .and_then(|s| s.commit_message.as_deref());
            assert_eq!(message, Some("Faster parser"));
        }
    }

    #[test]
    fn nothing_outside_github_actions() {
        assert_eq!(ci_for(&[], None), None);
        assert_eq!(ci_for(&[("GITHUB_ACTIONS", "false")], None), None);
    }

    #[test]
    fn pull_request_event_gives_number_title_and_target_branch() {
        let event = r#"{"pull_request": {"number": 228, "title": "Scale decision",
            "base": {"ref": "main"}}}"#;
        let ci = ci_for(&ACTIONS, Some(event));
        assert_eq!(
            ci,
            Some(CiInformation {
                provider: "github_actions".to_string(),
                job_id: Some("bench".to_string()),
                pull_request_id: Some("228".to_string()),
                target_branch: Some("main".to_string()),
                build_id: Some("42".to_string()),
                run_url: Some("https://github.com/owner/repo/actions/runs/42".to_string()),
                pull_request_title: Some("Scale decision".to_string()),
            })
        );
    }

    #[test]
    fn push_event_or_unreadable_event_has_no_pull_request() -> anyhow::Result<()> {
        for event in [
            Some(r#"{"ref": "refs/heads/main"}"#),
            Some("not json"),
            None,
        ] {
            let ci = ci_for(&ACTIONS, event).context("in GitHub Actions")?;
            assert_eq!(ci.pull_request_id, None, "{event:?}");
            assert_eq!(ci.pull_request_title, None, "{event:?}");
            assert_eq!(ci.build_id.as_deref(), Some("42"));
        }
        Ok(())
    }
}
