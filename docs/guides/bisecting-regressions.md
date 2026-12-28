# Bisecting regressions

`rafn bisect` finds the commit that introduced a performance regression. It benchmarks `--good` and `--bad` to confirm a regression exists, then drives `git bisect run`, benchmarking each candidate commit:

```sh
rafn bisect --good v1.2.0 --runs 3 -- parse
```

- `--bad` defaults to `HEAD`.
- `--good` defaults to the newest ancestor of `--bad` (following first parents, up to 200 commits) whose stored results are faster, by more than the threshold, than the stored results nearest `--bad`. They come from the same place `rafn trend` reads: the cloud, or local snapshots. With `--benchmark`, only matching benchmarks count. If there is no such commit, rafn asks for `--good`.
- Only benchmarks that regressed between `--good` and `--bad` (by more than the threshold) decide each step.
- A commit is bad when any of those benchmarks is closer to its `--bad` mean than to its `--good` mean, so noise smaller than half the regression does not mislead the search.
- Commits that fail to build or benchmark, or that do not produce every one of those benchmarks, are skipped.
- `--build-cmd` runs a shell command before benchmarking each commit.
- Arguments after `--` go to the benchmark framework, as with `rafn bench`. Passing a benchmark filter there (for Criterion, `-- parse`) skips the benchmarks that don't matter at every step. `--benchmark` only filters results after the run.
- `--runs` averages several runs per commit, for noisy benchmarks.
- The working tree must have no uncommitted changes to tracked files.
- Bisect always measures on this machine, including both endpoints. Stored results only suggest the good commit, because they may come from another machine. Nothing is saved or uploaded.

stdout holds the good/bad comparison and the first bad commit with its means next to the good and bad ones. Progress, each step's verdict and benchmark output go to stderr.

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | First bad commit found |
| `1` | No regression between good and bad |
| `2` | Dirty working tree |
| `3` | Bisect failed |

## Interrupted runs

If a run is interrupted, `rafn bisect --reset` restores the original checkout and removes rafn's temporary state, kept under `.git/rafn/bisect/`.
