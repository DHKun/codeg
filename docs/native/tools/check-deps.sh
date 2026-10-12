#!/usr/bin/env bash
# What must hold of the native shell's dependencies, in the build the tests
# use and in the one that is installed. Run by `check-core.sh` (its
# `native-deps` step), from native/.
#
# One rule so far:
#
#   The bus library (`zbus`) is not on tokio. Cargo builds one `zbus` for
#   the whole program, with every feature anything asked of it. The toolkit
#   talks to the desktop's portals through it from threads of its own; with
#   `zbus/tokio` on, its first call there panics ("there is no reactor
#   running") and the program dies as it starts. The test suite cannot see
#   that: a test's window is not a window of the desktop's. A dependency
#   whose default features include tokio (`ksni` was the one) brings it in
#   without a word.
set -euo pipefail

failed=0
for features in "" "--features os-keyring"; do
    # shellcheck disable=SC2086
    if cargo tree $features --edges features --invert zbus 2>/dev/null | grep -F 'zbus feature "tokio"' >/dev/null; then
        echo "zbus is built with its tokio feature (cargo tree ${features:-with default features}):"
        # shellcheck disable=SC2086
        cargo tree $features --edges features --invert 'zbus' 2>/dev/null | grep -B2 -F 'feature "tokio"' | head -20
        failed=1
    fi
done
(( failed )) && exit 1
echo "zbus: not on tokio, in either build"
