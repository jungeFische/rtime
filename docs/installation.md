# Installing rtime

rtime is distributed as pre-built binaries through the
[GitHub releases](https://github.com/jungeFische/rtime/releases). Pick the method that fits your role.

## Quick install (recommended)

Install the latest release binary with the install script:

```bash
curl -fsSL "https://raw.githubusercontent.com/jungeFische/rtime/main/scripts/install.sh" | bash
```

Install a specific version:

```bash
RTIME_VERSION=v0.6.0 bash scripts/install.sh
```

The script detects your OS and CPU architecture, downloads the matching binary from the GitHub release, and installs it to `~/.local/bin/rtime`.

Make sure `~/.local/bin` is on your `PATH`:

```bash
export PATH="$HOME/.local/bin:$PATH"
```

Add that line to your shell profile (`~/.bashrc`, `~/.zshrc`, etc.) if needed.

### Install script environment variables

| Variable | Required | Default | Description |
|----------|----------|---------|-------------|
| `RTIME_GITHUB_REPO` | no | `jungeFische/rtime` | GitHub repository (`owner/name`) |
| `RTIME_VERSION` | no | latest CLI release | Git tag to install (e.g. `v0.6.0`) |
| `RTIME_INSTALL_DIR` | no | `~/.local/bin` | Destination directory |

### Supported platforms

Pre-built binaries are published for:

| Platform | Asset name |
|----------|------------|
| Linux x86_64 | `rtime-linux-x86_64` |
| Linux ARM64 | `rtime-linux-aarch64` |
| macOS Apple Silicon | `rtime-darwin-aarch64` |
| macOS Intel | `rtime-darwin-x86_64` |

The Linux binaries need glibc 2.35 or newer (Ubuntu 22.04, Debian 12 and later).

Windows is not covered by pre-built binaries. Use [cargo install from Git](#install-with-cargo-from-git-developers) or [build from source](#build-from-source).

---

## Manual download

1. Open the [releases page](https://github.com/jungeFische/rtime/releases).
2. Download the asset matching your platform for the desired version.
3. Make it executable and move it onto your `PATH`:

```bash
chmod +x rtime-darwin-aarch64
mv rtime-darwin-aarch64 ~/.local/bin/rtime
```

Direct download URL pattern:

```text
https://github.com/jungeFische/rtime/releases/download/<version>/rtime-<platform>
```

Example:

```bash
curl -fL --output rtime \
  "https://github.com/jungeFische/rtime/releases/download/v0.6.0/rtime-linux-x86_64"
chmod +x rtime
mv rtime ~/.local/bin/
```

---

## Install with cargo from Git (developers)

If you already have Rust installed (1.89 or newer):

```bash
cargo install --git https://github.com/jungeFische/rtime.git --tag v0.6.0
```

The binary is placed in `~/.cargo/bin`. Ensure that directory is on your `PATH`.

To track the latest `main` branch (less stable):

```bash
cargo install --git https://github.com/jungeFische/rtime.git
```

---

## Build from source

Clone the repository and build locally:

```bash
git clone https://github.com/jungeFische/rtime.git
cd rtime
cargo build --release
```

The binary is at `target/release/rtime`. Copy or symlink it to a directory on your `PATH`.

---

## Creating a release (maintainers)

See the [release guide](releasing.md) for versioning policy, the `scripts/release.sh` helper, CI pipeline details, and troubleshooting.

---

## Verify installation

```bash
rtime --help
rtime examples/timesheet.yaml
```

See [usage.md](usage.md) for day-to-day usage.

## Troubleshooting

| Problem | Solution |
|---------|----------|
| `command not found: rtime` | Add `~/.local/bin` (or your install dir) to `PATH` |
| `could not determine latest release` | GitHub API rate limit (60 requests/hour without login) reached; set `RTIME_VERSION` explicitly |
| `404` on download | Check `RTIME_VERSION` exists and the release workflow completed for that tag |
| `unsupported platform` | Build from source or use `cargo install --git` |
| `GLIBC_2.35 not found` | Linux distribution too old for the pre-built binary; build from source |
| macOS "cannot be opened" gatekeeper warning | Remove quarantine: `xattr -d com.apple.quarantine ~/.local/bin/rtime` |
