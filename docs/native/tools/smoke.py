#!/usr/bin/env python3
"""The checks every milestone of the native shell has to pass on the target
machine, run against a scratch data directory.

    python3 docs/native/tools/smoke.py            # everything
    python3 docs/native/tools/smoke.py startup idle

Checks:
  guard     a launch carrying the probe marker exits at once; a launch with
            the AppImage variables set runs as one process and keeps none of
            them (the recursion the Tauri build fell into)
  instance  a second launch hands over to the first and exits
  startup   process start to first frame and to core ready, five launches
  wayland   starts without DISPLAY; is not an X11 client
  geometry  maximise, restore, move to the other display: the app's own
            idea of its viewport follows the window, and screenshots are kept
  idle      frames committed, CPU used and memory held while sitting still

The scratch directory is .native-work/smoke-data; the first run fills it by
importing the agents' local sessions (read-only on their side). Screenshots
show real conversation titles, so they stay in .native-work/raw/native/ and
are never committed. Needs kdotool and spectacle.
"""

from __future__ import annotations

import json
import os
import re
import statistics
import subprocess
import sys
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
BINARY = REPO / "native" / "target" / "release" / "codeg-native"
DATA = REPO / ".native-work" / "smoke-data"
RAW = REPO / ".native-work" / "raw" / "native"
APP_ID = "codeg-native"
ANSI = re.compile(r"\x1b\[[0-9;]*m")


def sh(cmd: list[str], timeout: float = 20) -> str:
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, check=False).stdout
    except (subprocess.TimeoutExpired, FileNotFoundError):
        return ""


class Run:
    def __init__(self, tag: str, args: list[str] | None = None, env: dict | None = None, seconds: float = 20):
        RAW.mkdir(parents=True, exist_ok=True)
        self.log_path = RAW / f"{tag}.log"
        self.log = open(self.log_path, "wb")
        self.proc = subprocess.Popen(
            [str(BINARY), "--data-dir", str(DATA), "--exit-after", str(seconds), *(args or [])],
            stdout=self.log, stderr=self.log, stdin=subprocess.DEVNULL, env=env or dict(os.environ),
        )
        self.window: str | None = None

    def text(self) -> str:
        if not self.log.closed:
            self.log.flush()
        return ANSI.sub("", self.log_path.read_text(errors="replace"))

    def wait_for(self, needle: str, timeout: float = 15) -> bool:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline and self.proc.poll() is None:
            if needle in self.text():
                return True
            time.sleep(0.05)
        return needle in self.text()

    def number(self, pattern: str) -> float | None:
        found = re.findall(pattern, self.text())
        return float(found[-1]) if found else None

    def find_window(self, timeout: float = 10) -> str | None:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline and self.proc.poll() is None:
            found = sh(["kdotool", "search", "--class", APP_ID]).split()
            if found:
                self.window = found[0]
                return self.window
            time.sleep(0.1)
        return None

    def kdo(self, *args: str) -> str:
        return sh(["kdotool", args[0], self.window, *args[1:]]) if self.window else ""

    def geometry(self) -> dict:
        text = self.kdo("getwindowgeometry")
        size = re.search(r"Geometry:\s*(\d+)x(\d+)", text)
        pos = re.search(r"Position:\s*(-?\d+),(-?\d+)", text)
        return {"x": int(pos[1]) if pos else None, "y": int(pos[2]) if pos else None,
                "w": int(size[1]) if size else None, "h": int(size[2]) if size else None}

    def viewport(self) -> dict:
        lines = [l for l in self.text().splitlines() if "[native] viewport=" in l]
        return dict(re.findall(r"(\w+)=(\S+)", lines[-1].split("[native] ")[1])) if lines else {}

    def screenshot(self, name: str) -> None:
        self.kdo("windowactivate")
        time.sleep(0.4)
        sh(["spectacle", "-b", "-n", "-a", "-o", str(RAW / name)])

    def stop(self) -> int | None:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        self.log.close()
        return self.proc.returncode


def instances() -> int:
    return len(sh(["pgrep", "-x", APP_ID]).split())


def ensure_data() -> dict:
    """Fill the scratch directory once, by importing local sessions."""
    if (DATA / "codeg.db").exists():
        return {"filled": "already"}
    run = Run("fill", ["--import"], seconds=60)
    done = run.wait_for("[native] import ", timeout=55)
    line = next((l for l in run.text().splitlines() if "[native] import " in l), "")
    time.sleep(1)
    run.stop()
    return {"filled": done, "result": line.split("[native] import ")[-1]}


def check_guard() -> dict:
    marked = dict(os.environ, CODEG_NATIVE_SHELL_PROBE="1")
    started = time.monotonic()
    result = subprocess.run([str(BINARY), "--data-dir", str(DATA)], env=marked, capture_output=True, timeout=20)
    probe_exit = {"code": result.returncode, "seconds": round(time.monotonic() - started, 3),
                  "printed": len(result.stdout) + len(result.stderr)}

    # What the AppImage runtime exported when the Tauri build recursed.
    appimage = dict(os.environ, ARGV0=str(BINARY), APPIMAGE=str(BINARY), APPDIR="/tmp/.mount_codegXXXX")
    run = Run("guard", env=appimage, seconds=8)
    run.wait_for("[native] first frame")
    time.sleep(2)
    children = sh(["pgrep", "-P", str(run.proc.pid)]).split()
    count = instances()
    run.stop()
    text = run.text()
    return {
        "marked_launch": probe_exit,
        "instances_with_appimage_vars": count,
        "children_alive": len(children),
        "started_normally": "[native] first frame" in text,
    }


def check_instance() -> dict:
    first = Run("instance-first", seconds=12)
    first.wait_for("[native] first frame")
    started = time.monotonic()
    second = subprocess.run([str(BINARY), "--data-dir", str(DATA), "codeg://session/1"],
                            capture_output=True, timeout=20)
    elapsed = round(time.monotonic() - started, 3)
    handed = first.wait_for("a later launch handed over", timeout=5)
    count = instances()
    first.stop()
    return {"second_exit_code": second.returncode, "second_seconds": elapsed,
            "first_received_arguments": handed, "instances_while_both_launched": count}


def check_startup() -> dict:
    frames, cores, sources = [], [], []
    for i in range(5):
        run = Run(f"startup{i}", seconds=4)
        run.wait_for("[native] sidebar folders=", timeout=12)
        frames.append(run.number(r"first frame after (\d+) ms"))
        cores.append(run.number(r"core ready after (\d+) ms"))
        source = re.search(r"shell environment: (\w+)", run.text())
        sources.append(source[1] if source else None)
        run.stop()
        time.sleep(0.5)
    return {
        "first_frame_ms": frames, "core_ready_ms": cores, "shell_environment": sources,
        "first_frame_ms_median": statistics.median(f for f in frames if f is not None),
        "core_ready_ms_median": statistics.median(c for c in cores if c is not None),
    }


def check_wayland() -> dict:
    env = {k: v for k, v in os.environ.items() if k != "DISPLAY"}
    run = Run("wayland", env=env, seconds=6)
    window = run.find_window()
    x11 = APP_ID in sh(["xlsclients"])
    run.stop()
    return {"starts_without_DISPLAY": window is not None, "is_x11_client": x11}


def outputs() -> list[dict]:
    data = json.loads(sh(["kscreen-doctor", "-j"]) or "{}")
    found = []
    for out in data.get("outputs", []):
        if out.get("enabled"):
            found.append({"name": out["name"], "priority": out.get("priority", 99),
                          "x": out["pos"]["x"], "y": out["pos"]["y"]})
    return sorted(found, key=lambda o: o["priority"])


def check_geometry() -> dict:
    run = Run("geometry", seconds=40)
    if not run.find_window():
        run.stop()
        return {"error": "window not found"}
    run.wait_for("[native] sidebar folders=")
    steps = {}

    def record(step: str) -> None:
        time.sleep(1.2)
        run.screenshot(f"geometry-{step}.png")
        window, app = run.geometry(), run.viewport()
        steps[step] = {"window": f"{window['w']}x{window['h']}", "app_viewport": app.get("viewport"),
                       "scale": app.get("scale"), "maximized": app.get("maximized")}

    displays = outputs()
    record("1-initial")
    run.kdo("windowstate", "--add", "MAXIMIZED")
    record("2-maximized")
    run.kdo("windowstate", "--remove", "MAXIMIZED")
    record("3-restored")
    if len(displays) > 1:
        other = displays[1]
        run.kdo("windowmove", str(other["x"] + 80), str(other["y"] + 80))
        record(f"4-on-{other['name']}")
        run.kdo("windowstate", "--add", "MAXIMIZED")
        record(f"5-maximized-on-{other['name']}")
    run.stop()
    return steps


def check_idle() -> dict:
    env = dict(os.environ, WAYLAND_DEBUG="1")
    run = Run("idle", env=env, seconds=50)
    run.wait_for("[native] sidebar folders=")
    time.sleep(8)
    pid = run.proc.pid

    def cpu_ticks() -> int:
        fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
        return int(fields[11]) + int(fields[12])

    def commits() -> int:
        return len(re.findall(r"wl_surface[#@]\d+\.commit\(", run.text()))

    before_cpu, before_commits, t0 = cpu_ticks(), commits(), time.monotonic()
    time.sleep(30)
    seconds = time.monotonic() - t0
    used_ms = (cpu_ticks() - before_cpu) * 10
    frames = commits() - before_commits
    rollup = Path(f"/proc/{pid}/smaps_rollup").read_text()
    pss = int(re.search(r"Pss:\s+(\d+)", rollup)[1]) / 1024
    rss = int(re.search(r"Rss:\s+(\d+)", rollup)[1]) / 1024
    threads = int(re.search(r"Threads:\s+(\d+)", Path(f"/proc/{pid}/status").read_text())[1])
    run.stop()
    return {"seconds": round(seconds, 1), "surface_commits": frames, "cpu_ms": used_ms,
            "cpu_percent": round(used_ms / seconds / 10, 2), "pss_mb": round(pss, 1),
            "rss_mb": round(rss, 1), "threads": threads}


CHECKS = {"guard": check_guard, "instance": check_instance, "startup": check_startup,
          "wayland": check_wayland, "geometry": check_geometry, "idle": check_idle}


def main() -> int:
    if not BINARY.exists():
        print(f"{BINARY} is missing; run `cargo build --release` in native/ first")
        return 2
    if instances():
        print("a codeg-native is already running; close it first")
        return 2
    wanted = sys.argv[1:] or list(CHECKS)
    summary = {"data": ensure_data()}
    print(json.dumps(summary["data"], ensure_ascii=False))
    for name in wanted:
        print(f"== {name}", flush=True)
        try:
            summary[name] = CHECKS[name]()
        except Exception as error:  # one broken check is itself a finding
            summary[name] = {"error": repr(error)}
        print(json.dumps(summary[name], indent=2, ensure_ascii=False), flush=True)
    (RAW / "summary.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False))
    if instances():
        print("leftover codeg-native processes; killing")
        sh(["pkill", "-x", APP_ID])
    return 0


if __name__ == "__main__":
    sys.exit(main())
