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
  local input="${INPUT_VERSION:-}" ref="${ACTION_REF:-}"
  if [[ -n "${input}" ]]; then
    echo "${input}"
  elif [[ "${ref}" =~ ^v?([0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?)$ ]]; then
    echo "${BASH_REMATCH[1]}"
  else
    echo "latest"
  fi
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

  local bench_flags=()
  [[ "${INPUT_FAIL_ON_REGRESSION:-false}" == "true" ]] || bench_flags+=(--no-fail)

  local bench_rc=0
  "${RAFN_PATH}" bench "${bench_flags[@]}" -- "${ARGS[@]}" || bench_rc=$?
  # With --no-fail a non-zero exit is a broken benchmark, not a regression:
  # there is nothing worth pushing.
  if (( bench_rc != 0 )) && [[ "${INPUT_FAIL_ON_REGRESSION:-false}" != "true" ]]; then
    return "${bench_rc}"
  fi

  if [[ "${from_fork}" == "true" ]]; then
    notice "Pull request from a fork: GitHub grants it no credential, so results are not pushed or compared."
    return "${bench_rc}"
  fi
  if ! has_credential; then
    warning "No credential: grant the job 'permissions: id-token: write' (or pass api-key) to push results to Rafn."
    return "${bench_rc}"
  fi

  "${RAFN_PATH}" push

  if [[ "${is_pr}" == "true" ]]; then
    compare_with_base
  fi
  return "${bench_rc}"
}

# Reports, never fails the step: the base may simply have no results yet (main
# has not been benchmarked since it was added), and timing noise is not a gate.
compare_with_base() {
  local base="${PR_BASE_SHA:-}" head out rc=0
  if [[ -z "${base}" ]]; then
    warning "The pull_request event has no base SHA; skipping the comparison."
    return 0
  fi
  head="$(git rev-parse HEAD)"
  out="$("${RAFN_PATH}" compare --base "${base}" --head "${head}" 2>&1)" || rc=$?
  printf '%s\n' "${out}"
  if (( rc != 0 )); then
    warning "Comparison with the base ${base} failed (exit ${rc}); it may have no pushed results yet."
    summary "### Rafn" "" "Comparison with base \`${base}\` failed; it may have no pushed results yet." ""
    return 0
  fi
  summary "### Rafn: \`${head:0:12}\` vs base \`${base:0:12}\`" "" '```' "${out}" '```' ""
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
