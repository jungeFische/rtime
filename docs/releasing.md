# Releasing rtime

This guide is for maintainers who publish new versions of rtime. Team members installing rtime should see [installation.md](installation.md) instead.

## Overview

Releases are **tag-driven**. When you push a git tag matching `vX.Y.Z`, GitLab CI:

1. Runs tests (including a tag ↔ `Cargo.toml` version check)
2. Cross-compiles binaries for four platforms
3. Uploads assets to the Generic Package Registry
4. Creates a GitLab Release page with download links

```mermaid
flowchart LR
  tagPush["git push tag vX.Y.Z"] --> test["test: cargo test"]
  test --> tagCheck["test:tag-version"]
  tagCheck --> build["build: 4 platform binaries"]
  build --> upload["upload to Package Registry"]
  upload --> gitlabRelease["release-cli: GitLab Release page"]
```

The helper script [`scripts/release.sh`](../scripts/release.sh) automates the local steps: version bump, changelog validation, commit, and annotated tag creation.

## Prerequisites

- **Maintainer** role on the GitLab project (required to push tags and publish packages)
- Write access to the `main` branch
- Local **Rust 1.85+** with `cargo test` working
- GitLab CI/CD enabled with shared Linux runners (default on GitLab.com and most self-hosted instances)

## Versioning policy

rtime follows [Semantic Versioning](https://semver.org/):

| Bump | When |
|------|------|
| **MAJOR** | Breaking changes to YAML format, CLI flags, or saved file structure |
| **MINOR** | New features, backward-compatible |
| **PATCH** | Bug fixes, backward-compatible |

**Single source of truth:** the `version` field in [`Cargo.toml`](../Cargo.toml).

**Git tags** use a `v` prefix: tag `v0.2.0` corresponds to Cargo version `0.2.0`. CI rejects mismatched tag and `Cargo.toml` versions.

Releases are cut from **`main`** only, after merge requests are merged and CI is green.

## Step-by-step release

### 1. Prepare on main

```bash
git checkout main
git pull
cargo test --locked
```

Review open merge requests and ensure `main` reflects what you intend to ship.

### 2. Update the changelog

Edit [`CHANGELOG.md`](../CHANGELOG.md) following [Keep a Changelog](https://keepachangelog.com/):

1. Move items from `[Unreleased]` into a new section: `## [X.Y.Z] - YYYY-MM-DD`
2. Group changes under `Added`, `Changed`, `Fixed`, `Removed` as appropriate
3. Leave an empty `[Unreleased]` section at the top for the next cycle

Commit the changelog update before running the release script, or include it in the release commit by staging it first.

### 3. Run the release script

```bash
./scripts/release.sh 0.2.0
```

The script:

- Requires a clean working tree on `main`
- Verifies `CHANGELOG.md` contains `## [0.2.0]`
- Bumps `version` in `Cargo.toml`
- Runs `cargo test --locked`
- Creates commit `release: v0.2.0`
- Creates annotated tag `v0.2.0`

Review the commit and tag locally. When ready, push:

```bash
./scripts/release.sh 0.2.0 --push
```

Or push manually:

```bash
git push origin main
git push origin v0.2.0
```

**Options:**

| Flag | Description |
|------|-------------|
| `--push` | Push `main` and the new tag to `origin` after creating them |
| `--allow-same` | Skip the check that `Cargo.toml` differs from the target version |

### 4. Monitor CI

Open **CI/CD → Pipelines** in GitLab. For a tagged pipeline, all jobs must succeed:

| Job | Purpose |
|-----|---------|
| `test` | `cargo test --locked` |
| `test:tag-version` | Ensures tag matches `Cargo.toml` |
| `build:linux-x86_64` | Native Linux binary |
| `build:linux-aarch64` | Cross-compiled ARM64 Linux |
| `build:darwin-aarch64` | Cross-compiled Apple Silicon |
| `build:darwin-x86_64` | Cross-compiled Intel macOS |
| `release` | Creates GitLab Release with asset links |

### 5. Verify the release

Install the new version:

```bash
RTIME_GITLAB_PROJECT=pitcde/theos-spielwiese/rtime RTIME_VERSION=v0.2.0 bash scripts/install.sh
```

Confirm:

```bash
rtime --version
rtime --help
rtime examples/timesheet.yaml
```

The TUI title bar also shows the running version (`rtime 0.2.0`).

### 6. Announce

Notify the team (Slack, email, etc.). The GitLab **Releases** page includes an install snippet users can copy.

## What CI publishes

Each tagged release produces four binaries in the Generic Package Registry:

| Platform | Asset name |
|----------|------------|
| Linux x86_64 | `rtime-linux-x86_64` |
| Linux ARM64 | `rtime-linux-aarch64` |
| macOS Apple Silicon | `rtime-darwin-aarch64` |
| macOS Intel | `rtime-darwin-x86_64` |

Package URL pattern:

```text
https://<host>/api/v4/projects/<project>/packages/generic/rtime/<tag>/rtime-<platform>
```

The [`scripts/install.sh`](../scripts/install.sh) script resolves the correct asset for the user's OS and architecture.

## First release checklist

If this project has not shipped a release yet:

1. Push the repository to GitLab
2. Enable CI/CD for the project
3. Confirm shared Linux runners are available
4. Ensure [`CHANGELOG.md`](../CHANGELOG.md) has an entry for `0.1.0`
5. Run `./scripts/release.sh 0.1.0 --push`
6. Verify the pipeline completes and binaries appear under **Deploy → Package Registry**

## Hotfix and rollback

**Bad release, not yet announced:**

1. Delete the remote tag and GitLab Release
2. Fix the issue on `main`
3. Release a new patch version — **never reuse a published tag**

**Urgent production fix:**

Prefer fixing on `main` and releasing `X.Y.(Z+1)`. Branch from a release tag only when `main` has diverged with unreleasable changes.

## Troubleshooting

| Problem | Solution |
|---------|----------|
| `test:tag-version` fails | Tag must be `vX.Y.Z` matching `Cargo.toml` `version = "X.Y.Z"` |
| Cross-compile job fails | Check job log; pipeline uses `cargo-zigbuild` with `zig` |
| Package upload fails (403) | Maintainer role required to publish packages |
| Release job fails | Ensure `release-cli` image is reachable from your GitLab instance |
| `release.sh`: changelog missing | Add `## [X.Y.Z] - date` to `CHANGELOG.md` before running |
| `release.sh`: dirty tree | Commit or stash unrelated changes first |
| Install returns 404 | Confirm CI completed for that tag |

## Files involved

| File | Role |
|------|------|
| [`Cargo.toml`](../Cargo.toml) | Version source of truth; baked into `rtime --version` and TUI title bar |
| [`CHANGELOG.md`](../CHANGELOG.md) | Human-readable release notes |
| [`.gitlab-ci.yml`](../.gitlab-ci.yml) | Test, build, upload, and release pipeline |
| [`scripts/release.sh`](../scripts/release.sh) | Local release helper (bump, validate, commit, tag) |
| [`scripts/install.sh`](../scripts/install.sh) | Consumer install script (uses `--version` smoke test) |
| [`src/main.rs`](../src/main.rs) | CLI version via clap |
| [`src/tui/draw.rs`](../src/tui/draw.rs) | TUI title bar version display |
