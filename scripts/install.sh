#!/usr/bin/env bash
# Install rtime from the project's GitHub releases.
#
# Usage:
#   bash scripts/install.sh
#
# One-liner:
#   curl -fsSL "https://raw.githubusercontent.com/jungeFische/rtime/main/scripts/install.sh" \
#     | bash
set -euo pipefail

RTIME_GITHUB_REPO="${RTIME_GITHUB_REPO:-jungeFische/rtime}"
RTIME_VERSION="${RTIME_VERSION:-}"
RTIME_INSTALL_DIR="${RTIME_INSTALL_DIR:-${HOME}/.local/bin}"

usage() {
  cat <<'EOF'
Install rtime from a GitHub repository's releases.

Optional environment variables:
  RTIME_GITHUB_REPO   GitHub repository (default: jungeFische/rtime)
  RTIME_VERSION       Release tag to install (default: latest CLI release)
  RTIME_INSTALL_DIR   Install directory (default: ~/.local/bin)

Examples:
  bash scripts/install.sh
  RTIME_VERSION=v0.6.0 bash scripts/install.sh
EOF
}

die() {
  echo "error: $*" >&2
  exit 1
}

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || die "missing required command: $1"
}

detect_platform() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"

  case "${os}-${arch}" in
    Linux-x86_64 | Linux-amd64) echo "linux-x86_64" ;;
    Linux-aarch64 | Linux-arm64) echo "linux-aarch64" ;;
    Darwin-x86_64) echo "darwin-x86_64" ;;
    Darwin-arm64 | Darwin-aarch64) echo "darwin-aarch64" ;;
    *) die "unsupported platform: ${os} ${arch}" ;;
  esac
}

# The highest CLI release (tag vX.Y.Z). App releases (tauri-v…, apple-v…) share
# the repository, so GitHub's "latest release" is not used.
resolve_version() {
  if [[ -n "${RTIME_VERSION}" ]]; then
    echo "${RTIME_VERSION}"
    return
  fi

  local response release_tag
  response="$(curl --fail --show-error --silent \
    --header "Accept: application/vnd.github+json" \
    "https://api.github.com/repos/${RTIME_GITHUB_REPO}/releases?per_page=100")"

  release_tag="$(printf '%s' "${response}" \
    | grep -o '"tag_name"[[:space:]]*:[[:space:]]*"v[0-9]*\.[0-9]*\.[0-9]*"' \
    | sed 's/.*"v\([0-9.]*\)"$/\1/' \
    | sort -t . -k 1,1n -k 2,2n -k 3,3n \
    | tail -n 1 \
    | sed 's/^/v/')" || true

  [[ -n "${release_tag}" ]] || die "could not determine latest release; set RTIME_VERSION explicitly"
  echo "${release_tag}"
}

main() {
  if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
    usage
    exit 0
  fi

  need_cmd curl
  need_cmd uname
  need_cmd chmod
  need_cmd mkdir

  local platform version asset_name download_url tmpdir
  platform="$(detect_platform)"
  version="$(resolve_version)"
  asset_name="rtime-${platform}"
  download_url="https://github.com/${RTIME_GITHUB_REPO}/releases/download/${version}/${asset_name}"

  tmpdir="$(mktemp -d)"
  trap 'rm -rf "${tmpdir}"' EXIT

  echo "Installing rtime ${version} (${platform}) to ${RTIME_INSTALL_DIR}"
  curl --fail --show-error --silent --location \
    --output "${tmpdir}/rtime" \
    "${download_url}"
  chmod +x "${tmpdir}/rtime"

  mkdir -p "${RTIME_INSTALL_DIR}"
  mv "${tmpdir}/rtime" "${RTIME_INSTALL_DIR}/rtime"

  if ! echo ":${PATH}:" | grep -q ":${RTIME_INSTALL_DIR}:"; then
    echo
    echo "Add ${RTIME_INSTALL_DIR} to your PATH, for example:"
    echo "  export PATH=\"${RTIME_INSTALL_DIR}:\$PATH\""
  fi

  echo
  "${RTIME_INSTALL_DIR}/rtime" --version 2>/dev/null || "${RTIME_INSTALL_DIR}/rtime" --help >/dev/null
  echo "rtime installed successfully."
}

main "$@"
