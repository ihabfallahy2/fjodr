#!/bin/bash

set -euo pipefail

PURGE=0

usage() {
  cat <<'EOF'
Usage: ./uninstall.sh [--purge]
EOF
}

while (($#)); do
  case "$1" in
    --purge)
      PURGE=1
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

for tool in systemctl omarchy awk realpath rm mktemp chmod mv head; do
  command -v "$tool" >/dev/null 2>&1 || {
    echo "uninstall.sh: required tool not found: $tool" >&2
    exit 1
  }
done

LOCAL_ROOT=$HOME/.local
CONFIG_ROOT=$HOME/.config
STATE_ROOT=$HOME/.local/state
CACHE_ROOT=$HOME/.cache

BINARY=$LOCAL_ROOT/bin/fjodr
UNIT=$CONFIG_ROOT/systemd/user/fjodr.service
PLUGIN=$CONFIG_ROOT/omarchy/plugins/asirem.fjodr
HYPR=$CONFIG_ROOT/hypr
SHORTCUT=$HYPR/fjodr.lua
BINDINGS=$HYPR/bindings.lua
LINE='pcall(dofile, os.getenv("HOME") .. "/.config/hypr/fjodr.lua")'
MARK='-- Written by fjodr. Change it with: fjodr shortcut'

# Takes our line out of the user's bindings, in place, also when the file is a link.
remove_binding() {
  [[ -f $BINDINGS ]] || return 0
  local file tmp
  file=$(realpath -- "$BINDINGS")
  tmp=$(mktemp "$(dirname -- "$file")/.bindings.XXXXXX")
  awk -v line="$LINE" '$0 != line' "$file" >"$tmp" &&
    chmod --reference="$file" "$tmp" &&
    mv -f "$tmp" "$file"
}

systemctl --user disable fjodr.service >/dev/null 2>&1 || true
systemctl --user stop fjodr.service >/dev/null 2>&1 || true
rm -f "$UNIT"
systemctl --user daemon-reload >/dev/null 2>&1 || true

omarchy plugin disable asirem.fjodr >/dev/null 2>&1 || true
omarchy-shell shell rescanPlugins >/dev/null 2>&1 || true
rm -rf "$PLUGIN"

# A shortcut file without our first line was written by the user: it stays, and so does its line.
if [[ -f $SHORTCUT && $(head -n 1 -- "$SHORTCUT") != "$MARK" ]]; then
  echo "Kept $SHORTCUT: it was not written by fjodr."
else
  rm -f "$SHORTCUT"
  remove_binding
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
