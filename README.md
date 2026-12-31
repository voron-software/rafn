# Rafn

Lightweight benchmark uploader for Rust Criterion, Java JMH, C# BenchmarkDotNet and C++ Google Benchmark projects.

A benchmark run in CI shows numbers for one commit, not whether a change made the code slower. rafn runs a project's existing benchmarks, saves the results as a snapshot per commit and reports regressions against the previous snapshot. It uploads snapshots to the rafn cloud service for trends and commit-to-commit comparison, and `rafn bisect` finds the commit that introduced a regression.

## Installation

| Method | Command |
|--------|---------|
| Homebrew (macOS/Linux) | `brew install voron-software/tap/rafn` |
| winget (Windows) | `winget install VoronSoftware.Rafn` |
| pip | `pip install rafn` |
| npm | `npm install -g @voron-software/rafn` |
| cargo-binstall | `cargo binstall rafn` |
| cargo install | `cargo install rafn` |

[Installation](https://github.com/voron-software/rafn/blob/main/docs/guides/installation.md) covers `uv`, `pipx`, running with `uvx` or `npx` without installing, and direct downloads.

## Quickstart

From the directory of a project that uses one of the supported frameworks. No account or configuration is needed:

```sh
rafn bench        # runs the benchmarks and saves a snapshot of the current commit
# change the code and commit, then
rafn bench        # compares with the earlier commit's snapshot and reports regressions
```

Snapshots stay in `.rafn/snapshots`. `rafn trend` and `rafn compare` work on them locally. `rafn bisect` benchmarks each commit it tests; without `--good`, it picks the good commit from the snapshots. `rafn init` writes a `rafn.toml` with the settings you may want to change; `rafn init --backend local` also keeps snapshots local even when a credential is set.

To move to the rafn cloud service for shared history and pull request comparisons, provide a credential and upload the snapshots you have:

```sh
export RAFN_API_KEY=<your key>
rafn push --all
```

[Local use and the cloud](https://github.com/voron-software/rafn/blob/main/docs/guides/local-and-cloud.md) explains where snapshots are kept and how rafn picks a baseline.

## Documentation

Guides for installation, authentication, the GitHub Action, bisecting and the framework examples, and the architecture docs, are in the [documentation index](https://github.com/voron-software/rafn/blob/main/docs/README.md).

## Contributing and license

See the [contributing guide](https://github.com/voron-software/.github/blob/main/.github/CONTRIBUTING.md). rafn is licensed under [Apache-2.0](https://github.com/voron-software/rafn/blob/main/LICENSE).
