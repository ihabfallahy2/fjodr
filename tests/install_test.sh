#!/bin/bash

set -euo pipefail

ROOT=$(CDPATH='' cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
TMP=$(mktemp -d "${TMPDIR:-/tmp}/fjodr-install-test.XXXXXX")
FAKE_BIN=$TMP/bin
HOME_TEST=$TMP/home
RUNTIME=$TMP/runtime
CONFIG=$HOME_TEST/.config

cleanup() {
  rm -rf "$TMP"
}
trap cleanup EXIT

mkdir -p "$FAKE_BIN" "$HOME_TEST" "$RUNTIME" "$CONFIG"

cat >"$FAKE_BIN/cargo" <<'EOF'
#!/bin/bash
set -euo pipefail
mkdir -p "$FJODR_TEST_REPO/target/release"
cat >"$FJODR_TEST_REPO/target/release/fjodr" <<'BIN'
#!/bin/bash
set -euo pipefail
case "${1:-}" in
  shortcut)
    dir=$HOME/.config/hypr
    mkdir -p "$dir"
    printf '%s\n' '-- Written by fjodr. Change it with: fjodr shortcut' 'o.bind("ALT + SPACE", "fjodr", hl.dsp.global("fjodr:toggle"))' >"$dir/fjodr.lua"
    line='pcall(dofile, os.getenv("HOME") .. "/.config/hypr/fjodr.lua")'
    touch "$dir/bindings.lua"
    grep -Fqx "$line" "$dir/bindings.lua" || printf '%s\n' "$line" >>"$dir/bindings.lua"
    ;;
  status|doctor)
    exit "${FJODR_TEST_FAIL_STATUS:-0}"
    ;;
  *)
    exit 0
    ;;
esac
BIN
chmod 0755 "$FJODR_TEST_REPO/target/release/fjodr"
EOF
chmod 0755 "$FAKE_BIN/cargo"

cat >"$FAKE_BIN/systemctl" <<'EOF'
#!/bin/bash
set -euo pipefail
if [[ " $* " == *" restart fjodr.service "* ]] && [[ ${FJODR_TEST_FAIL_RESTART:-0} == 1 ]]; then
  exit 42
fi
exit 0
EOF
chmod 0755 "$FAKE_BIN/systemctl"

cat >"$FAKE_BIN/omarchy" <<'EOF'
#!/bin/bash
echo "$*" >>"$FJODR_TEST_CALLS"
EOF
chmod 0755 "$FAKE_BIN/omarchy"

cat >"$FAKE_BIN/omarchy-shell" <<'EOF'
#!/bin/bash
exit 0
EOF
chmod 0755 "$FAKE_BIN/omarchy-shell"

cat >"$FAKE_BIN/hyprctl" <<'EOF'
#!/bin/bash
exit 0
EOF
chmod 0755 "$FAKE_BIN/hyprctl"

export PATH="$FAKE_BIN:$PATH"
export HOME=$HOME_TEST
export XDG_RUNTIME_DIR=$RUNTIME
export FJODR_TEST_REPO=$ROOT
export FJODR_TEST_CALLS=$TMP/calls

TARGET_BINARY=$ROOT/target/release/fjodr
TARGET_BACKUP=$TMP/real-fjodr
TARGET_EXISTED=0
if [[ -e $TARGET_BINARY ]]; then
  mv "$TARGET_BINARY" "$TARGET_BACKUP"
  TARGET_EXISTED=1
fi

cleanup_target() {
  rm -f "$TARGET_BINARY"
  if ((TARGET_EXISTED)); then
    mv "$TARGET_BACKUP" "$TARGET_BINARY"
  fi
}
trap 'cleanup_target; cleanup' EXIT

# The user's own bindings live in a linked dotfile and must survive everything below.
mkdir -p "$CONFIG/hypr" "$TMP/dotfiles"
printf '%s\n' '-- mine' 'o.bind("SUPER + F1", "mine", "true")' >"$TMP/dotfiles/bindings.lua"
ln -s "$TMP/dotfiles/bindings.lua" "$CONFIG/hypr/bindings.lua"
cp "$TMP/dotfiles/bindings.lua" "$TMP/bindings.expected"
bindings_untouched() {
  test -L "$CONFIG/hypr/bindings.lua"
  cmp "$TMP/bindings.expected" "$TMP/dotfiles/bindings.lua"
}

# A developer's relative links must survive a failed installation.
mkdir -p "$CONFIG/omarchy/plugins" "$CONFIG/systemd/user" "$CONFIG/dev/plugin"
touch "$CONFIG/dev/fjodr.service" "$CONFIG/dev/plugin/manifest.json"
ln -s ../../dev/plugin "$CONFIG/omarchy/plugins/asirem.fjodr"
ln -s ../../dev/fjodr.service "$CONFIG/systemd/user/fjodr.service"

export FJODR_TEST_FAIL_STATUS=1
if "$ROOT/install.sh" >/dev/null 2>&1; then
  echo "install_test.sh: expected a failure when the service does not answer" >&2
  exit 1
fi
unset FJODR_TEST_FAIL_STATUS
bindings_untouched
test ! -e "$HOME_TEST/.local/bin/fjodr"
test ! -e "$CONFIG/hypr/fjodr.lua"
test "$(readlink "$CONFIG/omarchy/plugins/asirem.fjodr")" = ../../dev/plugin
test "$(readlink "$CONFIG/systemd/user/fjodr.service")" = ../../dev/fjodr.service
test -f "$CONFIG/dev/plugin/manifest.json"

"$ROOT/install.sh"

test -x "$HOME_TEST/.local/bin/fjodr"
test -f "$HOME_TEST/.config/systemd/user/fjodr.service"
test -f "$CONFIG/omarchy/plugins/asirem.fjodr/manifest.json"
test ! -e "$CONFIG/omarchy/plugins/asirem.fjodr/tests"
test -f "$CONFIG/hypr/fjodr.lua"
grep -Fq 'pcall(dofile, os.getenv("HOME") .. "/.config/hypr/fjodr.lua")' "$CONFIG/hypr/bindings.lua"

"$ROOT/install.sh"
test -x "$HOME_TEST/.local/bin/fjodr"

before_binary=$(sha256sum "$HOME_TEST/.local/bin/fjodr" | cut -d' ' -f1)
before_unit=$(sha256sum "$HOME_TEST/.config/systemd/user/fjodr.service" | cut -d' ' -f1)
before_plugin=$(sha256sum "$CONFIG/omarchy/plugins/asirem.fjodr/manifest.json" | cut -d' ' -f1)

grep -Fqx 'restart shell' "$FJODR_TEST_CALLS"
: >"$FJODR_TEST_CALLS"
export FJODR_TEST_FAIL_RESTART=1
if "$ROOT/install.sh" >/dev/null 2>&1; then
  echo "install_test.sh: expected the injected restart failure" >&2
  exit 1
fi
unset FJODR_TEST_FAIL_RESTART
# A failed update must not load the new bar.
if grep -Fq 'restart shell' "$FJODR_TEST_CALLS"; then exit 1; fi

test "$before_binary" = "$(sha256sum "$HOME_TEST/.local/bin/fjodr" | cut -d' ' -f1)"
test "$before_unit" = "$(sha256sum "$HOME_TEST/.config/systemd/user/fjodr.service" | cut -d' ' -f1)"
test "$before_plugin" = "$(sha256sum "$CONFIG/omarchy/plugins/asirem.fjodr/manifest.json" | cut -d' ' -f1)"

"$ROOT/uninstall.sh"

test ! -e "$HOME_TEST/.local/bin/fjodr"
test ! -e "$HOME_TEST/.config/systemd/user/fjodr.service"
test ! -e "$CONFIG/omarchy/plugins/asirem.fjodr"
test ! -e "$CONFIG/hypr/fjodr.lua"
bindings_untouched

# A shortcut file the user wrote is not ours to delete.
printf '%s\n' '-- my own' >"$CONFIG/hypr/fjodr.lua"
"$ROOT/uninstall.sh"
grep -Fqx -- '-- my own' "$CONFIG/hypr/fjodr.lua"
bindings_untouched

echo "All fjodr install tests passed."
