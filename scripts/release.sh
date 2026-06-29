#!/usr/bin/env bash
# Bump version, validate changelog, commit, and tag a release.
#
# Usage:
#   ./scripts/release.sh 0.2.0           # create commit + tag locally
#   ./scripts/release.sh 0.2.0 --push    # also push main and tag to origin
#   ./scripts/release.sh 0.2.0 --allow-same  # allow re-bumping to same version
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION=""
PUSH=false
ALLOW_SAME=false

usage() {
  cat <<'EOF'
Usage: ./scripts/release.sh VERSION [--push] [--allow-same]

  VERSION     Semantic version without v prefix (e.g. 0.2.0)
  --push      Push main and the new tag to origin after creating them locally
  --allow-same  Skip check that Cargo.toml version differs from VERSION
EOF
}

die() {
  echo "error: $*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --push)
      PUSH=true
      shift
      ;;
    --allow-same)
      ALLOW_SAME=true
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

TAG="v${VERSION}"

[[ -f Cargo.toml ]] || die "Cargo.toml not found (run from repository root)"
[[ -f CHANGELOG.md ]] || die "CHANGELOG.md not found"

if [[ -n "$(git status --porcelain)" ]]; then
  die "working tree is not clean; commit or stash changes first"
fi

BRANCH="$(git rev-parse --abbrev-ref HEAD)"
[[ "$BRANCH" == "main" ]] || die "must be on main branch (currently on $BRANCH)"

CURRENT_VERSION="$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/')"
if [[ "$ALLOW_SAME" != true && "$CURRENT_VERSION" == "$VERSION" ]]; then
  die "Cargo.toml is already at $VERSION; pass --allow-same to override"
fi

if ! grep -q "## \\[${VERSION}\\]" CHANGELOG.md; then
  die "CHANGELOG.md has no section for [$VERSION]; add ## [$VERSION] - YYYY-MM-DD first"
fi

if git rev-parse "$TAG" >/dev/null 2>&1; then
  die "tag $TAG already exists locally"
fi

sed -i.bak "s/^version = \".*\"/version = \"${VERSION}\"/" Cargo.toml
rm -f Cargo.toml.bak

echo "Updating Cargo.lock..."
cargo check --offline

echo "Running tests..."
cargo test --locked

git add Cargo.toml Cargo.lock CHANGELOG.md
git commit -m "release: ${TAG}"

git tag -a "$TAG" -m "rtime ${TAG}"

echo ""
echo "Created commit and annotated tag ${TAG}."
echo ""
echo "Review locally, then push:"
echo "  git push origin main"
echo "  git push origin ${TAG}"
echo ""

if [[ "$PUSH" == true ]]; then
  git push origin main
  git push origin "$TAG"
  echo "Pushed main and ${TAG} to origin."
fi
