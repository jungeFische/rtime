#!/usr/bin/env bash
# Install rtime from the GitLab Generic Package Registry.
#
# Usage:
#   RTIME_GITLAB_PROJECT=your-group/rtime bash scripts/install.sh
#
# One-liner (replace host/project as needed):
#   curl -fsSL "https://gitlab.example.com/your-group/rtime/-/raw/main/scripts/install.sh" \
#     | RTIME_GITLAB_PROJECT=your-group/rtime bash
set -euo pipefail

RTIME_GITLAB_HOST="${RTIME_GITLAB_HOST:-gitlab.com}"
RTIME_GITLAB_PROJECT="${RTIME_GITLAB_PROJECT:-}"
RTIME_VERSION="${RTIME_VERSION:-}"
RTIME_INSTALL_DIR="${RTIME_INSTALL_DIR:-${HOME}/.local/bin}"
RTIME_GITLAB_TOKEN="${RTIME_GITLAB_TOKEN:-}"

usage() {
  cat <<'EOF'
Install rtime from a GitLab project's Generic Package Registry.

Required environment variables:
  RTIME_GITLAB_PROJECT   GitLab project path (e.g. "your-group/rtime")
                         or numeric project ID.

Optional environment variables:
  RTIME_GITLAB_HOST      GitLab hostname (default: gitlab.com)
  RTIME_VERSION          Release tag to install (default: latest release)
  RTIME_INSTALL_DIR      Install directory (default: ~/.local/bin)
  RTIME_GITLAB_TOKEN     Personal/group access token for private projects

Examples:
  RTIME_GITLAB_PROJECT=your-group/rtime bash scripts/install.sh
  RTIME_GITLAB_PROJECT=your-group/rtime RTIME_VERSION=v0.1.0 bash scripts/install.sh
EOF
}

die() {
  echo "error: $*" >&2
  exit 1
}

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || die "missing required command: $1"
}

urlencode() {
  local value="$1"
  local length="${#value}"
  local i char
  for ((i = 0; i < length; i++)); do
    char="${value:i:1}"
    case "$char" in
      [a-zA-Z0-9.~_-]) printf '%s' "$char" ;;
      *) printf '%%%02X' "'$char" ;;
    esac
  done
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

api_get() {
  local url="$1"
  if [[ -n "${RTIME_GITLAB_TOKEN}" ]]; then
    curl --fail --show-error --silent \
      --header "PRIVATE-TOKEN: ${RTIME_GITLAB_TOKEN}" \
      "$url"
  else
    curl --fail --show-error --silent "$url"
  fi
}

api_download() {
  local url="$1" dest="$2"
  if [[ -n "${RTIME_GITLAB_TOKEN}" ]]; then
    curl --fail --show-error --silent --location \
      --header "PRIVATE-TOKEN: ${RTIME_GITLAB_TOKEN}" \
      --output "$dest" \
      "$url"
  else
    curl --fail --show-error --silent --location \
      --output "$dest" \
      "$url"
  fi
}

resolve_project_ref() {
  if [[ "${RTIME_GITLAB_PROJECT}" =~ ^[0-9]+$ ]]; then
    echo "${RTIME_GITLAB_PROJECT}"
  else
    urlencode "${RTIME_GITLAB_PROJECT}"
  fi
}

resolve_version() {
  if [[ -n "${RTIME_VERSION}" ]]; then
    echo "${RTIME_VERSION}"
    return
  fi

  local project_ref response release_tag
  project_ref="$(resolve_project_ref)"
  response="$(api_get "https://${RTIME_GITLAB_HOST}/api/v4/projects/${project_ref}/releases/permalink/latest")"

  if command -v python3 >/dev/null 2>&1; then
    release_tag="$(printf '%s' "${response}" | python3 -c 'import json, sys; print(json.load(sys.stdin)["tag_name"])')"
  else
    release_tag="$(printf '%s' "${response}" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
  fi

  [[ -n "${release_tag}" ]] || die "could not determine latest release; set RTIME_VERSION explicitly"
  echo "${release_tag}"
}

main() {
  if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
    usage
    exit 0
  fi

  [[ -n "${RTIME_GITLAB_PROJECT}" ]] || {
    usage
    die "RTIME_GITLAB_PROJECT is required"
  }

  need_cmd curl
  need_cmd uname
  need_cmd chmod
  need_cmd mkdir

  local platform project_ref version asset_name download_url tmpdir
  platform="$(detect_platform)"
  project_ref="$(resolve_project_ref)"
  version="$(resolve_version)"
  asset_name="rtime-${platform}"
  download_url="https://${RTIME_GITLAB_HOST}/api/v4/projects/${project_ref}/packages/generic/rtime/${version}/${asset_name}"

  tmpdir="$(mktemp -d)"
  trap 'rm -rf "${tmpdir}"' EXIT

  echo "Installing rtime ${version} (${platform}) to ${RTIME_INSTALL_DIR}"
  api_download "${download_url}" "${tmpdir}/rtime"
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
