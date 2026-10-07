#!/usr/bin/env python3
"""List the licenses of everything a prototype links, flagging the ones that
are not plain permissive (MIT / Apache-2.0 / BSD / ISC / Zlib / Unicode / ...).

    python3 spikes/harness/licenses.py gpui iced egui
"""
import json
import os
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

SPIKES = Path(__file__).resolve().parents[1]
PERMISSIVE = re.compile(
    r"^(MIT|Apache-2\.0|BSD-[23]-Clause|ISC|Zlib|0BSD|Unicode-3\.0|Unicode-DFS-2016|"
    r"CC0-1\.0|BSL-1\.0|Unlicense|MIT-0|NCSA|OpenSSL|CDLA-Permissive-2\.0|bzip2-1\.0\.6|"
    r"Apache-2\.0 WITH LLVM-exception|OFL-1\.1|Ubuntu-font-1\.0|LicenseRef-UFL-1\.0)$"
)


def permissive(expression: str) -> bool:
    """True if some OR-alternative is made only of permissive licenses."""
    for alternative in re.split(r"\s+OR\s+|/", expression.replace("(", "").replace(")", "")):
        parts = re.split(r"\s+AND\s+", alternative.strip())
        if all(PERMISSIVE.match(part.strip()) for part in parts):
            return True
    return False


def main() -> int:
    env = dict(os.environ)
    # Not ~/.cargo: the project keeps its registry under /data.
    env["CARGO_HOME"] = os.environ.get(
        "CODEG_NATIVE_CARGO_HOME", str(SPIKES.parent / ".native-work" / "cargo-home")
    )
    for name in sys.argv[1:]:
        out = subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--filter-platform",
             "x86_64-unknown-linux-gnu"],
            cwd=SPIKES / name, env=env, capture_output=True, text=True, check=False,
        )
        if out.returncode != 0:
            print(f"== {name}: cargo metadata failed: {out.stderr.strip()[-300:]}")
            continue
        data = json.loads(out.stdout)
        resolved = {node["id"] for node in data["resolve"]["nodes"]}
        packages = [p for p in data["packages"] if p["id"] in resolved and p.get("source")]
        counts = Counter(p.get("license") or "(none declared)" for p in packages)
        flagged = sorted(
            (p["name"], p["version"], p.get("license") or "(none declared)")
            for p in packages if not permissive(p.get("license") or "")
        )
        print(f"== {name}: {len(packages)} crates from crates.io or git")
        print("   most common: " + ", ".join(f"{k} x{v}" for k, v in counts.most_common(4)))
        print(f"   not plainly permissive: {len(flagged)}")
        for crate, version, license in flagged:
            print(f"     {crate} {version}: {license}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
