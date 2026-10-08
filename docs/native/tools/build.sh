#!/usr/bin/env bash
# Build the native shell for running: the program itself, and beside it the
# companion (`codeg-mcp`) that the core hands to agents as an MCP server.
#
#   docs/native/tools/build.sh            # release
#   docs/native/tools/build.sh --debug
#
# The companion is another binary of the core's package (`src-tauri/`),
# built with its own feature. The core looks for it next to the running
# program, so it is copied there; without it agents get no companion tools
# (asking the user, handing work to another agent).
set -euo pipefail

repo="$(cd "$(dirname "$0")/../../.." && pwd)"
# Always the project's own cargo home, on /data, whatever the shell has set:
# a login shell usually names ~/.cargo, and the build would then fetch its
# few hundred crates into the home directory and build everything again.
# Set CODEG_NATIVE_CARGO_HOME to move it (the same switch check-core.sh has).
export CARGO_HOME="${CODEG_NATIVE_CARGO_HOME:-$repo/.native-work/cargo-home}"

profile=release
flag=--release
if [[ "${1:-}" == "--debug" ]]; then
    profile=debug
    flag=
fi

(cd "$repo/native" && cargo build $flag --bin codeg-native --example fake_agent_setup)
(cd "$repo/src-tauri" && cargo build $flag --no-default-features --features mcp-bin --bin codeg-mcp)
install -m 755 "$repo/src-tauri/target/$profile/codeg-mcp" "$repo/native/target/$profile/codeg-mcp"

echo "built: $repo/native/target/$profile/codeg-native"
echo "       $repo/native/target/$profile/codeg-mcp"
