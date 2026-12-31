# Documentation

The [project README](../README.md) covers installation and a quickstart.

## Architecture

How rafn is built and why.

- [Transport security](architecture/transport-security.md): TLS provider and trust roots, and which URLs may carry a credential.
- [Credential handling](architecture/credential-handling.md): credential resolution order, the channel interceptor, the OIDC token fetch and error mapping.

## Guides

Task-oriented how-tos.

- [Installation](guides/installation.md): package managers, running without installing, and verified downloads from a release.
- [Getting started](guides/getting-started.md): from a first benchmark to a comparison on every pull request.
- [Local use and the cloud](guides/local-and-cloud.md): where snapshots are kept, how `rafn bench` picks a baseline, and moving local history to the cloud.
- [Authentication](guides/authentication.md): API keys and how to create, replace and revoke them, keyless GitHub Actions OIDC, and what refusal messages mean.
- [GitHub Actions](guides/github-actions.md): the composite action: what it runs per event, its inputs and output.
- [Comparing commits](guides/comparing-commits.md): `rafn compare`'s output formats, what the report means, choosing a threshold, and exit codes.
- [Bisecting regressions](guides/bisecting-regressions.md): finding the commit that made a benchmark slower, and the exit codes.
- [Framework examples](guides/framework-examples.md): the example project per framework, run locally or in Docker.

## Reference

- [Configuration](reference/configuration.md): every `rafn.toml` key, environment variable and user setting, and which one wins.
