# GitHub Actions

This repository is a composite GitHub Action that installs the `rafn` CLI and benchmarks the repository. One step and the `id-token: write` permission are enough:

```yaml
jobs:
  bench:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      id-token: write
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      # Set up the project's own toolchain and build dependencies here.
      - uses: voron-software/rafn@v0.2.0
        with:
          args: --workspace
```

## What runs

By default (`command: auto`) the action reads the workflow's event:

| Event | Steps |
| --- | --- |
| `pull_request` from this repository | `rafn bench`, `rafn push`, then `rafn compare` of the checked-out commit with the pull request's base |
| `pull_request` from a fork | `rafn bench` only, because GitHub grants fork pull requests no credential |
| Any other event, such as `push`, `schedule` or `workflow_dispatch` | `rafn bench`, `rafn push` |

- Regressions are reported, not fatal, by default: timings on shared runners are noisy. With `fail-on-regression: true` a regression fails the job, so a required check can gate merges on it.
- With `pr-comment: true` the action also keeps one comment on the pull request while it regresses (see [Inputs](#inputs)).
- With `pr-check: true` the action also reports the comparison as a check on the pull request (see [Benchmark check](#benchmark-check)).
- Otherwise the comparison never fails the step. Its Markdown table goes to the job summary; a regression adds a warning, and a base with no pushed results yet adds a notice ([exit codes](comparing-commits.md#exit-codes)).
- A push that fails, because the Rafn API is unavailable or refused it, fails the step after the benchmarks ran, and the pull request is not compared. rafn tries again for a few seconds while the API is unavailable and waits at most a minute for an answer. Re-run the job to store that commit's results.
- The branch is taken from the event (`GITHUB_HEAD_REF` or `GITHUB_REF_NAME`), because a pull request's checkout is a detached merge commit. A `RAFN_BRANCH` set by the workflow wins.
- `rafn bench` records the commit's subject line, the workflow run, and on a pull request its number, title and target branch, so the run can be found by any of them. A pull request's merge commit has no useful subject, so none is recorded for it.
- Without `id-token: write` or an `api-key`, the action benchmarks and warns instead of pushing.

To run benchmarks only on some pull requests, such as ones with a label, gate the job with `if:`; that keeps the runner from starting at all.

## Inputs

| Input | Default | Meaning |
| --- | --- | --- |
| `command` | `auto` | `auto` as described above. Any other value runs that single subcommand (`init`, `bench`, `push`, `trend`, `compare`, `bisect` or `config`) with `args`, without reading the event. |
| `args` | empty | With `auto`, arguments for the benchmark framework (what follows `--` in `rafn bench`). Otherwise, arguments for the subcommand. Split on whitespace without globbing; quotes are passed through literally. |
| `version` | the action's release | Crate version to install, such as `0.2.0`, or `latest`. When the action is referenced by a release tag (`@v0.2.0`), that release is installed; a branch or SHA reference installs the newest release. `latest` is looked up from rafn's GitHub releases when the step runs. |
| `working-directory` | the workspace root | Directory to run rafn in, such as `crates/foo` or `benchmarks/app` in a monorepo. |
| `api-url` | empty | The Rafn API URL, exported as `RAFN_BACKEND__CLOUD__API_URL` when non-empty. |
| `fail-on-regression` | `false` | Not in 0.2.0. `true` fails the job when a pull request's benchmarks regress against its base. A base without pushed results, or a comparison that could not run, never fails it. |
| `pr-comment` | `false` | Not in 0.2.0. `true` keeps one comment on a pull request from this repository: created when its benchmarks regress against the base, updated on later pushes, including to say a regression is gone. A pull request that never regresses gets no comment. Needs `permissions: pull-requests: write`; without it the action warns and carries on. |
| `pr-check` | `false` | Not in 0.2.0. `true` reports the comparison as a check of its own (see [Benchmark check](#benchmark-check)). Needs `permissions: checks: write`; without it the action warns and carries on. |
| `api-key` | empty | An API key, exported as `RAFN_API_KEY` only when non-empty. See [Authentication](authentication.md). |

The `path` output is the path of the installed `rafn` executable.

## Benchmark check

With `pr-check: true` and `permissions: checks: write`, a pull request's list of checks has a `Rafn benchmarks` line with the counts, such as `2 regressed · 18 unchanged (threshold 5.00%)`. Its details hold the comparison table. A step with a `working-directory` names it in the check, as in `Rafn benchmarks (crates/foo)`.

| Comparison | Check |
| --- | --- |
| No regressions | success |
| Regressions | neutral, or failure with `fail-on-regression: true` |
| The base has no pushed results yet, or the comparison could not run | neutral |

A neutral check does not block a merge, also when it is required. There is no check when nothing was compared: on a pull request from a fork, without a credential, or when the benchmarks or the push failed. Requiring the check would therefore block those pull requests; to gate merges, require the job with `fail-on-regression: true` instead.

GitHub decides which workflow it lists the check under when a commit has several.

## Long logs

`rafn bench` shows the benchmark's own output as it arrives. After 20 lines in a row that differ only in their numbers, as from a program that logs every request, it hides the rest and prints how many there were. Set `RUST_LOG=debug` to see them all.

## Criterion results and caches

`rafn bench` reads every result under `target/criterion`. If a cache restores the `target` directory, earlier runs' results would be read too, so cache without it (for `Swatinem/rust-cache`, `cache-targets: false`).

## Installation

The action installs rafn with the `taiki-e/install-action` action, which falls back to `cargo-binstall`.
