#!/usr/bin/env bash
# Tests for action/run.sh against a fake rafn that records its calls.
# Run: bash tests/action/run_test.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
RUN="${ROOT}/action/run.sh"
WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT

# A repository to run in, so `git rev-parse HEAD` has a commit to name.
git -C "${WORK}" init -q repo
git -C "${WORK}/repo" -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m init
HEAD_SHA="$(git -C "${WORK}/repo" rev-parse HEAD)"
BASE_SHA="1111111111111111111111111111111111111111"

cat > "${WORK}/rafn" <<'FAKE'
#!/usr/bin/env bash
echo "$* | branch=${RAFN_BRANCH-<unset>} url=${RAFN_BACKEND__CLOUD__API_URL-<unset>} key=${RAFN_API_KEY-<unset>}" >> "${FAKE_LOG}"
var="FAKE_RC_${1}"
[[ "$1" == compare ]] && echo "| compare table |"
exit "${!var:-0}"
FAKE
chmod +x "${WORK}/rafn"

failures=0
pass() { echo "ok   - $1"; }
fail() { echo "FAIL - $1"; failures=$((failures + 1)); }

# Runs run.sh with a clean, push-event environment plus the given overrides.
# Sets RC, OUT and CALLS.
invoke() {
  local log="${WORK}/calls" summary="${WORK}/summary"
  : > "${log}"; : > "${summary}"
  RC=0
  OUT="$(cd "${WORK}/repo" && env -i PATH="${PATH}" HOME="${HOME}" \
    FAKE_LOG="${log}" RAFN_PATH="${WORK}/rafn" GITHUB_STEP_SUMMARY="${summary}" \
    INPUT_COMMAND=auto GITHUB_EVENT_NAME=push GITHUB_REPOSITORY=org/repo \
    GITHUB_REF_NAME=main ACTIONS_ID_TOKEN_REQUEST_URL=https://token.example \
    "$@" bash "${RUN}" run 2>&1)" || RC=$?
  CALLS="$(cat "${log}")"
  SUMMARY="$(cat "${summary}")"
}

expect_eq() { if [[ "$2" == "$3" ]]; then pass "$1"; else fail "$1"; printf '  expected: %q\n  actual:   %q\n' "$3" "$2"; fi; }
expect_has() { if [[ "$2" == *"$3"* ]]; then pass "$1"; else fail "$1"; printf '  missing %q in:\n%s\n' "$3" "$2"; fi; }

# --- version ---------------------------------------------------------------
# A fake curl that answers the releases API with v9.8.7, or fails with FAKE_CURL_FAIL.
mkdir "${WORK}/bin"
cat > "${WORK}/bin/curl" <<'FAKE'
#!/usr/bin/env bash
[[ -n "${FAKE_CURL_FAIL:-}" ]] && exit 22
printf '{\n  "url": "x",\n  "tag_name": "v9.8.7",\n  "name": "v9.8.7"\n}\n'
FAKE
chmod +x "${WORK}/bin/curl"
v() { env -i PATH="${WORK}/bin:${PATH}" INPUT_VERSION="$1" ACTION_REF="$2" bash "${RUN}" version; }
expect_eq "version: explicit input wins" "$(v 0.1.5 v0.2.0)" "0.1.5"
expect_eq "version: release tag pins the CLI" "$(v '' v0.2.0)" "0.2.0"
expect_eq "version: tag without v" "$(v '' 0.2.0)" "0.2.0"
expect_eq "version: SHA ref gets the latest release" "$(v '' 1093b0b3981c9e92e157506b97839953979c29d6)" "9.8.7"
expect_eq "version: branch ref gets the latest release" "$(v '' main)" "9.8.7"
expect_eq "version: no ref (local uses: ./) gets the latest release" "$(v '' '')" "9.8.7"
expect_eq "version: explicit latest is resolved too" "$(v latest v0.2.0)" "9.8.7"
RC=0; env -i PATH="${WORK}/bin:${PATH}" FAKE_CURL_FAIL=1 bash "${RUN}" version >/dev/null 2>&1 || RC=$?
expect_eq "version: a failed lookup fails the step" "${RC}" "1"

# --- auto: push to main ----------------------------------------------------
invoke INPUT_ARGS="--workspace --bench *"
expect_eq "push: exit 0" "${RC}" "0"
expect_eq "push: bench then push, args literal, branch from ref" "${CALLS}" \
"bench --no-fail -- --workspace --bench * | branch=main url=<unset> key=<unset>
push | branch=main url=<unset> key=<unset>"

# --- auto: same-repo pull request ------------------------------------------
invoke GITHUB_EVENT_NAME=pull_request PR_HEAD_REPO=org/repo GITHUB_HEAD_REF=feat \
  GITHUB_REF_NAME=7/merge PR_BASE_SHA="${BASE_SHA}"
expect_eq "pr: exit 0" "${RC}" "0"
expect_eq "pr: bench, push, compare HEAD with base; branch from head ref" "${CALLS}" \
"bench --no-fail -- | branch=feat url=<unset> key=<unset>
push | branch=feat url=<unset> key=<unset>
compare --base ${BASE_SHA} --head ${HEAD_SHA} --format markdown | branch=feat url=<unset> key=<unset>"
expect_has "pr: comparison goes to the job summary" "${SUMMARY}" "| compare table |"

pr_with_compare_rc() {
  invoke GITHUB_EVENT_NAME=pull_request PR_HEAD_REPO=org/repo GITHUB_HEAD_REF=feat \
    PR_BASE_SHA="${BASE_SHA}" FAKE_RC_compare="$1"
}
pr_with_compare_rc 3
expect_eq "pr: a regression does not fail the step" "${RC}" "0"
expect_has "pr: a regression warns" "${OUT}" "::warning title=rafn::Benchmarks regressed"
expect_has "pr: a regression's table goes to the summary" "${SUMMARY}" "| compare table |"

# The comment step reads the comparison from step outputs.
out_file="${WORK}/github_output"
: > "${out_file}"
invoke GITHUB_EVENT_NAME=pull_request PR_HEAD_REPO=org/repo GITHUB_HEAD_REF=feat \
  PR_BASE_SHA="${BASE_SHA}" FAKE_RC_compare=3 GITHUB_OUTPUT="${out_file}" RUNNER_TEMP="${WORK}"
expect_has "outputs: status" "$(cat "${out_file}")" "compare-status=regressed"
expect_has "outputs: head" "$(cat "${out_file}")" "compare-head=${HEAD_SHA}"
expect_has "outputs: base" "$(cat "${out_file}")" "compare-base=${BASE_SHA}"
table_file="$(sed -n 's/^compare-file=//p' "${out_file}")"
expect_has "outputs: the table is in the file" "$(cat "${table_file}")" "| compare table |"
: > "${out_file}"
invoke GITHUB_EVENT_NAME=pull_request PR_HEAD_REPO=org/repo GITHUB_HEAD_REF=feat \
  PR_BASE_SHA="${BASE_SHA}" FAKE_RC_compare=4 GITHUB_OUTPUT="${out_file}" RUNNER_TEMP="${WORK}"
expect_has "outputs: a base without results" "$(cat "${out_file}")" "compare-status=no-base"
: > "${out_file}"
invoke GITHUB_OUTPUT="${out_file}" RUNNER_TEMP="${WORK}"
expect_eq "outputs: a push records no comparison" "$(cat "${out_file}")" ""

pr_gated() {
  invoke GITHUB_EVENT_NAME=pull_request PR_HEAD_REPO=org/repo GITHUB_HEAD_REF=feat \
    PR_BASE_SHA="${BASE_SHA}" INPUT_FAIL_ON_REGRESSION=true FAKE_RC_compare="$1"
}
pr_gated 3
expect_eq "gated: a regression fails the step" "${RC}" "1"
expect_has "gated: a regression is an error" "${OUT}" "::error title=rafn::Benchmarks regressed"
expect_has "gated: the table still goes to the summary" "${SUMMARY}" "| compare table |"
pr_gated 0
expect_eq "gated: no regression passes" "${RC}" "0"
pr_gated 4
expect_eq "gated: a base without results passes" "${RC}" "0"
pr_gated 1
expect_eq "gated: a failed comparison passes" "${RC}" "0"
invoke INPUT_FAIL_ON_REGRESSION=yes
expect_eq "gated: an invalid value is a usage error" "${RC}" "2"
expect_eq "gated: an invalid value stops before benchmarking" "${CALLS}" ""

pr_with_compare_rc 4
expect_eq "pr: a base without results does not fail the step" "${RC}" "0"
expect_has "pr: a base without results is a notice" "${OUT}" "::notice title=rafn::The base ${BASE_SHA} has no pushed results"

pr_with_compare_rc 1
expect_eq "pr: a failed compare does not fail the step" "${RC}" "0"
expect_has "pr: a failed compare warns" "${OUT}" "::warning title=rafn::Comparison with the base ${BASE_SHA} failed (exit 1)"

# --- auto: fork pull request -----------------------------------------------
invoke GITHUB_EVENT_NAME=pull_request PR_HEAD_REPO=someone/fork GITHUB_HEAD_REF=feat \
  PR_BASE_SHA="${BASE_SHA}" ACTIONS_ID_TOKEN_REQUEST_URL=
expect_eq "fork: exit 0" "${RC}" "0"
expect_eq "fork: bench only" "${CALLS}" "bench --no-fail -- | branch=feat url=<unset> key=<unset>"
expect_has "fork: explains why" "${OUT}" "::notice title=rafn::Pull request from a fork"

# --- auto: no credential ---------------------------------------------------
invoke ACTIONS_ID_TOKEN_REQUEST_URL=
expect_eq "no credential: bench only" "${CALLS}" "bench --no-fail -- | branch=main url=<unset> key=<unset>"
expect_has "no credential: says which permission" "${OUT}" "id-token: write"

invoke ACTIONS_ID_TOKEN_REQUEST_URL= INPUT_API_KEY=k INPUT_API_URL=https://api.example
expect_eq "api key and url: exported, push runs" "${CALLS}" \
"bench --no-fail -- | branch=main url=https://api.example key=k
push | branch=main url=https://api.example key=k"

# --- auto: failures --------------------------------------------------------
invoke FAKE_RC_bench=3
expect_eq "broken bench: its exit code" "${RC}" "3"
expect_eq "broken bench: nothing pushed" "${CALLS}" "bench --no-fail -- | branch=main url=<unset> key=<unset>"

invoke FAKE_RC_push=4
expect_eq "push failure: fails the step" "${RC}" "4"
expect_has "push failure: says the benchmarks ran" "${OUT}" "::error title=rafn::The benchmarks ran, but their results could not be pushed"
expect_has "push failure: is in the summary" "${SUMMARY}" "results not pushed"

# --- single command (previous behaviour) -----------------------------------
invoke INPUT_COMMAND=bench INPUT_ARGS="--no-fail -- --workspace"
expect_eq "command: passes args through, no event logic" "${CALLS}" \
"bench --no-fail -- --workspace | branch=<unset> url=<unset> key=<unset>"

echo
if (( failures > 0 )); then
  echo "${failures} test(s) failed"
  exit 1
fi
echo "all tests passed"
