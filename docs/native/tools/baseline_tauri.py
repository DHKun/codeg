#!/usr/bin/env python3
"""Baseline of the shipped Tauri build: startup time, idle CPU, memory, size.

Runs the official AppImage inside a throwaway profile so the real one is never
touched: XDG_DATA_HOME / XDG_CONFIG_HOME / XDG_CACHE_HOME and CODEG_HOME all
point into .native-work/baseline/sandbox. The database there is a copy of the
real one plus one folder and one conversation row that point at an existing
Claude Code session, so "memory with a conversation open" can be measured by
opening it through the `codeg://session/<id>` deep link.

Every launch goes through `systemd-run --user --scope` with task and memory
caps. That is the guard against the startup recursion this build is capable of
(REWRITE_PROMPT.md section 6): a runaway is killed by the cgroup, not by us.

    python3 docs/native/tools/baseline_tauri.py --appimage PATH --seed-db DIR \
        --session-file ~/.claude/projects/<dir>/<id>.jsonl

Standard library only. Needs xprop, systemd-run, nvidia-smi.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import sqlite3
import statistics
import subprocess
import sys
import time
from collections import deque
from datetime import datetime, timezone
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
WORK = REPO / ".native-work" / "baseline"
SANDBOX = WORK / "sandbox"
RAW = REPO / ".native-work" / "raw" / "baseline"
CGROUP_ROOT = Path("/sys/fs/cgroup")
HOME = Path.home()

TASKS_MAX = 1500
MEMORY_MAX = "8G"
# More copies of the main binary than this means it is re-launching itself.
MAX_MAIN_INSTANCES = 4
# The app's own processes; anything else in the cgroup is an agent or a tool
# it started, reported separately.
APP_COMMS = ("codeg", "WebKitWebProces", "WebKitNetworkPr", "WebKitGPUProces", "AppRun", "codeg.AppImage")


def run(cmd: list[str], timeout: float = 20) -> str:
    try:
        return subprocess.run(
            cmd, capture_output=True, text=True, timeout=timeout, check=False
        ).stdout
    except (subprocess.TimeoutExpired, FileNotFoundError):
        return ""


# --------------------------------------------------------------------------
# Sandbox
# --------------------------------------------------------------------------


def prepare_sandbox(seed: Path, session_file: Path | None, folder: Path) -> int | None:
    """Fresh profile seeded from `seed`; returns the conversation id to open."""
    if SANDBOX.exists():
        shutil.rmtree(SANDBOX)
    data = SANDBOX / "data" / "app.codeg"
    for path in (data, SANDBOX / "config", SANDBOX / "cache", SANDBOX / "codeg-home"):
        path.mkdir(parents=True)
    for name in ("codeg.db", "codeg.db-wal", "codeg.db-shm"):
        if (seed / name).exists():
            shutil.copy2(seed / name, data / name)

    # Keep fonts and GTK settings as they are for a normal launch; only the
    # app's own state is redirected.
    links = {
        SANDBOX / "data" / "fonts": HOME / ".local/share/fonts",
        SANDBOX / "config" / "fontconfig": HOME / ".config/fontconfig",
        SANDBOX / "config" / "gtk-3.0": HOME / ".config/gtk-3.0",
    }
    for link, target in links.items():
        if target.exists():
            link.symlink_to(target)

    if session_file is None:
        return None
    now = datetime.now(timezone.utc).isoformat()
    con = sqlite3.connect(data / "codeg.db")
    try:
        cur = con.execute(
            "insert into folder (name, path, last_opened_at, created_at, updated_at,"
            " is_open, sort_order, color, kind) values (?,?,?,?,?,1,0,'inherit','regular')",
            (folder.name, str(folder), now, now, now),
        )
        folder_id = cur.lastrowid
        cur = con.execute(
            "insert into conversation (folder_id, title, agent_type, status, kind,"
            " external_id, message_count, created_at, updated_at, title_locked)"
            " values (?,?,?,?,?,?,0,?,?,0)",
            (folder_id, "baseline", "claude_code", "completed", "regular",
             session_file.stem, now, now),
        )
        con.commit()
        return cur.lastrowid
    finally:
        con.close()


def app_env() -> dict[str, str]:
    env = dict(os.environ)
    for key in ("ARGV0", "APPIMAGE", "APPDIR", "CODEG_DATA_DIR"):
        env.pop(key, None)
    env["XDG_DATA_HOME"] = str(SANDBOX / "data")
    env["XDG_CONFIG_HOME"] = str(SANDBOX / "config")
    env["XDG_CACHE_HOME"] = str(SANDBOX / "cache")
    env["CODEG_HOME"] = str(SANDBOX / "codeg-home")
    return env


# --------------------------------------------------------------------------
# Launching inside a capped scope
# --------------------------------------------------------------------------


class Scope:
    def __init__(self, unit: str, appimage: Path, args: list[str] | None = None):
        self.unit = unit
        RAW.mkdir(parents=True, exist_ok=True)
        self.log = open(RAW / f"{unit}.log", "wb")
        self.t0 = time.monotonic()
        self.proc = subprocess.Popen(
            [
                "systemd-run", "--user", "--scope", "--quiet", f"--unit={unit}",
                "-p", f"TasksMax={TASKS_MAX}", "-p", f"MemoryMax={MEMORY_MAX}",
                "--", str(appimage), *(args or []),
            ],
            env=app_env(), stdout=self.log, stderr=self.log,
            stdin=subprocess.DEVNULL, start_new_session=True,
        )
        self.cgroup = self._find_cgroup()

    def _find_cgroup(self) -> Path | None:
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            rel = run(
                ["systemctl", "--user", "show", "-p", "ControlGroup", "--value",
                 f"{self.unit}.scope"]
            ).strip()
            if rel and (CGROUP_ROOT / rel.lstrip("/")).exists():
                return CGROUP_ROOT / rel.lstrip("/")
            if self.proc.poll() is not None:
                return None
            time.sleep(0.01)
        return None

    def elapsed(self) -> float:
        return time.monotonic() - self.t0

    def pids(self) -> list[int]:
        try:
            return [int(p) for p in (self.cgroup / "cgroup.procs").read_text().split()]
        except (OSError, AttributeError):
            return []

    def cpu_usec(self) -> int:
        try:
            for line in (self.cgroup / "cpu.stat").read_text().splitlines():
                if line.startswith("usage_usec"):
                    return int(line.split()[1])
        except (OSError, AttributeError):
            pass
        return 0

    def tasks(self) -> int:
        try:
            return int((self.cgroup / "pids.current").read_text())
        except (OSError, AttributeError, ValueError):
            return 0

    def runaway(self) -> str | None:
        mains = sum(1 for pid in self.pids() if comm(pid) == "codeg")
        if mains > MAX_MAIN_INSTANCES:
            return f"{mains} copies of the main binary"
        if self.tasks() > TASKS_MAX * 0.8:
            return f"{self.tasks()} tasks"
        return None

    def stop(self) -> None:
        run(["systemctl", "--user", "stop", f"{self.unit}.scope"], timeout=30)
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline and self.cgroup and self.cgroup.exists():
            time.sleep(0.1)
        if self.cgroup and self.cgroup.exists():
            run(["systemctl", "--user", "kill", "-s", "KILL", f"{self.unit}.scope"])
            time.sleep(1)
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
        self.log.close()
        # A killed AppImage runtime can leave its FUSE mount behind.
        for line in Path("/proc/mounts").read_text().splitlines():
            parts = line.split()
            if len(parts) > 1 and "/.mount_codeg" in parts[1]:
                run(["fusermount3", "-u", "-z", parts[1]])


def comm(pid: int) -> str:
    try:
        return Path(f"/proc/{pid}/comm").read_text().strip()
    except OSError:
        return ""


def memory_of(pids: list[int]) -> list[dict]:
    rows = []
    for pid in pids:
        try:
            rollup = Path(f"/proc/{pid}/smaps_rollup").read_text()
            status = Path(f"/proc/{pid}/status").read_text()
        except OSError:
            continue
        fields = {}
        for line in rollup.splitlines():
            parts = line.split()
            if len(parts) >= 2 and parts[0] in ("Rss:", "Pss:"):
                fields[parts[0][:-1].lower()] = int(parts[1])
        threads = next(
            (int(l.split()[1]) for l in status.splitlines() if l.startswith("Threads:")), 0
        )
        rows.append(
            {"pid": pid, "comm": comm(pid), "pss_kb": fields.get("pss", 0),
             "rss_kb": fields.get("rss", 0), "threads": threads}
        )
    return rows


def gpu_memory_mb(pids: list[int]) -> int:
    total = 0
    for line in run(["nvidia-smi", "pmon", "-c", "1", "-s", "m"]).splitlines():
        parts = line.split()
        if len(parts) >= 4 and parts[1].isdigit() and int(parts[1]) in pids:
            if parts[3].isdigit():
                total += int(parts[3])
    return total


def summarize(rows: list[dict]) -> dict:
    by_comm: dict[str, dict] = {}
    for row in rows:
        entry = by_comm.setdefault(row["comm"], {"count": 0, "pss_mb": 0.0, "threads": 0})
        entry["count"] += 1
        entry["pss_mb"] += row["pss_kb"] / 1024
        entry["threads"] += row["threads"]
    app = sum(v["pss_mb"] for k, v in by_comm.items() if k in APP_COMMS)
    other = sum(v["pss_mb"] for k, v in by_comm.items() if k not in APP_COMMS)
    return {
        "processes": len(rows),
        "threads": sum(r["threads"] for r in rows),
        "app_pss_mb": round(app, 1),
        "other_pss_mb": round(other, 1),
        "by_comm": {k: {"count": v["count"], "pss_mb": round(v["pss_mb"], 1),
                        "threads": v["threads"]} for k, v in sorted(by_comm.items())},
    }


# --------------------------------------------------------------------------
# Waiting for the window and for quiet
# --------------------------------------------------------------------------


def x11_clients() -> list[str]:
    out = run(["xprop", "-root", "_NET_CLIENT_LIST"], timeout=5)
    return [w.strip(",") for w in out.split("#", 1)[1].split()] if "#" in out else []


def wait_window(scope: Scope, known: set[str], timeout: float = 90) -> tuple[float | None, str | None]:
    """Seconds until a mapped X11 window owned by the scope shows up."""
    while scope.elapsed() < timeout:
        problem = scope.runaway()
        if problem:
            raise RuntimeError(f"runaway: {problem}")
        pids = set(scope.pids())
        for window in x11_clients():
            if window in known:
                continue
            info = run(["xprop", "-id", window, "_NET_WM_PID", "WM_STATE"], timeout=5)
            pid = next(
                (int(l.rsplit("=", 1)[1]) for l in info.splitlines()
                 if l.startswith("_NET_WM_PID") and "=" in l), None,
            )
            if pid in pids and "window state: Normal" in info:
                return scope.elapsed(), window
            if pid is not None and pid not in pids:
                known.add(window)
        time.sleep(0.01)
    return None, None


def wait_quiet(scope: Scope, span: float = 1.0, limit: float = 0.10,
               timeout: float = 120) -> float | None:
    """Seconds until the scope used less than `limit` of a core over `span`."""
    samples: deque[tuple[float, int]] = deque()
    while scope.elapsed() < timeout:
        problem = scope.runaway()
        if problem:
            raise RuntimeError(f"runaway: {problem}")
        now = scope.elapsed()
        samples.append((now, scope.cpu_usec()))
        while samples and now - samples[0][0] > span:
            samples.popleft()
        if len(samples) > 5 and now - samples[0][0] >= span * 0.9:
            used = (samples[-1][1] - samples[0][1]) / 1e6
            if used / (now - samples[0][0]) < limit:
                return samples[0][0]
        time.sleep(0.05)
    return None


def cpu_percent(scope: Scope, seconds: float) -> float:
    start, t0 = scope.cpu_usec(), time.monotonic()
    time.sleep(seconds)
    return round((scope.cpu_usec() - start) / 1e6 / (time.monotonic() - t0) * 100, 2)


def evict(path: Path) -> None:
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
    finally:
        os.close(fd)


def screenshot(name: str) -> None:
    run(["spectacle", "-b", "-n", "-a", "-o", str(RAW / name)], timeout=20)


# --------------------------------------------------------------------------
# The measurements
# --------------------------------------------------------------------------


def one_start(unit: str, appimage: Path) -> tuple[Scope, dict]:
    known = set(x11_clients())
    scope = Scope(unit, appimage)
    if scope.cgroup is None:
        raise RuntimeError(f"{unit}: the scope did not start; see {RAW / (unit + '.log')}")
    window_s, _ = wait_window(scope, known)
    quiet_s = wait_quiet(scope)
    return scope, {
        "window_s": round(window_s, 3) if window_s else None,
        "quiet_s": round(quiet_s, 3) if quiet_s else None,
    }


def measure(appimage: Path, conversation: int | None, runs: int) -> dict:
    result: dict = {"when": datetime.now().isoformat(timespec="seconds")}

    print("warm-up run (fills font, shader and WebKit caches)…", flush=True)
    scope, timing = one_start("codeg-baseline-warmup", appimage)
    time.sleep(20)
    scope.stop()
    result["warmup"] = timing

    starts = []
    for i in range(runs):
        cold = i == 0
        if cold:
            evict(appimage)
        scope, timing = one_start(f"codeg-baseline-start{i}", appimage)
        timing["cold"] = cold
        starts.append(timing)
        print(f"start {i}: {timing}", flush=True)
        scope.stop()
        time.sleep(2)
    result["starts"] = starts
    warm = [s for s in starts if not s["cold"] and s["window_s"] and s["quiet_s"]]
    if warm:
        result["start_summary"] = {
            "cold_window_s": starts[0]["window_s"],
            "cold_quiet_s": starts[0]["quiet_s"],
            "warm_window_s_median": round(statistics.median(s["window_s"] for s in warm), 3),
            "warm_quiet_s_median": round(statistics.median(s["quiet_s"] for s in warm), 3),
        }

    print("steady-state run…", flush=True)
    scope, timing = one_start("codeg-baseline-steady", appimage)
    try:
        time.sleep(60)
        screenshot("steady-empty.png")
        pids = scope.pids()
        result["idle"] = summarize(memory_of(pids))
        result["idle"]["gpu_mb"] = gpu_memory_mb(pids)
        result["idle"]["cpu_percent_120s"] = cpu_percent(scope, 120)
        print(f"idle: {result['idle']}", flush=True)

        if conversation is not None:
            link = Scope("codeg-baseline-link", appimage, [f"codeg://session/{conversation}"])
            try:
                link.proc.wait(timeout=20)
            except subprocess.TimeoutExpired:
                result["deep_link_note"] = "second launch did not exit on its own"
            link.stop()
            time.sleep(45)
            screenshot("steady-conversation.png")
            pids = scope.pids()
            result["conversation_open"] = summarize(memory_of(pids))
            result["conversation_open"]["gpu_mb"] = gpu_memory_mb(pids)
            result["conversation_open"]["cpu_percent_60s"] = cpu_percent(scope, 60)
            print(f"conversation open: {result['conversation_open']}", flush=True)
    finally:
        scope.stop()
    return result


def install_size(appimage: Path) -> dict:
    extract = WORK / "extract"
    if not (extract / "squashfs-root").exists():
        extract.mkdir(parents=True, exist_ok=True)
        env = {k: v for k, v in os.environ.items() if k not in ("ARGV0", "APPIMAGE", "APPDIR")}
        subprocess.run(
            [str(appimage), "--appimage-extract"], cwd=extract, env=env,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=300, check=False,
        )
    root = extract / "squashfs-root"
    total = int(run(["du", "-sb", str(root)]).split()[0]) if root.exists() else 0
    top = []
    for line in run(["du", "-b", "--max-depth=3", str(root)]).splitlines():
        size, path = line.split("\t", 1)
        top.append((int(size), os.path.relpath(path, root)))
    top.sort(reverse=True)
    files = []
    for path in root.rglob("*"):
        if path.is_file() and not path.is_symlink():
            files.append((path.stat().st_size, os.path.relpath(path, root)))
    files.sort(reverse=True)
    return {
        "appimage_mb": round(appimage.stat().st_size / 2**20, 1),
        "extracted_mb": round(total / 2**20, 1),
        "largest_dirs_mb": [(round(s / 2**20, 1), p) for s, p in top[:12]],
        "largest_files_mb": [(round(s / 2**20, 1), p) for s, p in files[:12]],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--appimage", type=Path, default=WORK / "codeg.AppImage")
    parser.add_argument("--seed-db", type=Path, default=WORK / "seed")
    parser.add_argument("--session-file", type=Path)
    parser.add_argument("--folder", type=Path, default=REPO)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--size-only", action="store_true")
    args = parser.parse_args()

    zshenv = HOME / ".zshenv"
    if "unset ARGV0" not in (zshenv.read_text() if zshenv.exists() else ""):
        print("refusing to run: ~/.zshenv no longer unsets ARGV0 (see REWRITE_PROMPT.md §6)")
        return 2
    if run(["pgrep", "-x", "codeg"]).strip():
        print("refusing to run: a codeg process is already running")
        return 2

    RAW.mkdir(parents=True, exist_ok=True)
    result: dict = {"size": install_size(args.appimage)}
    print(f"size: {result['size']['appimage_mb']} MB packed, "
          f"{result['size']['extracted_mb']} MB extracted", flush=True)
    if not args.size_only:
        conversation = prepare_sandbox(args.seed_db, args.session_file, args.folder)
        try:
            result.update(measure(args.appimage, conversation, args.runs))
        finally:
            leftovers = run(["pgrep", "-fa", "codeg.AppImage|/.mount_codeg"]).strip()
            result["leftover_processes"] = leftovers.splitlines()
            shutil.rmtree(SANDBOX, ignore_errors=True)
    out = RAW / f"baseline-{datetime.now():%Y%m%d-%H%M%S}.json"
    out.write_text(json.dumps(result, indent=2, ensure_ascii=False))
    print(f"wrote {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
