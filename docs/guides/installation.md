# Installation

rafn is one executable. Prebuilt versions exist for Linux and macOS (x86-64 and arm64) and for Windows (x86-64). The Linux ones need glibc 2.17 or newer, so they do not run on Alpine. The Windows one needs the [Visual C++ Redistributable](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist), which most machines already have.

`rafn bench` also needs the toolchain of the project it benchmarks, and `git`.

## Package managers

| Method | Install | Upgrade |
| --- | --- | --- |
| Homebrew (macOS/Linux) | `brew install voron-software/tap/rafn` | `brew upgrade rafn` |
| winget (Windows) | `winget install VoronSoftware.Rafn` | `winget upgrade VoronSoftware.Rafn` |
| uv | `uv tool install rafn` | `uv tool upgrade rafn` |
| pipx | `pipx install rafn` | `pipx upgrade rafn` |
| npm | `npm install -g @voron-software/rafn` | `npm install -g @voron-software/rafn@latest` |
| cargo-binstall | `cargo binstall rafn` | `cargo binstall rafn` |

`pip install rafn` works too, inside a virtual environment. `uv tool` and `pipx` give rafn an environment of its own and put it on the `PATH`, so they also work where the system's Python refuses `pip install`.

`cargo install rafn` builds from source instead, on any platform Rust supports.

## Run without installing

```sh
uvx rafn bench
pipx run rafn bench
npx @voron-software/rafn bench
pnpm dlx @voron-software/rafn bench
bunx @voron-software/rafn bench
```

Each downloads rafn on first use and keeps it in the tool's cache. The npm launcher needs Node.js, also under `bunx`. To always run the same version, name it: `uvx rafn@0.2.0`, `npx @voron-software/rafn@0.2.0`.

## Download a release

Each [GitHub release](https://github.com/voron-software/rafn/releases) has one archive per platform, holding only the executable, and `rafn-checksums.txt` with their SHA-256 sums.

| Platform | Archive |
| --- | --- |
| Linux x86-64 | `rafn-x86_64-unknown-linux-gnu.tar.gz` |
| Linux arm64 | `rafn-aarch64-unknown-linux-gnu.tar.gz` |
| macOS Intel | `rafn-x86_64-apple-darwin.tar.gz` |
| macOS Apple silicon | `rafn-aarch64-apple-darwin.tar.gz` |
| Windows x86-64 | `rafn-x86_64-pc-windows-msvc.zip` |

On Linux, with the archive's name from the table:

```sh
archive=rafn-x86_64-unknown-linux-gnu.tar.gz
url=https://github.com/voron-software/rafn/releases/latest/download
curl -fsSLO "$url/$archive" &&
  curl -fsSLO "$url/rafn-checksums.txt" &&
  sha256sum --check --ignore-missing rafn-checksums.txt &&
  tar -xzf "$archive" &&
  mkdir -p ~/.local/bin &&
  mv rafn ~/.local/bin/
```

Nothing is installed if a download or the checksum check fails. `~/.local/bin` has to be on the `PATH`. On macOS, use `shasum -a 256` in place of `sha256sum`. For a fixed version, replace `latest/download` with `download/v0.2.0`.

On Windows, in PowerShell:

```powershell
$archive = "rafn-x86_64-pc-windows-msvc.zip"
$url = "https://github.com/voron-software/rafn/releases/latest/download"
Invoke-WebRequest "$url/$archive" -OutFile $archive
Invoke-WebRequest "$url/rafn-checksums.txt" -OutFile rafn-checksums.txt
$expected = (Select-String -Path rafn-checksums.txt -SimpleMatch $archive).Line.Split(" ")[0]
if ((Get-FileHash $archive).Hash -eq $expected) {
    Expand-Archive $archive -DestinationPath "$HOME\rafn"
} else {
    Write-Error "checksum mismatch"
}
```

Then add `%USERPROFILE%\rafn` to the `PATH`.

## In GitHub Actions

The [GitHub Action](github-actions.md) installs rafn itself. A workflow that only needs the executable can use `taiki-e/install-action` with `tool: rafn`.
