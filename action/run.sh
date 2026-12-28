#!/usr/bin/env bash
# Entry point of the composite action in action.yml. Everything that depends on
# GitHub Actions (the event, its payload fields, OIDC availability, the job
# summary) is decided here; the rafn CLI itself stays CI-agnostic.
#
# Usage: run.sh version | run.sh run
set -euo pipefail

# Prints the crate version to install. An explicit input wins; otherwise a
# release tag the action was referenced by (vX.Y.Z) pins the CLI to the same
# release, so a workflow pins one thing, not two. A branch or SHA ref cannot be
# mapped to a release, so it gets the newest one.
resolve_version() {
  local input="${INPUT_VERSION:-}" ref="${ACTION_REF:-}" version
  if [[ -n "${input}" ]]; then
    version="${input}"
  elif [[ "${ref}" =~ ^v?([0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?)$ ]]; then
    version="${BASH_REMATCH[1]}"
  else
    version="latest"
  fi
  if [[ "${version}" == "latest" ]]; then
    latest_release
  else
    echo "${version}"
  fi
}

# install-action takes latest from the manifest bundled in the install-action
# release action.yml pins, which knows only rafn releases made before it, so
# latest is looked up here and handed to it as an explicit version.
latest_release() {
  local tag auth=()
  [[ -n "${GH_TOKEN:-}" ]] && auth=(-H "Authorization: Bearer ${GH_TOKEN}")
  tag="$(curl -fsSL --retry 5 ${auth[@]+"${auth[@]}"} -H "Accept: application/vnd.github+json" \
    https://api.github.com/repos/voron-software/rafn/releases/latest |
    sed -n 's/^ *"tag_name": *"\([^"]*\)".*/\1/p')" || tag=""
  if [[ -z "${tag}" ]]; then
    echo "could not resolve the latest rafn release; set the action's version input" >&2
    return 1
  fi
  echo "${tag#v}"
}

split_args() {
  # Word-split without globbing, so `--bench *` reaches cargo literally.
  set -f
  # shellcheck disable=SC2206
  ARGS=(${INPUT_ARGS:-})
  set +f
}

notice() { echo "::notice title=rafn::$*"; }
warning() { echo "::warning title=rafn::$*"; }
error() { echo "::error title=rafn::$*"; }

summary() {
  if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    printf '%s\n' "$@" >> "${GITHUB_STEP_SUMMARY}"
  fi
}

# One rafn subcommand, as before the automatic mode existed.
run_command() {
  split_args
  "${RAFN_PATH}" "${INPUT_COMMAND}" "${ARGS[@]}"
}

has_credential() {
  [[ -n "${RAFN_API_KEY:-}" || -n "${ACTIONS_ID_TOKEN_REQUEST_URL:-}" ]]
}

# Bench, then push and compare where the event allows it:
#   pull_request from this repository: bench, push, compare with the base
#   pull_request from a fork:           bench only (GitHub withholds OIDC and secrets)
#   any other event (push, schedule, workflow_dispatch, ...): bench, push
run_auto() {
  split_args
  local event="${GITHUB_EVENT_NAME:-}" is_pr=false from_fork=false
  if [[ "${event}" == "pull_request" ]]; then
    is_pr=true
    [[ "${PR_HEAD_REPO:-}" != "${GITHUB_REPOSITORY:-}" ]] && from_fork=true
  fi

  # A pull request's checkout is a detached merge commit, so git has no branch
  # name to give rafn; the event has one.
  export RAFN_BRANCH="${RAFN_BRANCH:-${GITHUB_HEAD_REF:-${GITHUB_REF_NAME:-}}}"
  [[ -z "${RAFN_BRANCH}" ]] && unset RAFN_BRANCH

  # --no-fail: rafn bench's own regression check compares with the previous
  # local snapshot, which a CI runner without a snapshot cache never has; the
  # comparison that matters is compare_with_base. So a non-zero exit here is a
  # broken run, and set -e stops before anything stale could be pushed.
  "${RAFN_PATH}" bench --no-fail -- "${ARGS[@]}"

  if [[ "${from_fork}" == "true" ]]; then
    notice "Pull request from a fork: GitHub grants it no credential, so results are not pushed or compared."
    return 0
  fi
  if ! has_credential; then
    warning "No credential: grant the job 'permissions: id-token: write' (or pass api-key) to push results to Rafn."
    return 0
  fi

  local rc=0
  "${RAFN_PATH}" push || rc=$?
  if ((rc != 0)); then
    error "The benchmarks ran, but their results could not be pushed to Rafn; the job log says why. Re-run the job to try again."
    summary "### Rafn: results not pushed" "" "The benchmarks ran, but their results could not be pushed; see the job log." ""
    return "${rc}"
  fi

  if [[ "${is_pr}" == "true" ]]; then
    compare_with_base
  fi
}

# Reports, never fails the step: timing noise is not a gate. The outcome comes
# from rafn compare's exit code (0 compared, 3 regressed, 4 no results for a
# commit), not from its output.
compare_with_base() {
  local base="${PR_BASE_SHA:-}" head out rc=0
  if [[ -z "${base}" ]]; then
    warning "The pull_request event has no base SHA; skipping the comparison."
    return 0
  fi
  head="$(git rev-parse HEAD)"
  out="$("${RAFN_PATH}" compare --base "${base}" --head "${head}" --format markdown)" || rc=$?
  printf '%s\n' "${out}"
  local title="### Rafn: \`${head:0:12}\` vs base \`${base:0:12}\`"
  record_comparison "${rc}" "${head}" "${base}" "${out}"
  case "${rc}" in
    0) summary "${title}" "" "${out}" ;;
    3)
      summary "${title}" "" "${out}"
      if [[ "${INPUT_FAIL_ON_REGRESSION:-false}" == "true" ]]; then
        error "Benchmarks regressed against the base ${base}; see the job summary."
        return 1
      fi
      warning "Benchmarks regressed against the base ${base}; see the job summary."
      ;;
    4)
      notice "The base ${base} has no pushed results yet, so there is nothing to compare with."
      summary "${title}" "" "The base has no pushed results yet." ""
      ;;
    *)
      warning "Comparison with the base ${base} failed (exit ${rc})."
      summary "${title}" "" "Comparison failed (exit ${rc}); see the job log." ""
      ;;
  esac
}

# Hands the comparison to the action's comment step through step outputs: its
# status, the commits, and the Markdown table in a file, because a table can
# exceed what an output line comfortably holds.
record_comparison() {
  local rc="$1" head="$2" base="$3" out="$4" status file
  [[ -n "${GITHUB_OUTPUT:-}" ]] || return 0
  case "${rc}" in
    0) status=ok ;;
    3) status=regressed ;;
    4) status=no-base ;;
    *) status=failed ;;
  esac
  file="$(mktemp "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/rafn-compare.XXXXXX")"
  printf '%s\n' "${out}" > "${file}"
  {
    echo "compare-status=${status}"
    echo "compare-file=${file}"
    echo "compare-head=${head}"
    echo "compare-base=${base}"
  } >> "${GITHUB_OUTPUT}"
}

main() {
  case "${1:-}" in
    version) resolve_version ;;
    run)
      : "${RAFN_PATH:?}" "${INPUT_COMMAND:?}"
      # Exported only when provided: an empty value would overwrite a key or URL
      # the workflow already set at job level, and an empty key (a secret
      # withheld from a fork) must look the same as an omitted one.
      [[ -n "${INPUT_API_KEY:-}" ]] && export RAFN_API_KEY="${INPUT_API_KEY}"
      [[ -n "${INPUT_API_URL:-}" ]] && export RAFN_BACKEND__CLOUD__API_URL="${INPUT_API_URL}"
      # Checked before benchmarking, so a typo fails in seconds rather than
      # silently turning the gate off after a long run.
      case "${INPUT_FAIL_ON_REGRESSION:-false}" in
        true | false) ;;
        *)
          echo "fail-on-regression must be true or false, got '${INPUT_FAIL_ON_REGRESSION}'" >&2
          exit 2
          ;;
      esac
      if [[ "${INPUT_COMMAND}" == "auto" ]]; then
        run_auto
      else
        run_command
      fi
      ;;
    *)
      echo "usage: $0 version|run" >&2
      exit 2
      ;;
  esac
}

main "$@"
