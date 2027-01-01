// Reports a pull request's benchmark comparison as a check run on its head
// commit, so the result is one line in the pull request's list of checks and
// the table is a click away. Called from the action's actions/github-script
// step with its github client and context.
//
// Unlike the comment, every outcome is reported: a check that is missing when
// there is nothing to compare with would look like one that never ran, and
// would hold a merge forever if a ruleset required it.

const fs = require("fs");

// GitHub refuses a longer summary. It counts UTF-8 bytes, and the verdicts hold
// emoji.
const MAX_SUMMARY_BYTES = 65535;

function short(sha) {
  return (sha || "").slice(0, 12);
}

// Two steps in a monorepo benchmark different directories on the same commit;
// under one name, the later check would replace the earlier.
function checkName(workingDirectory) {
  return workingDirectory ? `Rafn benchmarks (${workingDirectory})` : "Rafn benchmarks";
}

// A regression is neutral unless the workflow asked for a gate, because
// timings on shared runners are noisy. Neutral satisfies a required check.
function outcome(status, table, gated) {
  // rafn compare's Markdown starts with its counts, such as
  // "**2 regressed** · 18 unchanged (threshold 5.00%)"; a title is plain text.
  const counts = table.trim().split("\n")[0].replaceAll("**", "");
  switch (status) {
    case "ok":
      return { conclusion: "success", title: counts || "No regressions" };
    case "regressed":
      return { conclusion: gated ? "failure" : "neutral", title: counts || "Benchmarks regressed" };
    case "no-base":
      return { conclusion: "neutral", title: "The base has no results to compare with yet" };
    default:
      return { conclusion: "neutral", title: "The comparison could not run" };
  }
}

function summary({ status, head, base, table, runUrl }) {
  const heading = `\`${short(head)}\` vs base \`${short(base)}\` ([workflow run](${runUrl}))`;
  const compared = status === "ok" || status === "regressed";
  const text = compared ? `${heading}\n\n${table.trim()}\n` : `${heading}\n`;
  const bytes = Buffer.from(text);
  if (bytes.length <= MAX_SUMMARY_BYTES) {
    return text;
  }
  // Cut between lines, so the last table row shown is a whole one.
  const note = "\n\nThe table is cut here; the job summary of the workflow run has all of it.\n";
  const kept = bytes.subarray(0, MAX_SUMMARY_BYTES - Buffer.byteLength(note));
  return kept.subarray(0, kept.lastIndexOf("\n")).toString() + note;
}

async function run({ github, context, core, env = process.env }) {
  const status = env.COMPARE_STATUS;
  const pr = context.payload.pull_request;
  if (!pr || !status) {
    return "skipped";
  }
  const { owner, repo } = context.repo;
  const table = fs.readFileSync(env.COMPARE_FILE, "utf8");
  const { conclusion, title } = outcome(status, table, env.FAIL_ON_REGRESSION === "true");
  const runUrl = `${context.serverUrl}/${owner}/${repo}/actions/runs/${context.runId}`;
  try {
    await github.rest.checks.create({
      owner,
      repo,
      name: checkName(env.WORKING_DIRECTORY),
      // Not COMPARE_HEAD: that can be the pull request's merge commit, whose
      // checks the pull request does not show.
      head_sha: pr.head.sha,
      status: "completed",
      conclusion,
      output: {
        title,
        summary: summary({ status, head: env.COMPARE_HEAD, base: env.COMPARE_BASE, table, runUrl }),
      },
    });
    return conclusion;
  } catch (err) {
    // A check is a report, so failing to post one must not fail the job.
    core.warning(
      `Could not create the benchmark check (${err.status || err.message}). ` +
        "Grant the job 'permissions: checks: write'."
    );
    return "failed";
  }
}

module.exports = { run, MAX_SUMMARY_BYTES };
