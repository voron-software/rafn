// Tests for action/check.js against a fake GitHub client.
// Run: node tests/action/check_test.js
const assert = require("assert");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { run, MAX_SUMMARY_BYTES } = require("../../action/check.js");

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "rafn-"));
const HEADER = "| Benchmark | Change |\n| --- | --- |\n";

function env(status, table = "", extra = {}) {
  const file = path.join(dir, "table.md");
  fs.writeFileSync(file, table);
  return {
    COMPARE_STATUS: status,
    COMPARE_FILE: file,
    COMPARE_HEAD: "a".repeat(40),
    COMPARE_BASE: "b".repeat(40),
    ...extra,
  };
}

const context = {
  repo: { owner: "org", repo: "repo" },
  serverUrl: "https://github.example",
  runId: 42,
  payload: { pull_request: { number: 7, head: { sha: "c".repeat(40) } } },
};
const warnings = [];
const core = { warning: (m) => warnings.push(m) };

// Runs the script and returns its result with the check it created, if any.
async function check(environment, { ctx = context, fail } = {}) {
  let created;
  const create = async (args) => {
    if (fail) throw Object.assign(new Error("forbidden"), { status: 403 });
    created = args;
  };
  const result = await run({ github: { rest: { checks: { create } } }, context: ctx, core, env: environment });
  return { result, created };
}

let failures = 0;
async function test(name, fn) {
  try { await fn(); console.log(`ok   - ${name}`); } catch (e) { failures++; console.log(`FAIL - ${name}\n  ${e.message}`); }
}

const regressed = `**2 regressed** · 18 unchanged (threshold 5.00%)\n\n${HEADER}| parse | +42% |\n`;

(async () => {
  await test("no regression succeeds, with the counts as its title", async () => {
    const { created } = await check(env("ok", `No regressions · 20 unchanged (threshold 5.00%)\n\n${HEADER}`));
    assert.strictEqual(created.conclusion, "success");
    assert.strictEqual(created.status, "completed");
    assert.strictEqual(created.name, "Rafn benchmarks");
    assert.strictEqual(created.output.title, "No regressions · 20 unchanged (threshold 5.00%)");
  });

  await test("a regression is neutral, with the table in the summary", async () => {
    const { created } = await check(env("regressed", regressed));
    assert.strictEqual(created.conclusion, "neutral");
    assert.strictEqual(created.output.title, "2 regressed · 18 unchanged (threshold 5.00%)");
    assert.ok(created.output.summary.includes("| parse | +42% |"));
    assert.ok(created.output.summary.includes("`aaaaaaaaaaaa` vs base `bbbbbbbbbbbb`"));
    assert.ok(created.output.summary.includes("https://github.example/org/repo/actions/runs/42"));
  });

  await test("a regression fails the check with fail-on-regression", async () => {
    const { created } = await check(env("regressed", regressed, { FAIL_ON_REGRESSION: "true" }));
    assert.strictEqual(created.conclusion, "failure");
  });

  await test("the check is on the pull request's head, not the compared merge commit", async () => {
    const { created } = await check(env("ok", "No regressions"));
    assert.strictEqual(created.head_sha, "c".repeat(40));
  });

  for (const status of ["no-base", "failed"]) {
    await test(`status '${status}' is neutral even with fail-on-regression`, async () => {
      const { created } = await check(env(status, "\n", { FAIL_ON_REGRESSION: "true" }));
      assert.strictEqual(created.conclusion, "neutral");
      assert.ok(created.output.title);
      assert.ok(created.output.summary);
    });
  }

  await test("a working directory gets a check of its own", async () => {
    const { created } = await check(env("ok", "No regressions", { WORKING_DIRECTORY: "crates/foo" }));
    assert.strictEqual(created.name, "Rafn benchmarks (crates/foo)");
  });

  await test("a table over GitHub's limit is cut after a whole row", async () => {
    const row = "| some/bench | +9.0% | ❌ regressed |\n";
    const { created } = await check(env("ok", `No regressions\n\n${HEADER}${row.repeat(3000)}`));
    const { summary } = created.output;
    const bytes = Buffer.byteLength(summary);
    assert.ok(bytes <= MAX_SUMMARY_BYTES, `${bytes} bytes`);
    assert.ok(summary.includes(`${row}\nThe table is cut here`));
  });

  await test("not a pull request creates no check", async () => {
    const ctx = { ...context, payload: {} };
    assert.deepStrictEqual(await check(env("ok", "No regressions"), { ctx }), { result: "skipped", created: undefined });
  });

  await test("a forbidden API call warns and does not throw", async () => {
    warnings.length = 0;
    const { result } = await check(env("ok", "No regressions"), { fail: true });
    assert.strictEqual(result, "failed");
    assert.ok(warnings[0].includes("checks: write"));
  });

  if (failures) { console.log(`\n${failures} test(s) failed`); process.exit(1); }
  console.log("\nall tests passed");
})();
