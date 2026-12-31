# Authentication

`rafn push` always talks to the rafn cloud service, and `rafn trend` and `rafn compare` do when the backend is the cloud (see [Local use and the cloud](local-and-cloud.md)). The service requires a credential. rafn picks one in this order:

1. The API key in `RAFN_API_KEY`, if set. An explicit key always wins, even in GitHub Actions.
2. In GitHub Actions, the workflow's OIDC token, if the job has `permissions: id-token: write`. No secret is involved.
3. Otherwise rafn stops with an error that says how to provide one.

`rafn bench` and `rafn bisect --good <commit>` run entirely locally. With no credential and no `[backend] type`, `rafn trend`, `rafn compare` and `rafn bisect` without `--good` read local snapshots, so only `rafn push` needs one. `rafn push --dry-run` does not need one either, because it never contacts the service.

[Credential handling](../architecture/credential-handling.md) describes how this works inside rafn.

## GitHub Actions

Grant the job `id-token: write` and rafn authenticates with the OIDC token GitHub issues for the run. There is no secret to create or rotate:

```yaml
jobs:
  push:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      id-token: write
    steps:
      - uses: actions/checkout@v4
      - uses: voron-software/rafn@v0.2.0
        with:
          command: push
```

rafn requests the token from the runner once per command, with the audience `rafn`, and sends it with every request. Keyless authentication needs rafn 0.1.7 or newer. If the job lacks the permission, rafn says so.

To authenticate with an API key instead (for example to use a specific key rather than the repository's identity), store it as a secret and pass it with the `api-key` input, which sets `RAFN_API_KEY` for the command:

```yaml
steps:
  - uses: voron-software/rafn@v0.2.0
    with:
      command: push
      api-key: ${{ secrets.RAFN_API_KEY }}
```

GitHub grants neither secrets nor `id-token: write` to workflows triggered by pull requests from forks, so `push`, `trend` and `compare` fail there with a message saying no credential is available. The action's default `command: auto` skips them on fork pull requests and only benchmarks.

## API key

Outside GitHub Actions, for example in other CI systems or on a workstation, provide a key through the `RAFN_API_KEY` environment variable:

```sh
export RAFN_API_KEY=<your key>
rafn push
```

The key is read only from the environment, never from `rafn.toml` or `~/.config/rafn/config.toml`, so it cannot be committed by accident.

### Create a key

An admin of the GitHub organization creates keys in the Rafn web app, on the **API keys** page. For a personal account, that is its owner.

1. Select **New key** and name it after the place that will use it, such as `ci` or `laptop`.
2. Copy the key. It is shown only once; the service stores a hash and cannot show it again.
3. Store it as a secret, for example the GitHub Actions secret `RAFN_API_KEY`.

A key belongs to the organization, not to the person who created it. It can read all of the organization's results and upload new ones, but it cannot create or revoke keys. It does not expire. One key per place means that replacing one does not affect the others.

### Replace or revoke a key

The page lists the active keys by their first characters and name. **Revoke** stops a key from the next request on, so to replace one without failed runs:

1. Create the new key.
2. Update the secret everywhere the old key is used.
3. Revoke the old key.

If a key may have leaked, revoke it first. A lost key cannot be recovered, only replaced.

## Plain HTTP

The API key and the OIDC token are sent as bearer tokens with every request, so the API URL must be `https://`. Plain `http://` is accepted only for loopback hosts (`localhost`, `127.0.0.0/8`, `[::1]`) such as a local development server. rafn refuses any other `http://` URL rather than send a credential unencrypted.

## When the service refuses a request

- If the service rejects the credential, rafn says so and names the credential it used.
- If the credential is valid but the service refuses the request, for example because the subscription is inactive or the quota is used up, rafn prints the reason the service gave.
- If something in front of the service, such as a proxy, a firewall or an access policy, refuses the request before it reaches rafn, the error shows the HTTP status instead. It says nothing about the credential or the subscription.
