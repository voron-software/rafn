# Getting started

This guide adds rafn to a Rust project that uses [Criterion](https://crates.io/crates/criterion): first on your machine, then on pull requests. The local part needs no account and takes about five minutes. For Java, C# and C++, only the benchmark itself differs; see [Framework examples](framework-examples.md).

## 1. Install rafn

```sh
cargo binstall rafn   # or: brew install voron-software/tap/rafn
```

[Installation](installation.md) lists the other package managers and direct downloads.

## 2. Have a benchmark

Skip this step if `cargo bench` already runs Criterion benchmarks. Otherwise add to `Cargo.toml`:

```toml
[dev-dependencies]
criterion = "0.8"

[[bench]]
name = "sum"
harness = false
```

and create `benches/sum.rs`:

```rust
use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;

fn sum(c: &mut Criterion) {
    c.bench_function("sum_to_1000", |b| {
        b.iter(|| (0..black_box(1000u64)).fold(0, |a, b| black_box(a + b)))
    });
}

criterion_group!(benches, sum);
criterion_main!(benches);
```

Check that it runs. This also adds Criterion to `Cargo.lock`, which has to be committed before rafn records a result:

```sh
cargo bench
```

## 3. Record a first result

```sh
rafn init
git add -A && git commit -m "Add rafn"
rafn bench
```

`rafn init` creates `rafn.toml` and adds `.rafn/snapshots` to `.gitignore`. `rafn bench` runs the benchmarks and saves the results as the snapshot of the current commit.

> rafn 0.2.0 writes `type = "cloud"` into `rafn.toml`. Change it to `type = "local"` to follow this guide without an account. 0.2.0 also needs a git `origin` remote.

## 4. Compare a change

Change the code, commit, and run it again. To see a regression, make the example's loop longer: `black_box(2000u64)`.

```sh
git commit -am "Slower sum"
rafn bench
```

rafn compares with the previous commit's snapshot, and exits with an error because the benchmark got slower:

```text
| Benchmark               | Base       | Head     | Diff        | Change % | Verdict     |
| sum_to_1000 (wall_time) | 723.108 ns | 1.531 µs | +807.394 ns | +111.7%  | ✗ regressed |

1 regressed, 0 improved, 0 unchanged, 0 added, 0 removed, 0 unassessable (threshold 5.00%)
```

[Reading a comparison](comparing-commits.md#reading-a-comparison) explains the columns and verdicts. From here:

- `rafn compare --base main --head HEAD` compares any two commits that have results.
- `rafn trend` lists the recorded history.
- `rafn bisect` [finds the commit](bisecting-regressions.md) that made a benchmark slower.

## 5. Compare every pull request

Results from CI go to the rafn cloud service, so your GitHub organization needs access to it. In GitHub Actions no key is needed: the job's own identity is the credential. If `rafn.toml` has a `type` line, remove it or set it to `"cloud"`. Then add `.github/workflows/benchmarks.yml`:

```yaml
name: Benchmarks

on:
  push:
    branches: [main]
  pull_request:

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
      - uses: voron-software/rafn@v0.2.0
```

The push to `main` records the results that pull requests are compared with, so the first comparison appears on a pull request opened after that run. It is in the job summary, and a regression adds a warning. If the service refuses the upload, the step fails and prints the reason.

[GitHub Actions](github-actions.md) covers the inputs, such as passing arguments to `cargo bench`, and [Local use and the cloud](local-and-cloud.md#moving-to-the-cloud) covers uploading the snapshots you already have.

If unchanged code is reported as regressed, see [Choosing a threshold](comparing-commits.md#choosing-a-threshold).
