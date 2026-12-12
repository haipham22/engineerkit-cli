#!/bin/sh
# Install prebuilt `ek` binary from GitHub Releases into ~/.local/bin/ek.
set -eu

REPO="${EK_RELEASE_REPO_URL:-https://github.com/haipham22/engineerkit-cli}"
TAG="${EK_RELEASE_TAG:-latest}"
DEST_DIR="${EK_INSTALL_DIR:-$HOME/.local/bin}"

while [ $# -gt 0 ]; do
  case "$1" in
    --repo-url) REPO="$2"; shift 2 ;;
    --tag) TAG="$2"; shift 2 ;;
    --dest) DEST_DIR="$2"; shift 2 ;;
    *) echo "Usage: $0 [--repo-url <url>] [--tag <vX.Y.Z|latest>] [--dest <dir>]" >&2; exit 2 ;;
  esac
done

OS_NAME="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH_NAME="$(uname -m)"
[ "$OS_NAME" = "linux" ] && [ "$ARCH_NAME" = "arm64" ] && ARCH_NAME="aarch64"
[ "$OS_NAME" = "darwin" ] && [ "$ARCH_NAME" = "aarch64" ] && ARCH_NAME="arm64"
ASSET="ek-${OS_NAME}-${ARCH_NAME}"

if [ "$TAG" = "latest" ]; then
  BASE_DL="${REPO%/}/releases/latest/download"
else
  BASE_DL="${REPO%/}/releases/download/v${TAG#v}"
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

curl -fsSL "${BASE_DL}/${ASSET}" -o "${TMP_DIR}/${ASSET}"
curl -fsSL "${BASE_DL}/SHA256SUMS.txt" -o "${TMP_DIR}/SHA256SUMS.txt"

EXPECTED="$(awk -v a="$ASSET" '$2 == a || $2 == ("*" a) { print $1; exit }' "${TMP_DIR}/SHA256SUMS.txt")"
if [ -z "$EXPECTED" ]; then
  echo "error: $ASSET not found in SHA256SUMS.txt" >&2
  exit 1
fi
if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL="$(sha256sum "${TMP_DIR}/${ASSET}" | awk '{print $1}')"
else
  ACTUAL="$(shasum -a 256 "${TMP_DIR}/${ASSET}" | awk '{print $1}')"
fi
if [ "$EXPECTED" != "$ACTUAL" ]; then
  echo "error: SHA256 mismatch for $ASSET ($ACTUAL != $EXPECTED)" >&2
  exit 1
fi

chmod +x "${TMP_DIR}/${ASSET}"
if [ "$OS_NAME" = "darwin" ] && command -v codesign >/dev/null 2>&1; then
  codesign -s - -f "${TMP_DIR}/${ASSET}" >/dev/null 2>&1 || true
fi

mkdir -p "$DEST_DIR"
cp "${TMP_DIR}/${ASSET}" "${DEST_DIR}/ek"
"${DEST_DIR}/ek" --version
