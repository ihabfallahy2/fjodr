#!/bin/bash

set -euo pipefail

PURGE=0
PREFIX=""

usage() {
  cat <<'EOF'
Usage: ./uninstall.sh [--purge] [--prefix DIR]
EOF
}

while (($#)); do
  case "$1" in
    --purge)
      PURGE=1
      ;;
    --prefix)
      [[ $# -ge 2 ]] || { echo "uninstall.sh: --prefix requires a directory" >&2; exit 2; }
      PREFIX=$2
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "uninstall.sh: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
  shift
done

for tool in systemctl omarchy grep sed rm mktemp chmod mv cp; do
  command -v "$tool" >/dev/null 2>&1 || {
    echo "uninstall.sh: required tool not found: $tool" >&2
    exit 1
  }
done

if [[ -n $PREFIX ]]; then
  PREFIX=$(mkdir -p "$PREFIX" && CDPATH= cd -- "$PREFIX" && pwd)
  LOCAL_ROOT=$PREFIX/.local
  CONFIG_ROOT=$PREFIX/.config
  STATE_ROOT=$PREFIX/.local/state
  CACHE_ROOT=$PREFIX/.cache
else
  LOCAL_ROOT=$HOME/.local
  CONFIG_ROOT=$HOME/.config
  STATE_ROOT=$HOME/.local/state
  CACHE_ROOT=$HOME/.cache
fi

BINARY=$LOCAL_ROOT/bin/fjodr
UNIT=$CONFIG_ROOT/systemd/user/fjodr.service
PLUGIN=$CONFIG_ROOT/omarchy/plugins/asirem.fjodr
HYPR=$CONFIG_ROOT/hypr
SHORTCUT=$HYPR/fjodr.lua
BINDINGS=$HYPR/bindings.lua
LINE='pcall(dofile, os.getenv("HOME") .. "/.config/hypr/fjodr.lua")'

systemctl --user disable fjodr.service >/dev/null 2>&1 || true
systemctl --user stop fjodr.service >/dev/null 2>&1 || true
rm -f "$UNIT"
systemctl --user daemon-reload >/dev/null 2>&1 || true

omarchy plugin disable asirem.fjodr >/dev/null 2>&1 || true
omarchy-shell shell rescanPlugins >/dev/null 2>&1 || true
rm -rf "$PLUGIN"

rm -f "$SHORTCUT"
if [[ -f $BINDINGS ]]; then
  tmp=$(mktemp "$(dirname -- "$BINDINGS")/.bindings.XXXXXX")
  sed "\|$LINE|d" "$BINDINGS" >"$tmp"
  chmod --reference="$BINDINGS" "$tmp"
  mv -f "$tmp" "$BINDINGS"
fi

rm -f "$BINARY"

if ((PURGE)); then
  rm -rf "$CONFIG_ROOT/fjodr" "$CACHE_ROOT/fjodr" "$STATE_ROOT/fjodr"
fi

echo "Removed fjodr binary, service, plugin, and shortcut."
if ((PURGE)); then
  echo "Purged configuration, index cache, and history."
else
  echo "Kept configuration and history."
fi
