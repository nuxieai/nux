#!/usr/bin/env sh
# Install the prebuilt `nux` CLI binary from GitHub Releases (nuxieai/nux).
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/nuxieai/nux/main/install.sh | sh
#   NUX_VERSION=0.12.0 NUX_INSTALL_DIR=$HOME/.local/bin sh install.sh

set -eu

REPO="${NUX_REPO:-nuxieai/nux}"
INSTALL_DIR="${NUX_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${NUX_VERSION:-}"

need_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    printf 'error: required command not found: %s\n' "$1" >&2
    exit 1
  fi
}

need_cmd curl
need_cmd tar
need_cmd mktemp

detect_target() {
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os" in
    Darwin) os_part="apple-darwin" ;;
    Linux)  os_part="unknown-linux-gnu" ;;
    *)
      printf 'error: unsupported OS: %s (build from source with `cargo install --git https://github.com/%s nux-cli`)\n' "$os" "$REPO" >&2
      exit 1
      ;;
  esac
  case "$arch" in
    arm64|aarch64) arch_part="aarch64" ;;
    x86_64|amd64)  arch_part="x86_64" ;;
    *)
      printf 'error: unsupported architecture: %s\n' "$arch" >&2
      exit 1
      ;;
  esac
  printf '%s-%s' "$arch_part" "$os_part"
}

resolve_latest_version() {
  # Query GitHub API for the latest `nux-cli-v*` release tag.
  api_url="https://api.github.com/repos/${REPO}/releases?per_page=20"
  tag="$(curl -fsSL "$api_url" \
    | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\(nux-cli-v[^"]*\)".*/\1/p' \
    | head -n 1)"
  if [ -z "$tag" ]; then
    printf 'error: could not find a nux-cli release on https://github.com/%s/releases\n' "$REPO" >&2
    printf 'hint: set NUX_VERSION=<version> or install from source via:\n' >&2
    printf '  cargo install --git https://github.com/%s nux-cli\n' "$REPO" >&2
    exit 1
  fi
  printf '%s' "${tag#nux-cli-v}"
}

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    printf 'error: neither sha256sum nor shasum found to verify download integrity\n' >&2
    exit 1
  fi
}

TARGET="$(detect_target)"
if [ -z "$VERSION" ]; then
  VERSION="$(resolve_latest_version)"
fi
VERSION="${VERSION#nux-cli-v}"
VERSION="${VERSION#v}"
TAG="nux-cli-v${VERSION}"
ARCHIVE="nux-v${VERSION}-${TARGET}.tar.gz"
BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"

TMPDIR_WORK="$(mktemp -d)"
trap 'rm -rf "$TMPDIR_WORK"' EXIT INT TERM

printf 'Downloading %s (%s)...\n' "$ARCHIVE" "$TAG"
curl -fsSL "${BASE_URL}/${ARCHIVE}" -o "${TMPDIR_WORK}/${ARCHIVE}"
curl -fsSL "${BASE_URL}/SHA256SUMS.txt" -o "${TMPDIR_WORK}/SHA256SUMS.txt"

EXPECTED_SHA="$(awk -v file="$ARCHIVE" '$2 == file { print $1; exit }' "${TMPDIR_WORK}/SHA256SUMS.txt")"
if [ -z "$EXPECTED_SHA" ]; then
  printf 'error: %s not listed in SHA256SUMS.txt for %s\n' "$ARCHIVE" "$TAG" >&2
  exit 1
fi
ACTUAL_SHA="$(sha256_file "${TMPDIR_WORK}/${ARCHIVE}")"
if [ "$ACTUAL_SHA" != "$EXPECTED_SHA" ]; then
  printf 'error: SHA-256 mismatch for %s\n  expected: %s\n  actual:   %s\n' "$ARCHIVE" "$EXPECTED_SHA" "$ACTUAL_SHA" >&2
  exit 1
fi

tar -xzf "${TMPDIR_WORK}/${ARCHIVE}" -C "$TMPDIR_WORK"
BIN_SRC="${TMPDIR_WORK}/nux-v${VERSION}-${TARGET}/nux"
if [ ! -f "$BIN_SRC" ]; then
  printf 'error: extracted archive missing expected binary %s\n' "$BIN_SRC" >&2
  exit 1
fi

mkdir -p "$INSTALL_DIR"
install -m 0755 "$BIN_SRC" "${INSTALL_DIR}/nux"

printf 'Installed nux %s to %s/nux (sha256 verified).\n' "$VERSION" "$INSTALL_DIR"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    printf 'Add %s to your PATH:\n  export PATH="%s:$PATH"\n' "$INSTALL_DIR" "$INSTALL_DIR"
    ;;
esac
