#!/usr/bin/env sh
set -eu

REPO="sharriffajar/rustren"
IS_TERMUX=0
if [ -n "${PREFIX:-}" ] && [ -d "${PREFIX}/bin" ] && echo "${PREFIX}" | grep -q "com.termux"; then
  IS_TERMUX=1
fi
if [ "$IS_TERMUX" = "1" ]; then
  INSTALL_DIR="${RUSTREN_INSTALL_DIR:-$PREFIX/bin}"
else
  INSTALL_DIR="${RUSTREN_INSTALL_DIR:-$HOME/.local/bin}"
fi

OS="$(uname -s)"
ARCH="$(uname -m)"

case "${OS}_${ARCH}" in
  Linux_x86_64)
    ASSET="rustren-linux-x86_64.tar.gz"
    ;;
  Linux_aarch64|Linux_arm64)
    if [ "$IS_TERMUX" = "1" ] || [ "$(uname -o 2>/dev/null || true)" = "Android" ]; then
      ASSET="rustren-android-aarch64.tar.gz"
    else
      ASSET="rustren-linux-aarch64.tar.gz"
    fi
    ;;
  Darwin_arm64|Darwin_aarch64)
    ASSET="rustren-macos-aarch64.tar.gz"
    ;;
  *)
    echo "Prebuilt binary not available for ${OS}/${ARCH}." >&2
    echo "Install from crates.io instead: cargo install rustren" >&2
    exit 1
    ;;
esac

resolve_tag() {
  if [ -n "${RUSTREN_VERSION:-}" ]; then
    case "$RUSTREN_VERSION" in
      v*) echo "$RUSTREN_VERSION" ;;
      *) echo "v${RUSTREN_VERSION}" ;;
    esac
    return 0
  fi
  EFFECTIVE_URL="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest")"
  RESOLVED="${EFFECTIVE_URL##*/}"
  if [ -z "$RESOLVED" ] || [ "$RESOLVED" = "latest" ] || [ "$RESOLVED" = "releases" ]; then
    echo "Failed to resolve latest release tag from GitHub." >&2
    exit 1
  fi
  echo "$RESOLVED"
}

verify_sha256() {
  FILE_PATH="$1"
  ASSET_NAME="$2"
  SUMS_FILE="$3"
  EXPECTED="$(awk -v name="$ASSET_NAME" '$2 == name || $2 == ("*" name) { print $1; exit }' "$SUMS_FILE")"
  if [ -z "$EXPECTED" ]; then
    echo "Checksum entry not found for ${ASSET_NAME} in SHA256SUMS.txt." >&2
    return 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    ACTUAL="$(sha256sum "$FILE_PATH" | awk '{ print $1 }')"
  elif command -v shasum >/dev/null 2>&1; then
    ACTUAL="$(shasum -a 256 "$FILE_PATH" | awk '{ print $1 }')"
  else
    echo "Warning: sha256sum/shasum not found; skipping checksum verification." >&2
    return 0
  fi
  if [ "$ACTUAL" != "$EXPECTED" ]; then
    echo "SHA-256 verification failed for ${ASSET_NAME}!" >&2
    echo "  expected: ${EXPECTED}" >&2
    echo "  actual:   ${ACTUAL}" >&2
    return 1
  fi
}

TAG="$(resolve_tag)"
RELEASE_BASE="https://github.com/${REPO}/releases/download/${TAG}"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Downloading ${ASSET} (${TAG})..."
curl -fsSL "${RELEASE_BASE}/${ASSET}" -o "${TMP_DIR}/${ASSET}"

SUMS_FILE="${TMP_DIR}/SHA256SUMS.txt"
HAS_SUMS=0
if curl -fsSL "${RELEASE_BASE}/SHA256SUMS.txt" -o "$SUMS_FILE" 2>/dev/null; then
  HAS_SUMS=1
  verify_sha256 "${TMP_DIR}/${ASSET}" "$ASSET" "$SUMS_FILE"
  echo "Verified SHA-256 checksum for ${ASSET}"
fi

mkdir -p "$INSTALL_DIR"
tar -xzf "${TMP_DIR}/${ASSET}" -C "$TMP_DIR"
install -m 755 "${TMP_DIR}/rustren" "${INSTALL_DIR}/rustren"

echo "Installed rustren ${TAG} to ${INSTALL_DIR}/rustren"

# Install release-pinned agent skills for Claude Code / AI coding agents (disable with RUSTREN_NO_SKILLS=1)
if [ "${RUSTREN_NO_SKILLS:-0}" != "1" ]; then
  SKILL_DIR="${HOME}/.claude/skills/rustren"
  RUNTIME_ASSET="rustren-runtime.tar.gz"
  RUNTIME_DIR="${TMP_DIR}/runtime"
  SKILLS_FROM_BUNDLE=0

  if curl -fsSL "${RELEASE_BASE}/${RUNTIME_ASSET}" -o "${TMP_DIR}/${RUNTIME_ASSET}" 2>/dev/null; then
    if [ "$HAS_SUMS" != "1" ] || verify_sha256 "${TMP_DIR}/${RUNTIME_ASSET}" "$RUNTIME_ASSET" "$SUMS_FILE"; then
      mkdir -p "$RUNTIME_DIR" "$SKILL_DIR"
      if tar -xzf "${TMP_DIR}/${RUNTIME_ASSET}" -C "$RUNTIME_DIR" 2>/dev/null && [ -f "${RUNTIME_DIR}/SKILL.md" ]; then
        cp "${RUNTIME_DIR}/SKILL.md" "${SKILL_DIR}/SKILL.md"
        [ -f "${RUNTIME_DIR}/REFERENCE.md" ] && cp "${RUNTIME_DIR}/REFERENCE.md" "${SKILL_DIR}/REFERENCE.md"
        MANIFEST_SRC="${RUNTIME_DIR}/skills/manifest.json"
        GENRES=""
        if [ -f "$MANIFEST_SRC" ]; then
          cp "$MANIFEST_SRC" "${SKILL_DIR}/manifest.json" 2>/dev/null || true
          GENRES="$(sed -n 's/.*"path"[[:space:]]*:[[:space:]]*"skills\/\([^/"]*\)\/SKILL\.md".*/\1/p' "$MANIFEST_SRC" | tr '\n' ' ')"
        fi
        if [ -z "${GENRES:-}" ]; then
          GENRES="lyric-video"
        fi
        INSTALLED_GENRES=""
        INSTALLED_COUNT=0
        for GENRE in $GENRES; do
          SRC_SKILL="${RUNTIME_DIR}/skills/${GENRE}/SKILL.md"
          if [ -f "$SRC_SKILL" ]; then
            mkdir -p "${SKILL_DIR}/skills/${GENRE}" "${HOME}/.claude/skills/${GENRE}" 2>/dev/null || true
            cp "$SRC_SKILL" "${SKILL_DIR}/skills/${GENRE}/SKILL.md" 2>/dev/null || true
            cp "$SRC_SKILL" "${HOME}/.claude/skills/${GENRE}/SKILL.md" 2>/dev/null || true
            INSTALLED_COUNT=$((INSTALLED_COUNT + 1))
            if [ -z "$INSTALLED_GENRES" ]; then
              INSTALLED_GENRES="$GENRE"
            else
              INSTALLED_GENRES="${INSTALLED_GENRES}, ${GENRE}"
            fi
          fi
        done
        SKILLS_FROM_BUNDLE=1
        echo "Installed verified agent skills (${TAG}) to ${SKILL_DIR} (+ ${INSTALLED_COUNT} genre skills: ${INSTALLED_GENRES})"
      fi
    fi
  fi

  # Fallback: fetch directly from the pinned release tag (never unpinned branch)
  if [ "$SKILLS_FROM_BUNDLE" != "1" ]; then
    RAW_BASE="https://raw.githubusercontent.com/${REPO}/${TAG}"
    SKILL_URL="${RAW_BASE}/SKILL.md"
    if mkdir -p "$SKILL_DIR" 2>/dev/null && curl -fsSL "$SKILL_URL" -o "${SKILL_DIR}/SKILL.md" 2>/dev/null; then
      for DOC in REFERENCE.md; do
        curl -fsSL "${RAW_BASE}/${DOC}" -o "${SKILL_DIR}/${DOC}" 2>/dev/null || true
      done
      echo "Installed agent skill (${TAG}) to ${SKILL_DIR}/SKILL.md (+ REFERENCE.md)"

      MANIFEST_FILE="${TMP_DIR}/skills-manifest.json"
      GENRES=""
      if curl -fsSL "${RAW_BASE}/skills/manifest.json" -o "$MANIFEST_FILE" 2>/dev/null; then
        cp "$MANIFEST_FILE" "${SKILL_DIR}/manifest.json" 2>/dev/null || true
        GENRES="$(sed -n 's/.*"path"[[:space:]]*:[[:space:]]*"skills\/\([^/"]*\)\/SKILL\.md".*/\1/p' "$MANIFEST_FILE" | tr '\n' ' ')"
      fi
      if [ -z "${GENRES:-}" ]; then
        GENRES="lyric-video"
      fi

      INSTALLED_GENRES=""
      INSTALLED_COUNT=0
      for GENRE in $GENRES; do
        G_URL="${RAW_BASE}/skills/${GENRE}/SKILL.md"
        if mkdir -p "${SKILL_DIR}/skills/${GENRE}" 2>/dev/null && curl -fsSL "$G_URL" -o "${SKILL_DIR}/skills/${GENRE}/SKILL.md" 2>/dev/null; then
          mkdir -p "${HOME}/.claude/skills/${GENRE}" 2>/dev/null && cp "${SKILL_DIR}/skills/${GENRE}/SKILL.md" "${HOME}/.claude/skills/${GENRE}/SKILL.md" 2>/dev/null || true
          INSTALLED_COUNT=$((INSTALLED_COUNT + 1))
          if [ -z "$INSTALLED_GENRES" ]; then
            INSTALLED_GENRES="$GENRE"
          else
            INSTALLED_GENRES="${INSTALLED_GENRES}, ${GENRE}"
          fi
        fi
      done
      if [ "$INSTALLED_COUNT" -gt 0 ]; then
        echo "Installed ${INSTALLED_COUNT} genre skills (${INSTALLED_GENRES})"
      fi
    fi
  fi
fi

case ":$PATH:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    echo ""
    echo "Add ${INSTALL_DIR} to your PATH:"
    echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac

if ! command -v ffmpeg >/dev/null 2>&1; then
  echo ""
  echo "Note: ffmpeg was not found in PATH (required for MP4 encoding)."
  if [ "$IS_TERMUX" = "1" ]; then
    echo "  pkg install ffmpeg"
  elif [ "$OS" = "Darwin" ]; then
    echo "  brew install ffmpeg"
  else
    echo "  sudo apt-get install -y ffmpeg   # or your distro package manager"
  fi
fi

"${INSTALL_DIR}/rustren" --version || true
