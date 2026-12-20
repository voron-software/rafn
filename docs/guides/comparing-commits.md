# Comparing commits

`rafn compare` compares the benchmark results of two commits, from the local snapshots or the rafn cloud service depending on the [backend](local-and-cloud.md#backend):

```sh
rafn compare --base main --head HEAD
```

- `--base` and `--head` take any commit-ish; rafn resolves it to the full SHA.
- `--threshold` sets the regression threshold percentage, overriding `[bench] threshold` in `rafn.toml`.
- `--no-fail` reports regressions without exiting with code `3`.
- `--format` is `table` (default, for a terminal), `json` (the full report, for scripts) or `markdown` (a GitHub-flavored table without terminal colors, for a CI job summary or a pull request comment).

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Compared, with no regression (or `--no-fail`) |
| `1` | Any other error, such as a refused credential or an unreachable service |
| `2` | Invalid command-line arguments |
| `3` | Compared, and at least one benchmark regressed |
| `4` | The base or head commit has no results; the message says which |

In CI, `4` usually means the base was never benchmarked, for example because the job was only just added. The [GitHub Action](github-actions.md) reports it as a notice rather than a failure.
