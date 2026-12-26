# Comparing commits

`rafn compare` compares the benchmark results of two commits, from the local snapshots or the rafn cloud service depending on the [backend](local-and-cloud.md#backend):

```sh
rafn compare --base main --head HEAD
```

- `--base` and `--head` take any commit-ish; rafn resolves it to the full SHA.
- `--threshold` sets the regression threshold percentage, overriding `[bench] threshold` in `rafn.toml`.
- `--no-fail` reports regressions without exiting with code `3`.
- `--format` is `table` (default, for a terminal), `json` (the full report, for scripts) or `markdown` (a GitHub-flavored table without terminal colors, for a CI job summary or a pull request comment).

## Reading a comparison

`rafn bench`, `rafn compare`, the action's job summary and its pull request comment all show the same report:

| Benchmark | Base | Head | Diff | Change | Verdict |
| --- | ---: | ---: | ---: | ---: | --- |
| parse (wall_time) {"size":100} | 723.108 ns | 1.531 µs | +807.394 ns | +111.7% | ❌ regressed |

- **Benchmark** is the benchmark's name, the metric in parentheses, and its parameters if it has any. Each metric of a benchmark has its own row.
- **Base** and **Head** are the means of the two commits. On a pull request, the head is the merge commit GitHub checks out, not the branch's last commit.
- **Change** is the difference relative to the base. It is `unbounded` when the base is zero.
- **Verdict** is `unchanged` while the change is within the threshold, in either direction. Beyond it, slower or larger is `regressed` and faster or smaller is `improved`. For throughput and ratios it is the other way round: a drop is `regressed`.

Regressions come first, then the largest changes. Below the table:

| Line | Meaning |
| --- | --- |
| `+ … added` | Only the head has this benchmark. |
| `- … removed` | Only the base has it: it was deleted, renamed, or not run this time. |
| `? … incomparable` | The two commits recorded it in units that cannot be converted, such as bytes and a ratio. |
| `! … invalid` | A recorded mean is not a usable number. |

The last two are counted as `unassessable`. Only `regressed` rows make a comparison fail.

## Choosing a threshold

The default is 5%. The verdict compares two means and nothing else: it does not take the spread of the measurements into account. A threshold below the noise of the machine therefore reports regressions that are not there.

- To measure the noise, run `rafn bench` on a few commits that do not change the benchmarked code and look at the largest change. Set the threshold above it.
- The two commits should be measured on the same kind of machine. Hosted CI runners can differ from one job to the next, and benchmarks of a few nanoseconds vary most.
- Set it for the project in `rafn.toml`, which the GitHub Action also reads, or for one run with `--threshold`:

```toml
[bench]
threshold = 10.0
```

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Compared, with no regression (or `--no-fail`) |
| `1` | Any other error, such as a refused credential or an unreachable service |
| `2` | Invalid command-line arguments |
| `3` | Compared, and at least one benchmark regressed |
| `4` | The base or head commit has no results; the message says which |

In CI, `4` usually means the base was never benchmarked, for example because the job was only just added. The [GitHub Action](github-actions.md) reports it as a notice rather than a failure.
