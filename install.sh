#!/bin/bash

set -euo pipefail

NO_SHORTCUT=0
DRY_RUN=0
PREFIX=""

usage() {
  cat <<'EOF'
Usage: ./install.sh [--no-shortcut] [--prefix DIR] [--dry-run]
EOF
}

while (($#)); do
  case "$1" in
    --no-shortcut)
      NO_SHORTCUT=1
      ;;
    --prefix)
      [[ $# -ge 2 ]] || { echo "install.sh: --prefix requires a directory" >&2; exit 2; }
      PREFIX=$2
      shift
      ;;
    --dry-run)
      DRY_RUN=1
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "install.sh: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
  shift
done

ROOT=$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)

for tool in cargo systemctl omarchy install cp mv mktemp grep sed sleep; do
  command -v "$tool" >/dev/null 2>&1 || {
    echo "install.sh: required tool not found: $tool" >&2
    exit 1
  }
done

if [[ -n $PREFIX ]]; then
  case $PREFIX in
    /*) ;;
    *) PREFIX=$PWD/$PREFIX ;;
  esac
  PREFIX=$(CDPATH= cd -- "$PREFIX" 2>/dev/null && pwd || printf '%s' "$PREFIX")
  LOCAL_ROOT=$PREFIX/.local
  CONFIG_ROOT=$PREFIX/.config
else
  LOCAL_ROOT=$HOME/.local
  CONFIG_ROOT=$HOME/.config
fi

BINARY=$LOCAL_ROOT/bin/fjodr
UNIT=$CONFIG_ROOT/systemd/user/fjodr.service
PLUGIN=$CONFIG_ROOT/omarchy/plugins/asirem.fjodr
HYPR=$CONFIG_ROOT/hypr
SHORTCUT=$HYPR/fjodr.lua
BINDINGS=$HYPR/bindings.lua
LINE='pcall(dofile, os.getenv("HOME") .. "/.config/hypr/fjodr.lua")'

if ((DRY_RUN)); then
  echo "fjodr dry run"
  echo "  build: cargo build --release --locked"
  echo "  binary: $BINARY"
  echo "  unit: $UNIT"
  echo "  plugin: $PLUGIN"
  if ((NO_SHORTCUT)); then
    echo "  shortcut: unchanged (--no-shortcut)"
  else
    echo "  shortcut: ALT + SPACE, only if not already configured"
  fi
  exit 0
fi

echo "Building fjodr..."
(cd "$ROOT" && cargo build --release --locked)
[[ -x $ROOT/target/release/fjodr ]] || {
  echo "install.sh: cargo did not produce target/release/fjodr" >&2
  exit 1
}

BACKUP=$(mktemp -d "${TMPDIR:-/tmp}/fjodr-install.XXXXXX")
STAGING=$(mktemp -d "${TMPDIR:-/tmp}/fjodr-stage.XXXXXX")
REPLACED=0
ROLLBACK_PLUGIN_ENABLED=0

snapshot_file() {
  local source=$1
  local name=$2
  if [[ -e $source || -L $source ]]; then
    mkdir -p "$BACKUP/$name"
    cp -a "$source" "$BACKUP/$name/"
  fi
}

rollback() {
  set +e
  if ((ROLLBACK_PLUGIN_ENABLED)); then
    omarchy plugin disable asirem.fjodr >/dev/null 2>&1 || true
  fi

  if [[ -e $BACKUP/binary/fjodr ]]; then
    mkdir -p "$(dirname -- "$BINARY")"
    cp -a "$BACKUP/binary/fjodr" "$BINARY"
  else
    rm -f "$BINARY"
  fi

  if [[ -e $BACKUP/unit/fjodr.service ]]; then
    mkdir -p "$(dirname -- "$UNIT")"
    cp -a "$BACKUP/unit/fjodr.service" "$UNIT"
  else
    rm -f "$UNIT"
  fi

  rm -rf "$PLUGIN"
  if [[ -d $BACKUP/plugin/asirem.fjodr ]]; then
    mkdir -p "$(dirname -- "$PLUGIN")"
    cp -a "$BACKUP/plugin/asirem.fjodr" "$PLUGIN"
  fi

  rm -f "$SHORTCUT"
  if [[ -e $BACKUP/shortcut/fjodr.lua ]]; then
    mkdir -p "$(dirname -- "$SHORTCUT")"
    cp -a "$BACKUP/shortcut/fjodr.lua" "$SHORTCUT"
  fi

  rm -f "$BINDINGS"
  if [[ -e $BACKUP/bindings/bindings.lua ]]; then
    mkdir -p "$(dirname -- "$BINDINGS")"
    cp -a "$BACKUP/bindings/bindings.lua" "$BINDINGS"
  fi

  systemctl --user daemon-reload >/dev/null 2>&1 || true
  if [[ -e $UNIT ]]; then
    systemctl --user restart fjodr.service >/dev/null 2>&1 || true
  else
    systemctl --user stop fjodr.service >/dev/null 2>&1 || true
  fi
  rm -rf "$BACKUP" "$STAGING"
  echo "install.sh: installation failed; previous fjodr files restored" >&2
}

trap 'status=$?; if ((REPLACED)); then rollback; fi; rm -rf "$BACKUP" "$STAGING"; exit "$status"' EXIT

mkdir -p "$BACKUP/binary" "$BACKUP/unit" "$BACKUP/plugin" "$BACKUP/shortcut" "$BACKUP/bindings"
if [[ -e $BINARY || -L $BINARY ]]; then cp -a "$BINARY" "$BACKUP/binary/fjodr"; fi
if [[ -e $UNIT || -L $UNIT ]]; then cp -a "$UNIT" "$BACKUP/unit/fjodr.service"; fi
if [[ -d $PLUGIN || -L $PLUGIN ]]; then cp -a "$PLUGIN" "$BACKUP/plugin/asirem.fjodr"; fi
snapshot_file "$SHORTCUT" "shortcut"
snapshot_file "$BINDINGS" "bindings"

REPLACED=1

mkdir -p "$(dirname -- "$BINARY")" "$(dirname -- "$UNIT")" "$(dirname -- "$PLUGIN")"
installed_tmp=$(mktemp "$(dirname -- "$BINARY")/.fjodr.XXXXXX")
install -m 0755 "$ROOT/target/release/fjodr" "$installed_tmp"
mv -f "$installed_tmp" "$BINARY"

unit_tmp=$(mktemp "$(dirname -- "$UNIT")/.fjodr.service.XXXXXX")
install -m 0644 "$ROOT/packaging/fjodr.service" "$unit_tmp"
mv -f "$unit_tmp" "$UNIT"

plugin_stage=$STAGING/plugin
mkdir -p "$plugin_stage"
cp -a "$ROOT/plugin/." "$plugin_stage/"
rm -rf "$plugin_stage/tests"
plugin_tmp=$(mktemp -d "$(dirname -- "$PLUGIN")/.fjodr-plugin.XXXXXX")
cp -a "$plugin_stage/." "$plugin_tmp/"
rm -rf "$PLUGIN"
mv "$plugin_tmp" "$PLUGIN"

echo "Installed binary, systemd unit, and plugin."

omarchy-shell shell rescanPlugins >/dev/null 2>&1 || true
ROLLBACK_PLUGIN_ENABLED=1
omarchy plugin enable asirem.fjodr

systemctl --user daemon-reload
systemctl --user enable fjodr.service >/dev/null
systemctl --user restart fjodr.service

if ((NO_SHORTCUT)); then
  echo "Shortcut unchanged (--no-shortcut)."
else
  shortcut_configured=0
  if [[ -e $SHORTCUT ]]; then shortcut_configured=1; fi
  if [[ -e $BINDINGS ]] && grep -Fqx "$LINE" "$BINDINGS"; then shortcut_configured=1; fi
  if ((shortcut_configured)); then
    echo "Shortcut unchanged: fjodr is already configured."
  elif "$BINARY" shortcut; then
    echo "Shortcut set: ALT + SPACE."
  else
    echo "Shortcut not set: the keys are already in use."
  fi
fi

echo "Waiting for fjodr service..."
socket_ready=0
for _ in {1..50}; do
  if "$BINARY" status >/dev/null 2>&1; then
    socket_ready=1
    break
  fi
  sleep 0.1
done
if ((socket_ready)); then
  echo "Service is ready."
else
  echo "install.sh: fjodr did not answer within 5 seconds" >&2
  exit 1
fi

REPLACED=0
rm -rf "$BACKUP" "$STAGING"
trap - EXIT
echo "fjodr installed for the current user."
