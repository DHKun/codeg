#!/usr/bin/env bash
# The checks the native rewrite has to keep green: the core built without
# Tauri, the upstream desktop build (--desktop), and the native shell
# itself (--native).
#
#   docs/native/tools/check-core.sh              # the Tauri-free core steps
#   docs/native/tools/check-core.sh --desktop    # the upstream desktop steps
#   docs/native/tools/check-core.sh --native     # the native shell's steps
#   docs/native/tools/check-core.sh --all        # everything
#   docs/native/tools/check-core.sh server-test  # one step by name
#
# Logs land in .native-work/raw/check-core/ (ignored). Exits non-zero if any
# step failed. The cargo registry is kept under /data rather than ~/.cargo;
# set CODEG_NATIVE_CARGO_HOME to move it.
set -u

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
export CARGO_HOME="${CODEG_NATIVE_CARGO_HOME:-$REPO/.native-work/cargo-home}"
# As in CI: never let a drifted snapshot be rewritten behind our back.
export INSTA_UPDATE=no
export RUST_BACKTRACE=short
# Line tables only in the core's debug builds, as native/Cargo.toml has for
# its own (src-tauri/Cargo.toml is upstream's): the desktop tests alone
# filled src-tauri/target/debug with over 100 GB of debug info.
export CARGO_PROFILE_DEV_DEBUG=line-tables-only

LOG_DIR="$REPO/.native-work/raw/check-core"
mkdir -p "$CARGO_HOME" "$LOG_DIR"

NO_TAURI="--no-default-features"
CORE_STEPS=(
  "lib-check|cargo check $NO_TAURI --lib"
  "server-check|cargo check $NO_TAURI --features server-bin --bin codeg-server"
  "server-test|cargo test $NO_TAURI --features server-bin --bin codeg-server --lib"
  "server-clippy|cargo clippy $NO_TAURI --features server-bin --bin codeg-server --lib -- -D warnings"
  "mcp-check|cargo check $NO_TAURI --features mcp-bin --bin codeg-mcp"
  "mcp-clippy|cargo clippy $NO_TAURI --features mcp-bin --bin codeg-mcp -- -D warnings"
  "helper-check|cargo check $NO_TAURI --features computer-helper --bin codeg-computer-helper"
)
DESKTOP_STEPS=(
  "desktop-test|cargo test --features test-utils"
  "desktop-clippy|cargo clippy --all-targets --features test-utils -- -D warnings"
)
# Run in native/ (the other steps run in src-tauri/).
NATIVE_STEPS=(
  "native-deps|../docs/native/tools/check-deps.sh"
  "native-test|cargo test"
  "native-clippy|cargo clippy --all-targets -- -D warnings"
)

steps=()
wanted=()
for arg in "$@"; do
  case "$arg" in
    --desktop) steps+=("${DESKTOP_STEPS[@]}") ;;
    --native) steps+=("${NATIVE_STEPS[@]}") ;;
    --all) steps+=("${CORE_STEPS[@]}" "${DESKTOP_STEPS[@]}" "${NATIVE_STEPS[@]}") ;;
    *) wanted+=("$arg") ;;
  esac
done
if [ "${#wanted[@]}" -gt 0 ]; then
  for name in "${wanted[@]}"; do
    for step in "${CORE_STEPS[@]}" "${DESKTOP_STEPS[@]}" "${NATIVE_STEPS[@]}"; do
      [ "${step%%|*}" = "$name" ] && steps+=("$step")
    done
  done
fi
[ "${#steps[@]}" -eq 0 ] && steps=("${CORE_STEPS[@]}")

# Tauri's build script insists that `frontendDist` exists. CI writes the same
# placeholder; `out/` is ignored.
for step in "${steps[@]}"; do
  case "${step%%|*}" in
    desktop-*)
      if [ ! -e "$REPO/out/index.html" ]; then
        mkdir -p "$REPO/out"
        printf '<!doctype html><html><body></body></html>\n' > "$REPO/out/index.html"
      fi
      ;;
  esac
done

failed=0
summary=()
for step in "${steps[@]}"; do
  name="${step%%|*}"
  cmd="${step#*|}"
  log="$LOG_DIR/$name.log"
  echo "==> $name: $cmd"
  case "$name" in
    native-*) dir="$REPO/native" ;;
    *) dir="$REPO/src-tauri" ;;
  esac
  start=$(date +%s)
  (cd "$dir" && bash -c "$cmd") > "$log" 2>&1
  status=$?
  secs=$(( $(date +%s) - start ))
  if [ "$status" -eq 0 ]; then verdict="ok"; else verdict="FAILED($status)"; failed=1; fi
  tests="$(grep -E '^test result:' "$log" | tr '\n' ' ')"
  summary+=("$(printf '%-15s %-11s %5ss  %s' "$name" "$verdict" "$secs" "$tests")")
  echo "    $verdict in ${secs}s"
done

echo
echo "== summary =="
printf '%s\n' "${summary[@]}" | tee "$LOG_DIR/summary-$(date +%Y%m%d-%H%M%S).txt"
exit "$failed"
