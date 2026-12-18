#!/usr/bin/env sh
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
MAX_GB="${MAX_TARGET_GB:-16}"

if [ ! -d "$TARGET" ]; then
  exit 0
fi

size_kb() {
  du -sk "$TARGET" | awk '{print $1}'
}

before=$(size_kb)
limit_kb=$((MAX_GB * 1024 * 1024))

if [ "$before" -le "$limit_kb" ]; then
  printf 'target %s: %.2f GiB <= %s GiB; keeping incremental caches\n' \
    "$TARGET" "$(awk -v k="$before" 'BEGIN {print k/1048576}')" "$MAX_GB"
  exit 0
fi

find "$TARGET" -mindepth 2 -maxdepth 2 -type d -name incremental -print | while IFS= read -r dir; do
  rm -rf "$dir"
  printf 'removed %s\n' "$dir"
done

after=$(size_kb)
printf 'target %s: %.2f GiB -> %.2f GiB\n' \
  "$TARGET" \
  "$(awk -v k="$before" 'BEGIN {print k/1048576}')" \
  "$(awk -v k="$after" 'BEGIN {print k/1048576}')"
