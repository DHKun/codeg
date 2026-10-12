#!/usr/bin/env bash
# Build the native shell as it is used, and put it on this desktop.
#
#   docs/native/tools/install.sh               # build, back up, install
#   docs/native/tools/install.sh --dry-run     # say what would be done
#   docs/native/tools/install.sh --build-only  # build and stop: for trying the
#                                              # build first (`smoke.py --offscreen installed`)
#
# What this is: the one build of the shell that is meant for the data the
# Tauri build has been keeping. It differs from what `build.sh` makes in
# three ways, all on purpose:
#
#   - it keeps account tokens in the desktop's keyring (`--features
#     os-keyring`), where the Tauri build kept them;
#   - it is started on the real data directory (`~/.local/share/app.codeg`)
#     and the real `~/.codeg`, through the launcher written here;
#   - it is known to the desktop: a menu entry, an icon, `codeg://` links.
#
# Before anything is installed the data directory and `~/.codeg` are copied
# whole to `.native-work/backups/`, once per run: the core this was built
# from may move the database to a newer shape than the one that last
# opened it, and an older Codeg could then no longer read it.
#
# Nothing here needs root, and nothing touches a shell's startup files.
# What it writes outside the repository:
#
#   $PREFIX/lib/codeg-native/{codeg-native,codeg-mcp}   (PREFIX is ~/.local unless CODEG_PREFIX names another)
#   $PREFIX/bin/codeg                                   the launcher: what the menu entry and a terminal start
#   ~/.local/share/applications/codeg-native.desktop
#   ~/.local/share/icons/hicolor/<size>/apps/codeg-native.png
#   the desktop's choice of what opens codeg:// links
#
# `uninstall.sh` takes all of it away again and leaves the data alone.
set -euo pipefail

repo="$(cd "$(dirname "$0")/../../.." && pwd)"
export CARGO_HOME="${CODEG_NATIVE_CARGO_HOME:-$repo/.native-work/cargo-home}"

prefix="${CODEG_PREFIX:-$HOME/.local}"
programs="$prefix/lib/codeg-native"
launcher="$prefix/bin/codeg"
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
data_dir="$data_home/app.codeg"
codeg_home="$HOME/.codeg"
applications="$data_home/applications"
icons="$data_home/icons/hicolor"
entry="$applications/codeg-native.desktop"
backups="$repo/.native-work/backups"

dry=0
build_only=0
case "${1:-}" in
    "") ;;
    --dry-run) dry=1 ;;
    --build-only) build_only=1 ;;
    *) echo "install: no such option: $1" >&2; exit 2 ;;
esac
run() {
    if (( dry )); then
        printf 'would run:'; printf ' %q' "$@"; printf '\n'
    else
        "$@"
    fi
}

# Not over a `codeg` that something else put there.
mark="written by docs/native/tools/install.sh"
if [[ -e "$launcher" ]] && ! grep -qF "$mark" "$launcher"; then
    echo "install: $launcher is there already and is not this script's; move it away, or set CODEG_PREFIX" >&2
    exit 1
fi

# Not over a Codeg that is running on this data: neither the Tauri build
# nor this one. Each holds a lock beside the database while it runs.
if [[ -e "$data_dir/codeg.db.lock" ]] && ! flock --nonblock "$data_dir/codeg.db.lock" true 2>/dev/null; then
    echo "install: a Codeg is running on $data_dir; close it first" >&2
    exit 1
fi

echo "== build (release, tokens in the keyring)"
commit="$(git -C "$repo" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)"
if [[ -n "$(git -C "$repo" status --porcelain 2>/dev/null)" ]]; then
    commit="$commit+changes"
fi
# Into a directory of its own: `native/target/release/` is what the tests'
# helpers and the smoke runs start, and those must stay the build that has
# no keyring code in it.
built="$repo/native/target/installed"
run env CODEG_NATIVE_COMMIT="$commit" cargo build --manifest-path "$repo/native/Cargo.toml" --target-dir "$built" --release --features os-keyring --bin codeg-native
run cargo build --manifest-path "$repo/src-tauri/Cargo.toml" --release --no-default-features --features mcp-bin --bin codeg-mcp

if (( build_only )); then
    echo "built: $built/release/codeg-native ($commit); nothing installed"
    exit 0
fi

echo "== back up what is there"
stamp="$(date +%Y%m%d-%H%M%S)"
for kept in "$data_dir" "$codeg_home"; do
    if [[ -d "$kept" ]]; then
        run mkdir -p "$backups/$stamp"
        run cp -a "$kept" "$backups/$stamp/$(basename "$kept")"
        echo "   $kept -> $backups/$stamp/$(basename "$kept")"
    fi
done

echo "== install into $prefix"
run install -d "$programs" "$prefix/bin"
run install -m 755 "$built/release/codeg-native" "$programs/codeg-native"
# Beside the program: that is where the core looks for it.
run install -m 755 "$repo/src-tauri/target/release/codeg-mcp" "$programs/codeg-mcp"
if (( dry )); then
    echo "would write: $launcher"
else
    cat > "$launcher" <<EOF
#!/bin/sh
# $mark
# Codeg's native shell, on the data the Tauri build kept. Run that
# script again rather than editing this.
export CODEG_HOME="\${CODEG_HOME:-$codeg_home}"
export CODEG_NATIVE_LAUNCHER="$launcher"
exec "$programs/codeg-native" --data-dir "$data_dir" "\$@"
EOF
    chmod 755 "$launcher"
fi

echo "== desktop entry, icon, codeg:// links"
for size in 32 64 128 256 512; do
    case "$size" in
        32) source="32x32.png" ;;
        64) source="64x64.png" ;;
        128) source="128x128.png" ;;
        256) source="128x128@2x.png" ;;
        512) source="icon.png" ;;
    esac
    run install -D -m 644 "$repo/src-tauri/icons/$source" "$icons/${size}x${size}/apps/codeg-native.png"
done
# The launcher as an `Exec` line takes it: bare when its path is plain,
# quoted only when it has to be. Quoting is always allowed, but not every
# tool reads it: `xdg-mime query default` takes the quotes for part of the
# name, finds no such program, and passes the entry over.
if [[ "$launcher" =~ ^[A-Za-z0-9_./+@:-]+$ ]]; then
    exec_launcher="$launcher"
else
    exec_launcher="\"$launcher\""
fi
if (( dry )); then
    echo "would write: $entry"
else
    mkdir -p "$applications"
    cat > "$entry" <<EOF
[Desktop Entry]
Type=Application
Name=Codeg
GenericName=Agent workbench
Comment=Coding agents in one window
Exec=$exec_launcher %u
Icon=codeg-native
Terminal=false
Categories=Development;
MimeType=x-scheme-handler/codeg;
StartupWMClass=codeg-native
StartupNotify=true
EOF
fi
run xdg-mime default codeg-native.desktop x-scheme-handler/codeg
run update-desktop-database "$applications" || true
command -v gtk-update-icon-cache >/dev/null && run gtk-update-icon-cache -q -t "$icons" || true
command -v kbuildsycoca6 >/dev/null && run kbuildsycoca6 >/dev/null 2>&1 || true

echo
echo "installed: $launcher"
echo "data:      $data_dir   (and $codeg_home)"
echo "built at:  $commit"
echo "to remove: docs/native/tools/uninstall.sh"
