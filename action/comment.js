// Keeps one Rafn comment on a pull request up to date. Called from the
// action's actions/github-script step with its github client and context.
//
// A regression creates the comment, or updates it on a later push. A later
// comparison without a regression updates an existing comment so it no longer
// reports a stale regression, but never creates one: a pull request that never
// regressed gets no comment. A base without results, or a comparison that could
// not run, changes nothing.

const fs = require("fs");

const MARKER = "<!-- rafn:compare -->";
// The workflow's GITHUB_TOKEN posts as this account. Matching it as well as the
// marker keeps a person's comment that quotes an earlier report from being
// taken for the action's own.
const AUTHOR = "github-actions[bot]";

function short(sha) {
  return (sha || "").slice(0, 12);
}

function body({ status, head, base, table }) {
  const commits = `\`${short(head)}\` vs base \`${short(base)}\``;
  const heading =
    status === "regressed"
      ? `### :warning: Rafn: benchmarks regressed (${commits})`
      : `### :white_check_mark: Rafn: no benchmark regression (${commits})`;
  return [MARKER, heading, "", table.trim(), ""].join("\n");
}

async function findComment(github, owner, repo, issueNumber) {
  const comments = await github.paginate(github.rest.issues.listComments, {
    owner,
    repo,
    issue_number: issueNumber,
    per_page: 100,
  });
  return comments.find(
    (c) => c.user?.login === AUTHOR && typeof c.body === "string" && c.body.startsWith(MARKER)
  );
}

async function run({ github, context, core, env = process.env }) {
  const status = env.COMPARE_STATUS;
  const pr = context.payload.pull_request;
  if (!pr || (status !== "regressed" && status !== "ok")) {
    return "skipped";
  }
  const { owner, repo } = context.repo;
  const table = fs.readFileSync(env.COMPARE_FILE, "utf8");
  const text = body({ status, head: env.COMPARE_HEAD, base: env.COMPARE_BASE, table });
  try {
    const existing = await findComment(github, owner, repo, pr.number);
    if (existing) {
      await github.rest.issues.updateComment({ owner, repo, comment_id: existing.id, body: text });
      return "updated";
    }
    if (status === "regressed") {
      await github.rest.issues.createComment({ owner, repo, issue_number: pr.number, body: text });
      return "created";
    }
    return "skipped";
  } catch (err) {
    // A comment is a report, so failing to post one must not fail the job.
    core.warning(
      `Could not comment on the pull request (${err.status || err.message}). ` +
        "Grant the job 'permissions: pull-requests: write'."
    );
    return "failed";
  }
}

module.exports = { run, body, MARKER };
