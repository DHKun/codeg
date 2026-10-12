#!/usr/bin/env bash
# Take away what `install.sh` put on this desktop. The data is left alone:
# the database, `~/.codeg`, the tokens in the keyring, and the backups.
#
#   docs/native/tools/uninstall.sh
#   docs/native/tools/uninstall.sh --dry-run
set -euo pipefail

prefix="${CODEG_PREFIX:-$HOME/.local}"
programs="$prefix/lib/codeg-native"
launcher="$prefix/bin/codeg"
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
config_home="${XDG_CONFIG_HOME:-$HOME/.config}"
applications="$data_home/applications"
icons="$data_home/icons/hicolor"

dry=0
[[ "${1:-}" == "--dry-run" ]] && dry=1
run() {
    if (( dry )); then
        printf 'would run:'; printf ' %q' "$@"; printf '\n'
    else
        "$@"
    fi
}

if pgrep -f "^$programs/codeg-native( |$)" >/dev/null 2>&1; then
    echo "uninstall: Codeg is running from $programs; close it first" >&2
    exit 1
fi

# Only the files install.sh names, and its directory only when that leaves
# it empty. The launcher only when it is the one install.sh wrote.
for installed in "$programs/codeg-native" "$programs/codeg-mcp"; do
    [[ -e "$installed" ]] && run rm -f -- "$installed"
done
[[ -d "$programs" ]] && run rmdir --ignore-fail-on-non-empty -- "$programs"
if [[ -e "$launcher" ]]; then
    if grep -qF "written by docs/native/tools/install.sh" "$launcher"; then
        run rm -f -- "$launcher"
    else
        echo "uninstall: $launcher is not install.sh's; left where it is" >&2
    fi
fi
[[ -e "$applications/codeg-native.desktop" ]] && run rm -f -- "$applications/codeg-native.desktop"
# What starts it at login, when that was switched on in its settings.
[[ -e "$config_home/autostart/codeg-native.desktop" ]] && run rm -f -- "$config_home/autostart/codeg-native.desktop"
for size in 32 64 128 256 512; do
    icon="$icons/${size}x${size}/apps/codeg-native.png"
    [[ -e "$icon" ]] && run rm -f -- "$icon"
done
# codeg:// links go back to what opened them before, where that is still there.
[[ -e "$applications/codeg-handler.desktop" ]] && run xdg-mime default codeg-handler.desktop x-scheme-handler/codeg
run update-desktop-database "$applications" || true
command -v gtk-update-icon-cache >/dev/null && run gtk-update-icon-cache -q -t "$icons" || true
command -v kbuildsycoca6 >/dev/null && run kbuildsycoca6 >/dev/null 2>&1 || true

echo "removed. The data is where it was; codeg:// links have nothing to open them until another Codeg is installed."
