# Local use and the cloud

rafn works with no account: snapshots are kept in the project, and every command except `rafn push` can work from them. The rafn cloud service adds shared history and pull request comparisons, and takes over by providing a credential.

## Backend

`[backend] type` in `rafn.toml` decides where `rafn trend` and `rafn compare` read results from:

| `type` | Reads from |
| --- | --- |
| `auto` (default) | The cloud when a credential is available (`RAFN_API_KEY`, or in GitHub Actions the job's OIDC token with `id-token: write`), otherwise local snapshots |
| `local` | Local snapshots only; `rafn push` does nothing |
| `cloud` | The cloud only; a missing credential is an error |

`rafn init --backend <type>` writes `rafn.toml` with that type; without `--backend` it leaves `type` unset, which means `auto`.

`rafn bench` always saves a local snapshot and compares with local snapshots. `rafn push` always uploads to the cloud. The [authentication guide](authentication.md) covers credentials.

## Snapshots

`rafn bench` saves each run as `.rafn/snapshots/<commit SHA>.pb` under the directory holding `rafn.toml` (or the git root). `rafn init` adds `.rafn/snapshots` to `.gitignore`.

A project with no git remote and no `[project.repository]` still works locally. `rafn push` then asks for one of the two, because the cloud keys results by repository.

## Which snapshot `rafn bench` compares with

`rafn bench` compares with the snapshot of the nearest earlier commit on the current commit's first-parent history, so switching branches or benchmarking commits out of order does not change the baseline. It looks back up to 1,000 commits. When git cannot walk the history, or a shallow clone's history reaches no saved commit, it uses the most recently saved snapshot of another commit.

## Uncommitted changes

When tracked files have uncommitted changes, `rafn bench` compares the results with the current commit's snapshot and does not save them: they are not the commit's results, and saving them would make them the baseline for the next commit. Untracked files, and changes to `rafn.toml` and the `.gitignore` beside it, do not count.

- To keep the results anyway, pass `--commit`.
- In CI (the `CI` variable is set), results are always saved, since a build may touch a tracked file such as a lockfile.
- With no snapshot of the current commit yet, record one from a clean tree: `git stash && rafn bench && git stash pop`.

## Moving to the cloud

1. Provide a credential: `export RAFN_API_KEY=<your key>`, or in GitHub Actions grant `id-token: write`.
2. Upload the snapshots you already have: `rafn push --all`.

With `type` left at `auto`, nothing in `rafn.toml` changes. If it says `type = "local"`, remove that line. To use an API other than the default, set `cloud.api_url` with `rafn config set cloud.api_url <url>`, or `api_url` under `[backend.cloud]` in `rafn.toml`.
