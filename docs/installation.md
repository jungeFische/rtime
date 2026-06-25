# Installing rtime for Team Members

rtime is distributed as pre-built binaries through your GitLab project. Pick the method that fits your role.

## Quick install (recommended)

Install the latest release binary with the install script. Replace `your-group/rtime` with your GitLab project path.

```bash
curl -fsSL "https://gitlab.com/your-group/rtime/-/raw/main/scripts/install.sh" \
  | RTIME_GITLAB_PROJECT=your-group/rtime bash
```

For a self-hosted GitLab instance:

```bash
curl -fsSL "https://gitlab.example.com/your-group/rtime/-/raw/main/scripts/install.sh" \
  | RTIME_GITLAB_HOST=gitlab.example.com \
    RTIME_GITLAB_PROJECT=your-group/rtime \
    bash
```

Install a specific version:

```bash
RTIME_GITLAB_PROJECT=your-group/rtime \
RTIME_VERSION=v0.1.0 \
bash scripts/install.sh
```

The script detects your OS and CPU architecture, downloads the matching binary from the GitLab Generic Package Registry, and installs it to `~/.local/bin/rtime`.

Make sure `~/.local/bin` is on your `PATH`:

```bash
export PATH="$HOME/.local/bin:$PATH"
```

Add that line to your shell profile (`~/.bashrc`, `~/.zshrc`, etc.) if needed.

### Private repositories

If the project is private, create a GitLab [personal access token](https://docs.gitlab.com/ee/user/profile/personal_access_tokens.html) with `read_api` scope and pass it to the installer:

```bash
curl -fsSL "https://gitlab.com/your-group/rtime/-/raw/main/scripts/install.sh" \
  | RTIME_GITLAB_PROJECT=your-group/rtime \
    RTIME_GITLAB_TOKEN=glpat-xxxxxxxxxxxx \
    bash
```

Avoid committing tokens to shell history in shared environments. Prefer exporting `RTIME_GITLAB_TOKEN` in your profile or using a credential helper.

### Install script environment variables

| Variable | Required | Default | Description |
|----------|----------|---------|-------------|
| `RTIME_GITLAB_PROJECT` | yes | — | Project path (`group/rtime`) or numeric project ID |
| `RTIME_GITLAB_HOST` | no | `gitlab.com` | GitLab hostname |
| `RTIME_VERSION` | no | latest release | Git tag to install (e.g. `v0.1.0`) |
| `RTIME_INSTALL_DIR` | no | `~/.local/bin` | Destination directory |
| `RTIME_GITLAB_TOKEN` | no | — | Token for private project access |

### Supported platforms

Pre-built binaries are published for:

| Platform | Asset name |
|----------|------------|
| Linux x86_64 | `rtime-linux-x86_64` |
| Linux ARM64 | `rtime-linux-aarch64` |
| macOS Apple Silicon | `rtime-darwin-aarch64` |
| macOS Intel | `rtime-darwin-x86_64` |

Windows is not covered by pre-built binaries. Use [cargo install from Git](#install-with-cargo-from-git-developers) or [build from source](#build-from-source).

---

## Manual download

1. Open your project's **Deploy → Package Registry** page, or go to **Releases**.
2. Download the asset matching your platform for the desired version.
3. Make it executable and move it onto your `PATH`:

```bash
chmod +x rtime-darwin-aarch64
mv rtime-darwin-aarch64 ~/.local/bin/rtime
```

Direct download URL pattern:

```text
https://<host>/api/v4/projects/<project-id-or-encoded-path>/packages/generic/rtime/<version>/rtime-<platform>
```

Example:

```bash
curl --header "PRIVATE-TOKEN: $RTIME_GITLAB_TOKEN" \
  --output rtime \
  "https://gitlab.com/api/v4/projects/your-group%2Frtime/packages/generic/rtime/v0.1.0/rtime-linux-x86_64"
chmod +x rtime
mv rtime ~/.local/bin/
```

---

## Install with cargo from Git (developers)

If you already have Rust installed (1.85 or newer):

```bash
cargo install --git https://gitlab.com/your-group/rtime.git --tag v0.1.0
```

For SSH:

```bash
cargo install --git git@gitlab.com:your-group/rtime.git --tag v0.1.0
```

The binary is placed in `~/.cargo/bin`. Ensure that directory is on your `PATH`.

To track the latest `main` branch (less stable):

```bash
cargo install --git git@gitlab.com:your-group/rtime.git
```

---

## Build from source

Clone the repository and build locally:

```bash
git clone git@gitlab.com:your-group/rtime.git
cd rtime
cargo build --release
```

The binary is at `target/release/rtime`. Copy or symlink it to a directory on your `PATH`.

---

## Creating a release (maintainers)

Releases are created automatically when you push a git tag. CI runs tests, builds binaries for all supported platforms, uploads them to the Generic Package Registry, and creates a GitLab Release page.

### First-time setup

1. Push this repository to GitLab.
2. Ensure GitLab CI/CD is enabled for the project.
3. Confirm shared Linux runners are available (default on GitLab.com and most self-hosted instances).

### Publish a new version

1. Update the version in `Cargo.toml` if needed.
2. Commit the change.
3. Create and push a tag:

```bash
git tag v0.1.0
git push origin v0.1.0
```

4. Watch the pipeline on the **CI/CD → Pipelines** page.
5. When it completes, binaries appear under **Deploy → Package Registry** and on the **Releases** page.

### CI pipeline overview

| Stage | When | What it does |
|-------|------|--------------|
| `test` | branches, MRs, tags | `cargo test --locked` |
| `build` | tags only | cross-compiles binaries and uploads to Package Registry |
| `release` | tags only | creates a GitLab Release with download links |

Tagged builds produce these assets:

- `rtime-linux-x86_64`
- `rtime-linux-aarch64`
- `rtime-darwin-aarch64`
- `rtime-darwin-x86_64`

### Troubleshooting CI

- **Cross-compile jobs fail:** the pipeline uses `cargo-zigbuild` with the `zig` compiler. Check the job log for the specific target error.
- **Package upload fails:** verify the tag pipeline has permission to publish packages (default for project members with maintainer role).
- **Release job fails:** ensure the `release-cli` image is reachable from your GitLab instance.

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
| `401 Unauthorized` on download | Set `RTIME_GITLAB_TOKEN` for private projects |
| `404` for package | Check `RTIME_VERSION` exists and CI completed for that tag |
| `unsupported platform` | Build from source or use `cargo install --git` |
| macOS "cannot be opened" gatekeeper warning | Remove quarantine: `xattr -d com.apple.quarantine ~/.local/bin/rtime` |
