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

The helper scripts automate local release prep:

- [`scripts/changelog.sh`](../scripts/changelog.sh) — draft a changelog section from git history ([git-cliff](https://git-cliff.org/))
- [`scripts/release.sh`](../scripts/release.sh) — version bump, changelog validation, commit, and annotated tag creation

## Prerequisites

- **Maintainer** role on the GitLab project (required to push tags and publish packages)
- Write access to the `main` branch
- Local **Rust 1.85+** with `cargo test` working
- **git-cliff** for changelog generation (one-time install):

  ```bash
  cargo install git-cliff --locked
  ```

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

Review open merge requests and ensure `main` reflects what you intend to ship.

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

## App front ends

This guide, `CHANGELOG.md`, the scripts and the CI pipeline cover the `rtime` CLI
only. The desktop apps in [`tauri/`](../tauri/) and, later, `apple/` will be
released on their own, with their own version, changelog and tag prefix
(`tauri-vX.Y.Z`, `apple-vX.Y.Z`). That process is not set up yet; until then:

- CLI CI jobs run only for tags matching `^v\d`, so an app tag never builds or
  publishes CLI binaries, and `changelog.sh` ignores app tags.
- Commits scoped `tauri` or `apple` stay out of the CLI changelog. Changes to the
  shared core (scope `core`) appear in it.
- Branch and merge request pipelines run `cargo test` only when `Cargo.*`,
  `core/`, `src/`, `examples/` or `.gitlab-ci.yml` change.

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
| `release.sh`: changelog missing | Run `./scripts/changelog.sh X.Y.Z` first, or add `## [X.Y.Z] - date` manually |
| `release.sh`: dirty tree | Commit or stash unrelated changes first (including the changelog commit) |
| `changelog.sh`: git-cliff not found | Install with `cargo install git-cliff --locked` |
| `changelog.sh`: empty section | No matching conventional commits since the last tag |
| `changelog.sh`: section exists | `CHANGELOG.md` already contains `## [X.Y.Z]` |
| Install returns 404 | Confirm CI completed for that tag |

## Files involved

| File | Role |
|------|------|
| [`Cargo.toml`](../Cargo.toml) | Version source of truth; baked into `rtime --version` and TUI title bar |
| [`CHANGELOG.md`](../CHANGELOG.md) | Human-readable release notes |
| [`cliff.toml`](../cliff.toml) | git-cliff configuration (commit parsers, Keep a Changelog template) |
| [`.gitlab-ci.yml`](../.gitlab-ci.yml) | Test, build, upload, and release pipeline |
| [`scripts/changelog.sh`](../scripts/changelog.sh) | Generate changelog section from git history |
| [`scripts/release.sh`](../scripts/release.sh) | Local release helper (bump, validate, commit, tag) |
| [`scripts/install.sh`](../scripts/install.sh) | Consumer install script (uses `--version` smoke test) |
| [`src/main.rs`](../src/main.rs) | CLI version via clap |
| [`src/tui/draw.rs`](../src/tui/draw.rs) | TUI title bar version display |
