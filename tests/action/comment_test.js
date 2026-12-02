// Tests for action/comment.js against a fake GitHub client.
// Run: node tests/action/comment_test.js
const assert = require("assert");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { run, MARKER } = require("../../action/comment.js");

const table = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "rafn-")), "table.md");
fs.writeFileSync(table, "| bench | change |\n| --- | --- |\n| parse | +42% |\n");

function fakeGithub(comments = [], { fail } = {}) {
  const calls = [];
  const guard = () => {
    if (fail) throw Object.assign(new Error("forbidden"), { status: 403 });
  };
  const rest = {
    issues: {
      listComments: "listComments",
      createComment: async (args) => { guard(); calls.push(["create", args]); },
      updateComment: async (args) => { guard(); calls.push(["update", args]); },
    },
  };
  return {
    calls,
    rest,
    paginate: async () => { guard(); return comments; },
  };
}

const context = { repo: { owner: "org", repo: "repo" }, payload: { pull_request: { number: 7 } } };
const warnings = [];
const core = { warning: (m) => warnings.push(m) };
const env = (status) => ({
  COMPARE_STATUS: status,
  COMPARE_FILE: table,
  COMPARE_HEAD: "a".repeat(40),
  COMPARE_BASE: "b".repeat(40),
});

let failures = 0;
async function test(name, fn) {
  try { await fn(); console.log(`ok   - ${name}`); } catch (e) { failures++; console.log(`FAIL - ${name}\n  ${e.message}`); }
}

(async () => {
  await test("regression without a comment creates one", async () => {
    const gh = fakeGithub();
    assert.strictEqual(await run({ github: gh, context, core, env: env("regressed") }), "created");
    const [[kind, args]] = gh.calls;
    assert.strictEqual(kind, "create");
    assert.strictEqual(args.issue_number, 7);
    assert.ok(args.body.startsWith(MARKER));
    assert.ok(args.body.includes("benchmarks regressed"));
    assert.ok(args.body.includes("`aaaaaaaaaaaa` vs base `bbbbbbbbbbbb`"));
    assert.ok(args.body.includes("| parse | +42% |"));
  });

  await test("regression with a comment updates it", async () => {
    const gh = fakeGithub([{ id: 1, body: "unrelated", user: { login: "github-actions[bot]" } }, { id: 2, body: `${MARKER}\nold`, user: { login: "github-actions[bot]" } }]);
    assert.strictEqual(await run({ github: gh, context, core, env: env("regressed") }), "updated");
    assert.deepStrictEqual(gh.calls.map(([k, a]) => [k, a.comment_id]), [["update", 2]]);
  });

  await test("a person's comment with the marker is not taken for the report", async () => {
    const gh = fakeGithub([{ id: 3, body: `${MARKER}\nquoted`, user: { login: "someone" } }]);
    assert.strictEqual(await run({ github: gh, context, core, env: env("regressed") }), "created");
    assert.strictEqual(gh.calls[0][0], "create");
  });

  await test("no regression updates an existing comment", async () => {
    const gh = fakeGithub([{ id: 2, body: `${MARKER}\nold`, user: { login: "github-actions[bot]" } }]);
    assert.strictEqual(await run({ github: gh, context, core, env: env("ok") }), "updated");
    assert.ok(gh.calls[0][1].body.includes("no benchmark regression"));
  });

  await test("no regression without a comment posts nothing", async () => {
    const gh = fakeGithub();
    assert.strictEqual(await run({ github: gh, context, core, env: env("ok") }), "skipped");
    assert.deepStrictEqual(gh.calls, []);
  });

  for (const status of ["no-base", "failed", ""]) {
    await test(`status '${status}' changes nothing`, async () => {
      const gh = fakeGithub([{ id: 2, body: `${MARKER}\nold`, user: { login: "github-actions[bot]" } }]);
      assert.strictEqual(await run({ github: gh, context, core, env: env(status) }), "skipped");
      assert.deepStrictEqual(gh.calls, []);
    });
  }

  await test("not a pull request changes nothing", async () => {
    const gh = fakeGithub();
    const push = { repo: context.repo, payload: {} };
    assert.strictEqual(await run({ github: gh, context: push, core, env: env("regressed") }), "skipped");
  });

  await test("a forbidden API call warns and does not throw", async () => {
    warnings.length = 0;
    const gh = fakeGithub([], { fail: true });
    assert.strictEqual(await run({ github: gh, context, core, env: env("regressed") }), "failed");
    assert.ok(warnings[0].includes("pull-requests: write"));
  });

  if (failures) { console.log(`\n${failures} test(s) failed`); process.exit(1); }
  console.log("\nall tests passed");
})();
