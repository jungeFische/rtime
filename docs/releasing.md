# Releasing rtime

This guide is for maintainers who publish new versions of rtime. Team members installing rtime should see [installation.md](installation.md) instead.

## Overview

Releases are **tag-driven**. When you push a git tag matching `vX.Y.Z`, the
[release workflow](../.github/workflows/release.yml) (GitHub Actions):

1. Checks that the tag matches the `Cargo.toml` version and runs the tests
2. Builds binaries for four platforms on native runners
3. Creates a GitHub release with the binaries as assets and the `CHANGELOG.md` section as notes

```mermaid
flowchart LR
  tagPush["git push tag vX.Y.Z"] --> test["test: tag check + cargo test"]
  test --> build["build: 4 platform binaries"]
  build --> release["release: GitHub release with assets"]
```

The helper scripts automate local release prep:

- [`scripts/changelog.sh`](../scripts/changelog.sh) — draft a changelog section from git history ([git-cliff](https://git-cliff.org/))
- [`scripts/release.sh`](../scripts/release.sh) — version bump, changelog validation, commit, and annotated tag creation

## Prerequisites

- Write access to the GitHub repository (required to push `main` and tags)
- Local **Rust 1.89+** with `cargo test` working
- **git-cliff** for changelog generation (one-time install):

  ```bash
  cargo install git-cliff --locked
  ```

- GitHub Actions enabled for the repository (the default)

## Versioning policy

rtime follows [Semantic Versioning](https://semver.org/):

| Bump | When |
|------|------|
| **MAJOR** | Breaking changes to YAML format, CLI flags, or saved file structure |
| **MINOR** | New features, backward-compatible |
| **PATCH** | Bug fixes, backward-compatible |

**Single source of truth:** the `version` field in [`Cargo.toml`](../Cargo.toml).

**Git tags** use a `v` prefix: tag `v0.2.0` corresponds to Cargo version `0.2.0`. CI rejects mismatched tag and `Cargo.toml` versions.

Releases are cut from **`main`** only, after pull requests are merged and CI is green.

## Commit messages

Changelog generation reads conventional commit prefixes. Use these when merging work to `main`:

| Prefix | Changelog section | Example |
|--------|-------------------|---------|
| `feat:` / `feat(scope):` | Added | `feat(tui): accordion navigation` |
| `fix:` / `fix(scope):` | Fixed | `fix(tui): show empty project in drill-in` |
| `perf:` | Changed | `perf: reduce YAML reload time` |
| `docs:`, `refactor:`, `chore:`, `ci:`, `test:` | Skipped | Internal or non-user-facing work |

Messages that do not match a prefix (for example `fixed column width`) are omitted from the generated changelog. Edit the draft before committing if you want to include or reword entries.

## Step-by-step release

### 1. Prepare on main

```bash
git checkout main
git pull
cargo test --locked
```

Review open pull requests and ensure `main` reflects what you intend to ship.

### 2. Generate and review the changelog

Generate a draft section for the target version:

```bash
./scripts/changelog.sh 0.2.0
```

Preview without modifying [`CHANGELOG.md`](../CHANGELOG.md):

```bash
./scripts/changelog.sh 0.2.0 --dry-run
```

The script collects commits since the latest CLI tag `vX.Y.Z` (or all history if no tag exists yet), skips commits scoped to an app front end (`feat(tauri): …`, `fix(apple): …`), maps `feat`/`fix`/`perf` prefixes to Keep a Changelog sections via [`cliff.toml`](../cliff.toml), and inserts `## [0.2.0] - YYYY-MM-DD` below `[Unreleased]`.

Review the generated entry: reword bullets, add context, or drop entries that should not ship. Then commit the changelog **before** running the release script:

```bash
git add CHANGELOG.md
git commit -m "docs: changelog for 0.2.0"
```

`release.sh` requires a clean working tree, so the changelog cannot be part of the `release: v0.2.0` commit.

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

Open the **Actions** tab on GitHub and select the **Release** run for the tag. All jobs must succeed:

| Job | Purpose |
|-----|---------|
| `test` | Ensures the tag matches `Cargo.toml`, runs `cargo test --locked` |
| `build (rtime-linux-x86_64)` | Linux binary (Ubuntu 22.04 runner) |
| `build (rtime-linux-aarch64)` | ARM64 Linux binary (Ubuntu 22.04 ARM runner) |
| `build (rtime-darwin-aarch64)` | Apple Silicon binary (macOS runner) |
| `build (rtime-darwin-x86_64)` | Intel macOS binary (cross-compiled on the macOS runner) |
| `release` | Creates the GitHub release with the four binaries |

### 5. Verify the release

Install the new version:

```bash
RTIME_VERSION=v0.2.0 bash scripts/install.sh
```

Confirm:

```bash
rtime --version
rtime --help
rtime examples/timesheet.yaml
```

The TUI title bar also shows the running version (`rtime 0.2.0`).

### 6. Announce

Notify the team (Slack, email, etc.). The GitHub release page shows the changelog section and an install snippet users can copy.

## What CI publishes

Each tagged release produces four binaries as assets of the GitHub release:

| Platform | Asset name |
|----------|------------|
| Linux x86_64 | `rtime-linux-x86_64` |
| Linux ARM64 | `rtime-linux-aarch64` |
| macOS Apple Silicon | `rtime-darwin-aarch64` |
| macOS Intel | `rtime-darwin-x86_64` |

Download URL pattern:

```text
https://github.com/jungeFische/rtime/releases/download/<tag>/rtime-<platform>
```

The [`scripts/install.sh`](../scripts/install.sh) script resolves the correct asset for the user's OS and architecture.

The release notes are the tag's section from `CHANGELOG.md`, followed by the install snippet.

## Publishing an existing tag

The release workflow runs from the workflow file in the tagged commit, so tags
created before [`.github/workflows/release.yml`](../.github/workflows/release.yml)
existed (up to `v0.6.0`) do not publish anything when pushed. To publish such a
tag, or to retry a failed release after deleting the partial GitHub release:

1. Open **Actions → Release → Run workflow**
2. Enter the tag (e.g. `v0.6.0`) and run it

The workflow checks out the tag and builds it exactly like a tag push.

## Continuous integration

[`.github/workflows/ci.yml`](../.github/workflows/ci.yml) runs `cargo test
--locked` on pushes to any branch and on pull requests, but only when
`Cargo.*`, `core/`, `src/`, `examples/` or the workflow itself change.

## App front ends

This guide, `CHANGELOG.md`, the scripts and the CI pipeline cover the `rtime` CLI
only. The desktop apps in [`tauri/`](../tauri/), [`egui/`](../egui/) and
[`apple/`](../apple/) will be released on their own, with their own version,
changelog and tag prefix (`tauri-vX.Y.Z`, `apple-vX.Y.Z`). That process is not
set up yet; until then:

- The release workflow runs only for tags matching `v[0-9]*`, so an app tag never
  builds or publishes CLI binaries, and `changelog.sh` ignores app tags.
- `install.sh` picks the highest `vX.Y.Z` release, so app releases in the same
  repository do not affect it.
- Commits scoped `tauri`, `egui` or `apple` stay out of the CLI changelog. Changes
  to the shared core (scope `core`) appear in it.
- Commits that only touch an app front end or docs do not run `ci.yml`.

## Hotfix and rollback

**Bad release, not yet announced:**

1. Delete the GitHub release and the remote tag (`git push origin :refs/tags/vX.Y.Z`)
2. Fix the issue on `main`
3. Release a new patch version — **never reuse a published tag**

**Urgent production fix:**

Prefer fixing on `main` and releasing `X.Y.(Z+1)`. Branch from a release tag only when `main` has diverged with unreleasable changes.

## Troubleshooting

| Problem | Solution |
|---------|----------|
| `test` fails at the tag check | Tag must be `vX.Y.Z` matching `Cargo.toml` `version = "X.Y.Z"` |
| Release workflow did not start | Tags pushed in bulk (more than three at once) do not trigger workflows; push the tag alone or [run the workflow by hand](#publishing-an-existing-tag) |
| `release` fails: release already exists | Delete the existing GitHub release (keep the tag), then run the workflow by hand |
| `release.sh`: changelog missing | Run `./scripts/changelog.sh X.Y.Z` first, or add `## [X.Y.Z] - date` manually |
| `release.sh`: dirty tree | Commit or stash unrelated changes first (including the changelog commit) |
| `changelog.sh`: git-cliff not found | Install with `cargo install git-cliff --locked` |
| `changelog.sh`: empty section | No matching conventional commits since the last tag |
| `changelog.sh`: section exists | `CHANGELOG.md` already contains `## [X.Y.Z]` |
| Install returns 404 | Confirm the release workflow completed for that tag |

## Files involved

| File | Role |
|------|------|
| [`Cargo.toml`](../Cargo.toml) | Version source of truth; baked into `rtime --version` and TUI title bar |
| [`CHANGELOG.md`](../CHANGELOG.md) | Human-readable release notes, also used for the GitHub release |
| [`cliff.toml`](../cliff.toml) | git-cliff configuration (commit parsers, Keep a Changelog template) |
| [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) | Tests on branch pushes and pull requests |
| [`.github/workflows/release.yml`](../.github/workflows/release.yml) | Test, build, and release pipeline for `vX.Y.Z` tags |
| [`scripts/changelog.sh`](../scripts/changelog.sh) | Generate changelog section from git history |
| [`scripts/release.sh`](../scripts/release.sh) | Local release helper (bump, validate, commit, tag) |
| [`scripts/install.sh`](../scripts/install.sh) | Consumer install script (uses `--version` smoke test) |
| [`src/main.rs`](../src/main.rs) | CLI version via clap |
| [`src/tui/draw.rs`](../src/tui/draw.rs) | TUI title bar version display |
