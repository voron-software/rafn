# Configuration

rafn works without any configuration. Everything here is optional.

## Precedence

A setting is taken from the first of these that has it:

1. A command-line option, such as `--threshold`
2. An environment variable
3. `rafn.toml`
4. The user configuration file (API URL only)
5. What git reports (repository only), or the default

## `rafn.toml`

rafn looks for `rafn.toml` in the current directory, then in each parent, and uses the first one found; files are not merged. `rafn init` creates one. Its directory also holds the snapshots, in `.rafn/snapshots`. Without a `rafn.toml`, they go in the git repository's root.

```toml
[backend]
type = "auto"

[backend.cloud]
api_url = "https://api.rafn.dev"

[project.repository]
forge = "github.com"
owner = "acme"
repository = "widgets"

[bench]
threshold = 5.0
```

| Key | Default | Meaning |
| --- | --- | --- |
| `backend.type` | `auto` | Where results are read from: `auto`, `local` or `cloud`. See [Backend](../guides/local-and-cloud.md#backend). `auto` needs a release after 0.2.0, whose default is `cloud`. |
| `backend.cloud.api_url` | the user configuration's `cloud.api_url` | The Rafn API's URL. Must be `https://`, except for [loopback hosts](../guides/authentication.md#plain-http). |
| `project.repository.owner`, `project.repository.repository` | from the `origin` remote | The repository that results belong to. Set both, or neither. |
| `project.repository.forge` | `github.com`, or from the `origin` remote when the section is absent | The host of the repository. |
| `bench.threshold` | `5.0` | Percentage beyond which a change counts as a regression or an improvement, in `rafn bench`, `rafn compare` and `rafn bisect`. Zero or more. See [Choosing a threshold](../guides/comparing-commits.md#choosing-a-threshold). |

Keys that rafn does not know are ignored without a message, so check the spelling if a setting has no effect.

There is no key for the API key: it is read only from `RAFN_API_KEY`.

## Environment variables

Every `rafn.toml` key can be set as `RAFN_` followed by its path in capitals, with two underscores between levels:

| Variable | Same as |
| --- | --- |
| `RAFN_BACKEND__TYPE` | `backend.type` |
| `RAFN_BACKEND__CLOUD__API_URL` | `backend.cloud.api_url` |
| `RAFN_PROJECT__REPOSITORY__FORGE`, `..__OWNER`, `..__REPOSITORY` | `project.repository.*` |
| `RAFN_BENCH__THRESHOLD` | `bench.threshold` |

These have no `rafn.toml` key:

| Variable | Meaning |
| --- | --- |
| `RAFN_API_KEY` | The API key. See [Authentication](../guides/authentication.md). |
| `RAFN_COMMIT` | Same as `--commit` of `rafn bench` and `rafn push`. |
| `RAFN_BRANCH` | Same as `--branch` of `rafn bench`. |
| `RAFN_CLOUD__API_URL` | Overrides the user configuration's `cloud.api_url`. A URL in `rafn.toml` still wins; use `RAFN_BACKEND__CLOUD__API_URL` to override both. |
| `CI` | When set, `rafn bench` [saves results despite uncommitted changes](../guides/local-and-cloud.md#uncommitted-changes). |

## User configuration

`~/.config/rafn/config.toml` applies to every project of the user. It has one setting:

| Key | Default | Meaning |
| --- | --- | --- |
| `cloud.api_url` | `https://api.rafn.dev` | The Rafn API's URL, for projects whose `rafn.toml` sets none. |

`rafn config set cloud.api_url <url>` writes it, `rafn config get cloud.api_url` prints it, `rafn config show` prints the file's path and values, and `rafn config init` creates the file with the default.
