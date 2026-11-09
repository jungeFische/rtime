#!/usr/bin/env bash
# Generate a Keep a Changelog section from git history using git-cliff.
#
# Usage:
#   ./scripts/changelog.sh 0.2.0            # insert ## [0.2.0] into CHANGELOG.md
#   ./scripts/changelog.sh 0.2.0 --dry-run  # print section to stdout only
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION=""
DRY_RUN=false

usage() {
  cat <<'EOF'
Usage: ./scripts/changelog.sh VERSION [--dry-run]

  VERSION     Semantic version without v prefix (e.g. 0.2.0)
  --dry-run   Print the generated section to stdout; do not modify CHANGELOG.md

Requires git-cliff (https://git-cliff.org/docs/installation/):

  cargo install git-cliff --locked
EOF
}

die() {
  echo "error: $*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run)
      DRY_RUN=true
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      die "unknown option: $1"
      ;;
    *)
      if [[ -n "$VERSION" ]]; then
        die "unexpected argument: $1"
      fi
      VERSION="$1"
      shift
      ;;
  esac
done

[[ -n "$VERSION" ]] || { usage; exit 1; }
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "VERSION must match MAJOR.MINOR.PATCH (got: $VERSION)"

[[ -f cliff.toml ]] || die "cliff.toml not found (run from repository root)"
[[ -f CHANGELOG.md ]] || die "CHANGELOG.md not found"

if grep -q "## \\[${VERSION}\\]" CHANGELOG.md; then
  die "CHANGELOG.md already has a section for [$VERSION]"
fi

GIT_CLIFF=""
if command -v git-cliff >/dev/null 2>&1; then
  GIT_CLIFF="git-cliff"
elif [[ -x "${HOME}/.cargo/bin/git-cliff" ]]; then
  GIT_CLIFF="${HOME}/.cargo/bin/git-cliff"
else
  die "git-cliff not found; install with: cargo install git-cliff --locked"
fi

TAG="v${VERSION}"
CLIFF_ARGS=(--config cliff.toml --tag "$TAG" --strip all)

# CLI tags only; app tags (tauri-v…, apple-v…) have their own releases.
LAST_TAG="$(git describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null || true)"
if [[ -n "$LAST_TAG" ]]; then
  CLIFF_RANGE="${LAST_TAG}..HEAD"
else
  CLIFF_RANGE="--unreleased"
fi

SECTION="$("$GIT_CLIFF" "${CLIFF_ARGS[@]}" $CLIFF_RANGE)"

if [[ -z "${SECTION//[[:space:]]/}" ]]; then
  die "git-cliff produced an empty section; no conventional commits since ${LAST_TAG:-the first commit}"
fi

if [[ "$DRY_RUN" == true ]]; then
  printf '%s\n' "$SECTION"
  exit 0
fi

if ! grep -q '^## \[Unreleased\]' CHANGELOG.md; then
  die "CHANGELOG.md has no ## [Unreleased] section"
fi

TMP="$(mktemp)"
trap 'rm -f "$TMP"' EXIT

printf '%s\n' "$SECTION" >"$TMP"

awk -v section="$TMP" '
  /^## \[Unreleased\]/ {
    print
    print ""
    while ((getline line < section) > 0) {
      print line
    }
    close(section)
    next
  }
  { print }
' CHANGELOG.md >"${TMP}.out"

mv "${TMP}.out" CHANGELOG.md

echo "Inserted ## [${VERSION}] into CHANGELOG.md."
echo "Review the entry, then commit before running ./scripts/release.sh ${VERSION}"
