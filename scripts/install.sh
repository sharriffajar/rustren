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

URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Downloading ${ASSET} from latest release..."
curl -fsSL "$URL" -o "${TMP_DIR}/${ASSET}"

mkdir -p "$INSTALL_DIR"
tar -xzf "${TMP_DIR}/${ASSET}" -C "$TMP_DIR"
install -m 755 "${TMP_DIR}/rustren" "${INSTALL_DIR}/rustren"

echo "Installed rustren to ${INSTALL_DIR}/rustren"

# Install companion 3D runtime (render_three.mjs, preview_three.mjs, three-kit, starter-mocap) if published in release
SHARE_DIR="${RUSTREN_SHARE_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/rustren}"
RUNTIME_URL="https://github.com/${REPO}/releases/latest/download/rustren-runtime.tar.gz"
if curl -fsSL "$RUNTIME_URL" -o "${TMP_DIR}/rustren-runtime.tar.gz" 2>/dev/null; then
  mkdir -p "$SHARE_DIR"
  tar -xzf "${TMP_DIR}/rustren-runtime.tar.gz" -C "$SHARE_DIR"
  echo "Installed companion runtime to ${SHARE_DIR}"
fi

# Install agent skills for Claude Code / AI coding agents (disable with RUSTREN_NO_SKILLS=1)
if [ "${RUSTREN_NO_SKILLS:-0}" != "1" ]; then
  SKILL_DIR="${HOME}/.claude/skills/rustren"
  RAW_BASE="https://raw.githubusercontent.com/${REPO}/main"
  SKILL_URL="${RAW_BASE}/SKILL.md"
  if mkdir -p "$SKILL_DIR" 2>/dev/null && curl -fsSL "$SKILL_URL" -o "${SKILL_DIR}/SKILL.md" 2>/dev/null; then
    for DOC in REFERENCE.md HTML.md; do
      curl -fsSL "${RAW_BASE}/${DOC}" -o "${SKILL_DIR}/${DOC}" 2>/dev/null || true
    done
    echo "Installed agent skill to ${SKILL_DIR}/SKILL.md (+ REFERENCE.md, HTML.md)"

    MANIFEST_FILE="${TMP_DIR}/skills-manifest.json"
    GENRES=""
    if curl -fsSL "${RAW_BASE}/skills/manifest.json" -o "$MANIFEST_FILE" 2>/dev/null; then
      cp "$MANIFEST_FILE" "${SKILL_DIR}/manifest.json" 2>/dev/null || true
      GENRES="$(sed -n 's/.*"path"[[:space:]]*:[[:space:]]*"skills\/\([^/"]*\)\/SKILL\.md".*/\1/p' "$MANIFEST_FILE" | tr '\n' ' ')"
    fi
    if [ -z "${GENRES:-}" ]; then
      GENRES="caption-clips dark-story editorial-data living-diorama lyric-video product-showcase reanimate retro-print simple-motion sketch-explainer stick-figure three-3d"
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
    echo "Installed ${INSTALLED_COUNT} genre skills (${INSTALLED_GENRES})"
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
