#!/usr/bin/env python3
"""The checks every milestone of the native shell has to pass on the target
machine, run against a scratch data directory.

    python3 docs/native/tools/smoke.py            # everything
    python3 docs/native/tools/smoke.py startup idle
    python3 docs/native/tools/smoke.py --offscreen files changes

With `--offscreen` the windows open in a second KWin that draws into memory
(see `Offscreen`): nothing appears on the displays, nothing takes the
keyboard, and the displays may be asleep. What a window shows is the same;
what is measured against the real displays (`startup`, `wayland`,
`geometry`, `idle`, `long`) is not run this way.

Checks:
  guard     a launch carrying the probe marker exits at once; a launch with
            the AppImage variables set runs as one process and keeps none of
            them (the recursion the Tauri build fell into); run as git's
            credential helper it answers and exits without a window; what one launch
            was given (a data directory, a debug switch) does not reach the
            next launch through the cached shell environment
  instance  a second launch hands over to the first and exits
  startup   process start to first frame and to core ready, five launches
  wayland   starts without DISPLAY; is not an X11 client
  geometry  maximise, restore, move to the other display: the app's own
            idea of its viewport follows the window, and screenshots are kept
  idle      frames committed, CPU used and memory held while sitting still
  session   a whole conversation with the scripted agent, in the real window:
            new conversation, send, streamed answer, tool call, permission,
            stop, close, reopen from history. No model, no tokens.

The scratch directory is .native-work/smoke-data; the first run fills it by
importing the agents' local sessions (read-only on their side). Screenshots
show real conversation titles, so they stay in .native-work/raw/native/ and
are never committed. Needs kdotool and spectacle.

  terminal  a plain shell in the terminal panel: colours, wide characters,
            a full-screen program, idle cost, and the process gone on exit
  changes   the panel of what changed in a folder, against a scratch
            repository (a screenshot; the logic is in the unit tests)
  files     the panel of a folder's files, against a scratch folder: the
            tree opened, a source file in the editor, a picture, a file too
            long for the editor
  ask       an agent's questions through the companion program: the card
            above the composer, a choice clicked, several picked, the answer
            back at the agent; then notes switched on in the settings and one
            left for an agent at work; then work handed to another agent and
            its card; and the companions gone with the window.
            Needs `codeg-mcp` beside the binary (docs/native/tools/build.sh)
  attach    files with a prompt: the list an `@` opens, the chip of the
            file taken, a second file attached, and both in the message sent
  fonts     the fonts part of the settings page: an installed family and
            sizes chosen, a family that is not installed refused without a
            crash, and the choice still in force after a restart
  agents    the agents part of the settings page: the list as the core
            reports it for this machine (a screenshot kept out of the
            repository, since it shows what is installed here). Nothing is
            installed or removed.
  long      a made-up conversation of 5000 items scrolled for six seconds,
            windowed and maximised: frames per second and how long the slow
            frames take, against the display's refresh rate
  claude    (only when named) the same with the real Claude Code: five short
            prompts, which use the subscription. Installs the adapter through
            the app's own install offer if it is missing.
  installed (only when named) the build `install.sh` makes, on a copy of the
            real data directory and of ~/.codeg (.native-work/dryrun): that
            it opens the database the Tauri build kept, and that the real
            directories are as they were afterwards. Build it first with
            `install.sh --build-only`.

`session` uses a directory of its own (.native-work/session-data, made anew
on every run) that holds nothing but the scripted agent's made-up exchange,
so its screenshots are kept in docs/native/evidence/. It needs
`cargo build --release --example fake_agent_setup` as well, and drives the
window with `codeg://dev/…` links (native/src/link.rs).
"""

from __future__ import annotations

import contextlib
import http.server
import json
import os
import re
import shutil
import signal
import sqlite3
import statistics
import struct
import subprocess
import sys
import threading
import time
import urllib.parse
import zlib
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
BINARY = REPO / "native" / "target" / "release" / "codeg-native"
#: The build `install.sh` makes (tokens in the keyring), kept apart from the one above.
INSTALLED = REPO / "native" / "target" / "installed" / "release" / "codeg-native"
DATA = REPO / ".native-work" / "smoke-data"
RAW = REPO / ".native-work" / "raw" / "native"
SESSION_DATA = REPO / ".native-work" / "session-data"
SESSION_WORKSPACE = REPO / ".native-work" / "session-workspace"
FAKE_AGENT_SETUP = REPO / "native" / "target" / "release" / "examples" / "fake_agent_setup"
EVIDENCE = REPO / "docs" / "native" / "evidence"
APP_ID = "codeg-native"
ANSI = re.compile(r"\x1b\[[0-9;]*m")
#: The `codeg-native` processes that were running before this script started
#: (the user's own, when the windows of this run are off-screen). They are
#: not counted and never killed.
FOREIGN: set[str] = set()

BUS_CONF = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={runtime}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"""


class Offscreen:
    """A second KWin that draws into memory, for windows nobody has to see.

    It is kept apart from the session the user is sitting in:

    * a runtime directory of its own. Its sockets go there, and so does the
      app's cache of the shell environment. Sharing the real one let a
      second document portal take over the real one's mount.
    * a session bus of its own that can start no services (the config names
      no service directories): only KWin, the app and the screenshot tool
      are on it. No portals, no wallet, no file-system daemons.
    * config, cache and state directories of its own, so KWin reads and
      writes nothing of the user's desktop settings.

    Everything runs in one process session, which `stop` ends as a whole.
    """

    DIR = REPO / ".native-work" / "offscreen"
    SOCKET = "wayland-offscreen"
    #: Set while one is up: nothing is then started on any other display.
    ACTIVE = False

    def __init__(self, width: int = 1600, height: int = 1000, scale: float = 1.25):
        shutil.rmtree(self.DIR, ignore_errors=True)
        runtime = self.DIR / "runtime"
        for name in ("runtime", "config", "cache", "state"):
            (self.DIR / name).mkdir(parents=True)
        runtime.chmod(0o700)
        conf, bus_file = self.DIR / "bus.conf", self.DIR / "bus"
        conf.write_text(BUS_CONF.format(runtime=runtime))
        gone = ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS")
        env = {key: value for key, value in os.environ.items() if key not in gone}
        env.update(XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(self.DIR / "config"),
                   XDG_CACHE_HOME=str(self.DIR / "cache"), XDG_STATE_HOME=str(self.DIR / "state"),
                   KWIN_SCREENSHOT_NO_PERMISSION_CHECKS="1")
        self.log = open(self.DIR / "kwin.log", "wb")
        kwin = (f"exec kwin_wayland --virtual --width {width} --height {height} --scale {scale} "
                f"--socket {self.SOCKET} --no-lockscreen --no-global-shortcuts --no-kactivities")
        self.proc = subprocess.Popen(
            ["dbus-run-session", f"--config-file={conf}", "--", "sh", "-c",
             f'printf %s "$DBUS_SESSION_BUS_ADDRESS" > "$0" && {kwin}', str(bus_file)],
            env=env, stdin=subprocess.DEVNULL, stdout=self.log, stderr=self.log, start_new_session=True)
        deadline = time.monotonic() + 15
        while not ((runtime / self.SOCKET).exists() and bus_file.exists() and bus_file.read_text()):
            if time.monotonic() > deadline or self.proc.poll() is not None:
                self.stop()
                raise RuntimeError(f"the off-screen compositor did not come up; see {self.DIR / 'kwin.log'}")
            time.sleep(0.05)
        time.sleep(0.5)
        # What every process this script starts from here on is given.
        os.environ.pop("DISPLAY", None)
        os.environ.update(XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY=self.SOCKET,
                          DBUS_SESSION_BUS_ADDRESS=bus_file.read_text())
        Offscreen.ACTIVE = True

    def stop(self) -> None:
        Offscreen.ACTIVE = False
        for sig in (signal.SIGTERM, signal.SIGKILL):
            if not sh(["pgrep", "-s", str(self.proc.pid)]).split():
                break
            subprocess.run(["pkill", "--signal", sig.name, "-s", str(self.proc.pid)], check=False)
            deadline = time.monotonic() + 3
            while time.monotonic() < deadline and sh(["pgrep", "-s", str(self.proc.pid)]).split():
                time.sleep(0.1)
        self.log.close()


def sh(cmd: list[str], timeout: float = 20) -> str:
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, check=False).stdout
    except (subprocess.TimeoutExpired, FileNotFoundError):
        return ""


class Run:
    def __init__(self, tag: str, args: list[str] | None = None, env: dict | None = None, seconds: float = 20,
                 data: Path = DATA, binary: Path = BINARY):
        RAW.mkdir(parents=True, exist_ok=True)
        # An environment taken before the off-screen compositor came up still
        # names the real desktop: the window would open there, in front of
        # whoever is using it. Refused rather than started.
        given = env or dict(os.environ)
        if Offscreen.ACTIVE and (given.get("WAYLAND_DISPLAY") != Offscreen.SOCKET or given.get("DISPLAY")):
            raise RuntimeError(f"{tag}: the environment names another display than the off-screen one")
        self.log_path = RAW / f"{tag}.log"
        self.log = open(self.log_path, "wb")
        self.data = data
        self.proc = subprocess.Popen(
            [str(binary), "--data-dir", str(data), "--exit-after", str(seconds), *(args or [])],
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
                # Bring it to the front: a window covered by another gets no
                # frames, and the checks look at what it draws.
                self.kdo("windowactivate")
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

    def screenshot(self, name: str, directory: Path = RAW) -> None:
        directory.mkdir(parents=True, exist_ok=True)
        self.kdo("windowactivate")
        time.sleep(0.4)
        sh(["spectacle", "-b", "-n", "-a", "-o", str(directory / name)])

    def count(self, needle: str) -> int:
        return self.text().count(needle)

    def wait_for_count(self, needle: str, count: int, timeout: float = 15) -> bool:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline and self.proc.poll() is None:
            if self.count(needle) >= count:
                return True
            time.sleep(0.05)
        return self.count(needle) >= count

    def link(self, url: str) -> float:
        """Hand a link to the running instance, as a second launch does."""
        t0 = time.monotonic()
        subprocess.run([str(BINARY), "--data-dir", str(self.data), url], timeout=10, check=False,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return round((time.monotonic() - t0) * 1000, 1)

    def cpu_percent(self, seconds: float) -> float:
        def ticks() -> int:
            fields = Path(f"/proc/{self.proc.pid}/stat").read_text().rsplit(")", 1)[1].split()
            return int(fields[11]) + int(fields[12])
        before, t0 = ticks(), time.monotonic()
        time.sleep(seconds)
        return round((ticks() - before) * 10 / (time.monotonic() - t0) / 10, 2)

    def memory_mb(self) -> dict:
        """PSS, and the part of it that is the process's own.

        The rest is files mapped from disk (the binary, fonts, the GPU
        driver's libraries), counted in proportion to how many processes
        share them, so it moves with what else is running on the desktop.
        """
        rollup = Path(f"/proc/{self.proc.pid}/smaps_rollup").read_text()
        field = lambda name: round(int(re.search(rf"{name}:\s+(\d+)", rollup)[1]) / 1024, 1)
        return {"pss": field("Pss"), "private": field("Pss_Anon")}

    def stop(self) -> int | None:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        self.log.close()
        return self.proc.returncode


def running() -> list[str]:
    """The `codeg-native` processes of this run."""
    return [pid for pid in sh(["pgrep", "-x", APP_ID]).split() if pid not in FOREIGN]


def instances() -> int:
    return len(running())


def displays_on() -> bool:
    """Whether any connected display is powered.

    With all of them asleep the compositor draws nothing, so a window keeps
    showing its first frame however much goes on behind it: the screenshots
    and the frame counts would be of that frame, and quietly wrong.
    """
    states = [(path.parent / "status").read_text().strip() == "connected" and path.read_text().strip() == "On"
              for path in Path("/sys/class/drm").glob("card*-*/dpms")]
    return any(states) or not states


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

    # Run by git as a credential helper: an answer on stdout (none here,
    # no account is stored for the host), no window, no hand-over to an
    # instance that is running.
    started = time.monotonic()
    helper = subprocess.run([str(BINARY), "--credential-helper", "--data-dir", str(DATA)],
                            input=b"protocol=https\nhost=example.invalid\n\n", capture_output=True, timeout=20)
    credential_helper = {"code": helper.returncode, "seconds": round(time.monotonic() - started, 3),
                         "stdout_bytes": len(helper.stdout), "instances": instances()}

    # What the AppImage runtime exported when the Tauri build recursed.
    appimage = dict(os.environ, ARGV0=str(BINARY), APPIMAGE=str(BINARY), APPDIR="/tmp/.mount_codegXXXX")
    run = Run("guard", env=appimage, seconds=8)
    run.wait_for("[native] first frame")
    time.sleep(2)
    children = sh(["pgrep", "-P", str(run.proc.pid)]).split()
    count = instances()
    run.stop()
    text = run.text()

    # One launch's own variables must not become the next launch's. The
    # first launch, on another directory, carries a canary and leaves the
    # shell-environment cache behind; the second must still keep its home
    # in its own data directory.
    other = REPO / ".native-work" / "guard-data"
    first = Run("guard-first", env=dict(os.environ, SMOKE_CANARY="1", CODEG_NATIVE_DEV="1"), seconds=8, data=other)
    first.wait_for("[native] first frame")
    time.sleep(2.5)  # long enough for the background refresh of the cache
    first.stop()
    cache = Path(os.environ.get("XDG_RUNTIME_DIR", "")) / "codeg-native" / "shell-env.json"
    cached = json.loads(cache.read_text())["vars"] if cache.exists() else {}
    leaked = sorted(key for key in cached if key.startswith("CODEG_") or key in ("SMOKE_CANARY", "WAYLAND_DEBUG"))
    second = Run("guard-second", seconds=8)
    second.wait_for("[native] first frame")
    source = re.search(r"shell environment: (\w+)", second.text())
    home = re.search(r"home in (\S+);", second.text())
    second.stop()
    shutil.rmtree(other, ignore_errors=True)
    return {
        "marked_launch": probe_exit,
        "credential_helper": credential_helper,
        "instances_with_appimage_vars": count,
        "children_alive": len(children),
        "started_normally": "[native] first frame" in text,
        "cache_entries": len(cached),
        "cache_has_path": "PATH" in cached,
        "leaked_into_cache": leaked,
        "second_launch_env_source": source[1] if source else None,
        "second_launch_home_is_its_own": bool(home) and home[1] == str(DATA),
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
    private = int(re.search(r"Pss_Anon:\s+(\d+)", rollup)[1]) / 1024
    rss = int(re.search(r"Rss:\s+(\d+)", rollup)[1]) / 1024
    threads = int(re.search(r"Threads:\s+(\d+)", Path(f"/proc/{pid}/status").read_text())[1])
    run.stop()
    return {"seconds": round(seconds, 1), "surface_commits": frames, "cpu_ms": used_ms,
            "cpu_percent": round(used_ms / seconds / 10, 2), "pss_mb": round(pss, 1),
            "private_mb": round(private, 1), "rss_mb": round(rss, 1), "threads": threads}


def fake_agents() -> int:
    """Scripted-agent processes started from the session scratch directory."""
    return len(sh(["pgrep", "-f", str(SESSION_DATA / "acp-binaries")]).split())


def check_session() -> dict:
    if not FAKE_AGENT_SETUP.exists():
        return {"error": f"{FAKE_AGENT_SETUP} is missing; build it with --example fake_agent_setup"}
    shots = EVIDENCE / "phase3"
    # A scratch directory of our own making, under .native-work.
    shutil.rmtree(SESSION_DATA, ignore_errors=True)
    setup = subprocess.run([str(FAKE_AGENT_SETUP), str(SESSION_DATA), str(SESSION_WORKSPACE)],
                           capture_output=True, text=True, timeout=60, check=False)
    made = dict(re.findall(r"(\w+)=(\S+)", setup.stdout))
    if "folder" not in made:
        return {"error": "the setup did not finish", "stderr": setup.stderr[-400:]}
    result: dict = {"setup": made}

    run = Run("session", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=120, data=SESSION_DATA)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    send = lambda text: run.link("codeg://dev/send?text=" + urllib.parse.quote(text))

    result["agents_before_any_conversation"] = fake_agents()
    result["handover_ms"] = run.link(f"codeg://dev/new?folder={made['folder']}&agent={made['agent']}")
    # A new conversation opens its session at once, so the model can be
    # chosen before the first prompt.
    result["connected_on_opening"] = run.wait_for("connected as")
    run.link("codeg://dev/select?id=model&value=smart")
    time.sleep(0.8)
    run.screenshot("1-new-conversation.png", shots)
    result["agents_with_new_conversation_open"] = fake_agents()

    t0 = time.monotonic()
    send("写个文件")
    result["permission_requested"] = run.wait_for("[native] permission requested")
    result["send_to_permission_ms"] = round((time.monotonic() - t0) * 1000)
    time.sleep(0.5)
    result["agents_during"] = fake_agents()
    run.screenshot("2-permission.png", shots)

    run.link("codeg://dev/permit?option=allow")
    result["first_turn_over"] = run.wait_for_count("[native] turn over", 1)
    time.sleep(0.5)
    run.screenshot("3-allowed.png", shots)

    send("slow")
    time.sleep(1.0)
    result["cpu_percent_streaming"] = run.cpu_percent(3)
    run.screenshot("4-streaming.png", shots)
    t0 = time.monotonic()
    run.link("codeg://dev/stop")
    result["stopped"] = run.wait_for_count("[native] turn over", 2)
    result["stop_ms"] = round((time.monotonic() - t0) * 1000)
    time.sleep(0.5)
    run.screenshot("5-stopped.png", shots)

    # The agent names the model it was set to before the first prompt.
    send("which model?")
    result["model_turn_over"] = run.wait_for_count("[native] turn over", 3)
    time.sleep(0.5)
    run.screenshot("5b-model.png", shots)

    # One tool of each kind: a command, a read, a search, an edit.
    send("run the tools")
    result["tools_turn_over"] = run.wait_for_count("[native] turn over", 4)
    time.sleep(0.5)
    run.screenshot("5c-tools.png", shots)

    # Code blocks in two languages, coloured, each with its copy button.
    send("show some code")
    result["code_turn_over"] = run.wait_for_count("[native] turn over", 5)
    time.sleep(0.8)
    run.screenshot("5d-code.png", shots)

    # An image attached to the prompt box, then sent with a prompt.
    icon = REPO / "src-tauri" / "icons" / "128x128.png"
    run.link("codeg://dev/attach?path=" + urllib.parse.quote(str(icon), safe=""))
    time.sleep(0.8)
    run.screenshot("5e-attached.png", shots)
    send("看图")
    result["image_turn_over"] = run.wait_for_count("[native] turn over", 6)
    time.sleep(0.8)
    run.screenshot("5f-image.png", shots)

    # Work left running behind the turn: listed over the transcript. The
    # shell stops when asked to; the workflow stays.
    send("放到后台跑")
    result["background_turn_over"] = run.wait_for_count("[native] turn over", 7)
    time.sleep(0.8)
    run.screenshot("5g-background.png", shots)
    run.link("codeg://dev/stop-task?index=0")
    result["background_task_stopped"] = run.wait_for("background task stop asked: stopped")
    time.sleep(0.5)
    run.screenshot("5h-background-stopped.png", shots)

    # The mouse dragged across an answer selects its text (the same
    # events a drag sends, made inside the window: nothing here can move
    # the real pointer). What is selected is then quoted into the composer.
    run.link("codeg://dev/drag-across?answer=3")
    result["selection_seen"] = run.wait_for("selection noted: some", 5)
    time.sleep(0.5)
    run.screenshot("5i-selected.png", shots)
    run.link("codeg://dev/quote")
    time.sleep(0.6)
    run.screenshot("5j-quoted.png", shots)
    run.link("codeg://dev/compose?text=")

    # A tool that comes back with a picture.
    send("画图")
    result["picture_turn_over"] = run.wait_for_count("[native] turn over", 8)
    time.sleep(0.8)
    run.screenshot("5k-picture.png", shots)

    # The agent making room in the conversation: a line across it.
    send("压缩一下")
    result["compaction_turn_over"] = run.wait_for_count("[native] turn over", 9)
    time.sleep(0.8)
    run.screenshot("5l-compaction.png", shots)

    time.sleep(3)
    result["cpu_percent_after"] = run.cpu_percent(10)
    result["memory_mb"] = run.memory_mb()

    # An agent that is installed nowhere: the prompt is held, and the
    # install is offered instead of a session being started.
    run.link(f"codeg://dev/new?folder={made['folder']}&agent={made['missing']}")
    send("hi")
    result["install_offered"] = run.wait_for("did not connect")
    time.sleep(0.5)
    run.screenshot("7-not-installed.png", shots)
    # That was a second tab. The first conversation is still open behind
    # it, with its session, until it has sat idle for a minute.
    result["agents_with_first_tab_behind"] = fake_agents()
    run.link("codeg://dev/tab?index=0")
    time.sleep(0.6)
    run.screenshot("7b-tabs.png", shots)
    # The two of them side by side, and back to one.
    run.link("codeg://dev/tile")
    time.sleep(1.0)
    run.screenshot("7d-tiled.png", shots)
    run.link("codeg://dev/tile")
    time.sleep(0.4)
    # A prompt is still held in the second tab, so its close button asks
    # first; the second press closes it.
    run.link("codeg://dev/close-tab?index=1")
    run.link("codeg://dev/close-tab?index=1")
    time.sleep(0.6)

    # The list's own actions: a new title, a pin, a search that finds it.
    run.link("codeg://dev/rename?id=1&title=" + urllib.parse.quote("重构登录模块"))
    run.link("codeg://dev/pin?id=1")
    run.link("codeg://dev/search?text=" + urllib.parse.quote("登录"))
    time.sleep(0.8)
    run.screenshot("7c-list.png", shots)
    run.link("codeg://dev/search?text=")
    time.sleep(0.3)

    # Close the window the way a user does: the agent must go with it.
    run.kdo("windowclose")
    try:
        result["exit_code"] = run.proc.wait(10)
    except subprocess.TimeoutExpired:
        result["exit_code"] = "still running 10 s after the window closed"
    run.stop()
    time.sleep(0.5)
    result["agents_after_close"] = fake_agents()

    # Open it again from the stored history. Reading starts no agent.
    again = Run("session-reopen", ["codeg://session/1"], env=dict(os.environ, CODEG_NATIVE_DEV="1"),
                seconds=20, data=SESSION_DATA)
    result["reopened"] = again.wait_for("[native] conversation 1 turns=")
    restored = re.search(r"\[native\] restored (\d+) tab", again.text())
    result["tabs_restored"] = int(restored[1]) if restored else None
    again.find_window()
    time.sleep(0.8)
    again.screenshot("6-reopened.png", shots)
    result["agents_while_reading"] = fake_agents()
    # Asked to, it connects without a prompt, and comes up with the model
    # that was chosen in the earlier session.
    again.link("codeg://dev/connect")
    result["connected_when_asked"] = again.wait_for("connected as")
    time.sleep(0.8)
    again.screenshot("6b-connected.png", shots)
    # What is known about it, beside it.
    again.link("codeg://dev/details")
    time.sleep(1.0)
    again.screenshot("6d-details.png", shots)
    again.link("codeg://dev/details")
    # Branched: the conversation is the branch now, and a second row keeps the whole.
    again.link("codeg://dev/fork")
    result["branched"] = again.wait_for("branched;")
    time.sleep(0.8)
    again.screenshot("6c-branched.png", shots)
    again.stop()
    return result


def claude_agents() -> int:
    return len(sh(["pgrep", "-f", "claude-agent-acp"]).split())


def check_claude() -> dict:
    """The real agent. Short prompts only: each one is paid for."""
    data, workspace = REPO / ".native-work" / "claude-data", REPO / ".native-work" / "claude-workspace"
    shots = EVIDENCE / "phase3"
    for scratch in (data, workspace):
        shutil.rmtree(scratch, ignore_errors=True)
    setup = subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(workspace)],
                           capture_output=True, text=True, timeout=60, check=False)
    made = dict(re.findall(r"(\w+)=(\S+)", setup.stdout))
    if "folder" not in made:
        return {"error": "the setup did not finish", "stderr": setup.stderr[-400:]}
    result: dict = {"agents_before": claude_agents()}

    run = Run("claude", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=900, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    send = lambda text: run.link("codeg://dev/send?text=" + urllib.parse.quote(text))
    turns = 0

    def turn_over(timeout: float) -> bool:
        nonlocal turns
        turns += 1
        return run.wait_for_count("[native] turn over", turns, timeout)

    # A new conversation connects at once; if the adapter is missing, the
    # install is offered instead.
    t0 = time.monotonic()
    run.link(f"codeg://dev/new?folder={made['folder']}&agent=claude_code")
    deadline = time.monotonic() + 60
    # "did not connect" is the conversation's own line. (Not "is not
    # installed": the toolkit says that about a font on every start.)
    while time.monotonic() < deadline and not (run.count("connected as") or run.count("did not connect")):
        time.sleep(0.1)
    if run.count("did not connect"):
        time.sleep(0.5)
        run.screenshot("claude-1-not-installed.png", shots)
        t_install = time.monotonic()
        run.link("codeg://dev/install")
        result["installed"] = run.wait_for("[native] installed ", 300)
        result["install_s"] = round(time.monotonic() - t_install, 1)
        t0 = time.monotonic()
    result["connected"] = run.wait_for("connected as", 90)
    result["connect_s"] = round(time.monotonic() - t0, 1)
    # What it lets the user choose, by id.
    run.wait_for("[native] selectors: ", 30)
    offered = [l.split("[native] selectors: ")[-1] for l in run.text().splitlines() if "[native] selectors: " in l]
    result["selectors"] = offered[-1] if offered else None
    time.sleep(1.0)
    run.screenshot("claude-1b-selectors.png", shots)

    t0 = time.monotonic()
    send("Reply with exactly: ok")
    result["first_answer"] = turn_over(120)
    result["first_answer_s"] = round(time.monotonic() - t0, 1)
    time.sleep(0.6)
    run.screenshot("claude-2-answer.png", shots)
    result["agents_during"] = claude_agents()

    send("Create a file named a.txt containing hi")
    asked = run.wait_for("[native] permission requested", 60)
    result["permission_requested"] = asked
    if asked:
        time.sleep(0.6)
        run.screenshot("claude-3-permission.png", shots)
        run.link("codeg://dev/permit?option=allow_once")
    result["tool_turn_over"] = turn_over(120)
    result["file_written"] = (workspace / "a.txt").exists()
    time.sleep(0.6)
    run.screenshot("claude-4-tool-done.png", shots)

    # An image goes with the prompt, and the agent says what it sees.
    icon = REPO / "src-tauri" / "icons" / "128x128.png"
    run.link("codeg://dev/attach?path=" + urllib.parse.quote(str(icon), safe=""))
    time.sleep(0.5)
    send("What is in this image? One short line.")
    result["image_turn_over"] = turn_over(120)
    time.sleep(0.6)
    run.screenshot("claude-4b-image.png", shots)

    send("Count from 1 to 300, one number per line.")
    time.sleep(4)
    run.screenshot("claude-5-streaming.png", shots)
    t0 = time.monotonic()
    run.link("codeg://dev/stop")
    result["stopped"] = turn_over(30)
    result["stop_ms"] = round((time.monotonic() - t0) * 1000)
    time.sleep(0.6)
    run.screenshot("claude-6-stopped.png", shots)
    result["memory_mb"] = run.memory_mb()

    run.kdo("windowclose")
    try:
        result["exit_code"] = run.proc.wait(15)
    except subprocess.TimeoutExpired:
        result["exit_code"] = "still running 15 s after the window closed"
    run.stop()
    time.sleep(1)
    result["agents_after_close"] = claude_agents()

    # A new launch: the tab comes back, its history comes from Claude
    # Code's own session file, and the next prompt picks the session up.
    again = Run("claude-reopen", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=240, data=data)
    result["reopened"] = again.wait_for("[native] conversation 1 turns=")
    line = next((l for l in again.text().splitlines() if "[native] conversation 1 turns=" in l), "")
    result["history"] = line.split("[native] conversation 1 ")[-1]
    again.find_window()
    time.sleep(0.8)
    result["agents_while_reading"] = claude_agents()
    again.screenshot("claude-7-reopened.png", shots)
    again.link("codeg://dev/send?text=" + urllib.parse.quote("What was the first thing I asked you? One short line."))
    result["resumed"] = again.wait_for("connected as", 90) and again.wait_for_count("[native] turn over", 1, 120)
    time.sleep(0.6)
    again.screenshot("claude-8-resumed.png", shots)
    again.kdo("windowclose")
    try:
        again.proc.wait(15)
    except subprocess.TimeoutExpired:
        pass
    again.stop()
    time.sleep(1)
    result["agents_at_the_end"] = claude_agents()
    return result


def refresh_hz() -> float:
    """The fastest refresh rate among the enabled outputs."""
    rates = [float(rate) for rate in re.findall(r"@(\d+(?:\.\d+)?)\*", ANSI.sub("", sh(["kscreen-doctor", "-o"])))]
    return max(rates, default=60.0)


def check_long() -> dict:
    if not (SESSION_DATA / "codeg.db").exists():
        subprocess.run([str(FAKE_AGENT_SETUP), str(SESSION_DATA), str(SESSION_WORKSPACE)],
                       capture_output=True, text=True, timeout=60, check=False)
    run = Run("long", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=60, data=SESSION_DATA)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    # A view to fill: a new conversation with the agent that is installed
    # nowhere, so that no agent process is part of the measurement.
    run.link("codeg://dev/new?folder=1&agent=custom:codeg-missing-agent")
    time.sleep(0.8)
    hz = refresh_hz()
    result: dict = {"refresh_hz": hz, "frame_budget_ms": round(1000 / hz, 1)}

    def bench(tag: str, runs_before: int) -> None:
        run.link("codeg://dev/bench?messages=5000&seconds=6")
        done = run.wait_for_count("[native] bench items=", runs_before + 1, 30)
        lines = [l for l in run.text().splitlines() if "[native] bench items=" in l]
        numbers = dict(re.findall(r"(\w+)=([\d.]+)", lines[-1])) if done and lines else {}
        result[tag] = {key: float(value) for key, value in numbers.items()}
        result[tag]["viewport"] = run.viewport().get("viewport", "?")

    bench("windowed", 0)
    run.kdo("windowstate", "--add", "MAXIMIZED")
    time.sleep(1.0)
    bench("maximized", 1)
    result["memory_mb"] = run.memory_mb()
    run.stop()
    return result


def check_terminal() -> dict:
    """A plain shell in the terminal panel: colours, wide characters, a
    full-screen program, and what it costs to sit there."""
    if not (SESSION_DATA / "codeg.db").exists():
        subprocess.run([str(FAKE_AGENT_SETUP), str(SESSION_DATA), str(SESSION_WORKSPACE)],
                       capture_output=True, text=True, timeout=60, check=False)
    shots = EVIDENCE / "phase4"
    run = Run("terminal", env=dict(os.environ, CODEG_NATIVE_DEV="1", WAYLAND_DEBUG="1"), seconds=60, data=SESSION_DATA)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    type_in = lambda text: run.link("codeg://dev/type?text=" + urllib.parse.quote(text, safe=""))
    # Children that are running. One that has ended and not been collected
    # is not counted: the core leaves the shell so when it exits by itself.
    shells = lambda: len([line for line in sh(["ps", "-o", "stat=", "--ppid", str(run.proc.pid)]).split() if not line.startswith("Z")])

    result: dict = {"children_before": shells()}
    # /bin/sh, not the user's own shell: its prompt says nothing about them.
    run.link("codeg://dev/terminal?shell=" + urllib.parse.quote("/bin/sh", safe=""))
    time.sleep(1.0)
    result["children_with_a_terminal"] = shells()
    # A prompt that says nothing about the user or the machine.
    type_in("PS1='$ '; clear\r")
    type_in("printf '\\033[31m红 red \\033[32m绿 green \\033[34m蓝 blue \\033[0m| 宽字符 wide | \\033[1mbold\\033[0m \\033[4munderline\\033[0m\\n'\r")
    type_in("ls --color=always /usr/share | head -8\r")
    type_in("for n in 1 2 3; do printf '%-6s|%-6s|\\n' 中文 ab; done\r")
    time.sleep(1.0)
    run.screenshot("1-terminal.png", shots)

    # The mouse dragged along the first line of output selects it (the
    # events of a drag, made inside the window).
    run.link("codeg://dev/terminal-select?row=1&from=0&to=17")
    result["selection_made"] = run.wait_for("terminal selection: ", 5)
    found = re.findall(r"terminal selection: (\d+) character", run.text())
    result["characters_selected"] = int(found[-1]) if found else None
    time.sleep(0.4)
    run.screenshot("1b-terminal-selected.png", shots)

    # A full-screen program takes the screen and gives it back.
    type_in("less /etc/os-release\r")
    time.sleep(1.0)
    run.screenshot("2-terminal-less.png", shots)
    type_in("q")
    time.sleep(0.5)

    # Sitting there with the cursor in it: nothing to draw.
    commits = lambda: len(re.findall(r"wl_surface[#@]\d+\.commit\(", run.text()))
    time.sleep(2)
    before = commits()
    result["cpu_percent_idle"] = run.cpu_percent(8)
    result["surface_commits_idle"] = commits() - before
    result["memory_mb"] = run.memory_mb()

    # The shell is told to go: the panel closes and the process is gone.
    type_in("exit\r")
    time.sleep(1.0)
    result["children_after_exit"] = shells()
    run.screenshot("3-terminal-closed.png", shots)

    # Two more: one closed by its button while a program runs in it, one
    # left open when the window closes. Neither leaves anything behind.
    for _ in range(2):
        run.link("codeg://dev/terminal?shell=" + urllib.parse.quote("/bin/sh", safe=""))
        time.sleep(0.6)
    type_in("sleep 300\r")
    time.sleep(0.5)
    result["children_with_two_terminals"] = shells()
    run.link("codeg://dev/close-terminal?index=1")
    time.sleep(1.0)
    result["children_after_closing_one"] = shells()
    pid = run.proc.pid
    run.kdo("windowclose")
    try:
        result["exit_code"] = run.proc.wait(10)
    except subprocess.TimeoutExpired:
        result["exit_code"] = "still running 10 s after the window closed"
    run.stop()
    time.sleep(0.5)
    # Their parent is gone; anything left would have been handed to init.
    result["shells_left_behind"] = len([line for line in sh(["ps", "-eo", "ppid=,args="]).splitlines()
                                        if "sleep 300" in line or line.split(None, 1)[0] == str(pid)])
    return result


class Refusing(http.server.BaseHTTPRequestHandler):
    """A git server that hands nothing to anyone: whatever is asked of it,
    it wants to know who is asking."""

    def do_GET(self):
        self.send_response(401)
        self.send_header("WWW-Authenticate", 'Basic realm="smoke"')
        self.send_header("Content-Length", "0")
        self.end_headers()

    def log_message(self, *args):
        pass


def check_changes() -> dict:
    """The changes panel beside a conversation, against a scratch
    repository with one file changed and one added."""
    data, repo = REPO / ".native-work" / "changes-data", REPO / ".native-work" / "changes-repo"
    shots = EVIDENCE / "phase4"
    for scratch in (data, repo):
        shutil.rmtree(scratch, ignore_errors=True)
    repo.mkdir(parents=True)
    git = lambda *args: subprocess.run(
        ["git", "-c", "user.name=smoke", "-c", "user.email=smoke@example.invalid", "-c", "commit.gpgsign=false", *args],
        cwd=repo, capture_output=True, text=True, timeout=30, check=True)
    git("init", "-q")
    (repo / "main.rs").write_text('fn main() {\n    let name = "world";\n    println!("hello, {name}");\n}\n')
    (repo / "README.md").write_text("# demo\n")
    git("add", ".")
    git("commit", "-q", "-m", "first")
    (repo / "README.md").write_text("# 演示\n\n一个用来看提交记录的仓库。\n")
    (repo / "lib.rs").write_text("pub fn done() {}\n")
    git("add", ".")
    git("commit", "-q", "-m", "docs: 说明改成中文\n\n顺手加了 lib.rs，里面只有一个空函数。")
    (repo / "lib.rs").write_text('pub fn done() {\n    println!("done");\n}\n')
    git("commit", "-q", "-am", "feat: done says so")
    (repo / "main.rs").write_text('fn main() {\n    let name = "世界";\n    println!("你好，{name}");\n    done();\n}\n')
    (repo / "notes.txt").write_text("新加的文件\n第二行\n")
    subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(repo)], capture_output=True, text=True, timeout=60, check=False)

    run = Run("changes", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=40, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    # A conversation in the repository's folder, with an agent that is
    # installed nowhere: nothing is started.
    run.link("codeg://dev/new?folder=1&agent=custom:codeg-missing-agent")
    time.sleep(0.6)
    run.link("codeg://dev/changes")
    time.sleep(1.5)
    run.screenshot("4-changes.png", shots)
    # The same change set side by side, and back.
    run.link("codeg://dev/diff-layout")
    time.sleep(0.8)
    run.screenshot("4-changes-side-by-side.png", shots)
    run.link("codeg://dev/diff-layout")
    time.sleep(0.4)
    # The repository's remotes, under the branch bar: two made-up ones, one
    # with a password in its address, which is not shown.
    git("remote", "add", "origin", "https://git.example.invalid/demo/demo.git")
    git("remote", "add", "backup", "https://someone:not-a-real-one@git.example.invalid/demo/backup.git")
    run.link("codeg://dev/remotes")
    time.sleep(1.0)
    run.screenshot("4-remotes.png", shots)
    # The commits of the same folder take the panel's place; one of them is opened.
    run.link("codeg://dev/log")
    run.wait_for("[native] log commits=")
    run.link("codeg://dev/commit?index=1")
    time.sleep(1.2)
    run.screenshot("4-log.png", shots)
    result = {"commits": run.number(r"\[native\] log commits=(\d+)"),
              "children": len(sh(["pgrep", "-P", str(run.proc.pid)]).split()), "memory_mb": run.memory_mb()}
    # A server that wants to know who is asking (it refuses everyone): a
    # fetch from it is not a failure but a form, in the panel.
    refuser = http.server.HTTPServer(("127.0.0.1", 0), Refusing)
    threading.Thread(target=refuser.serve_forever, daemon=True).start()
    git("remote", "set-url", "origin", f"http://127.0.0.1:{refuser.server_address[1]}/demo/demo.git")
    git("remote", "remove", "backup")
    # The commits are put away, and the panel of changes is shown again.
    run.link("codeg://dev/log")
    time.sleep(0.5)
    run.link("codeg://dev/changes")
    time.sleep(0.8)
    run.link("codeg://dev/fetch")
    result["asked_for_credentials"] = run.wait_for("[native] credentials asked for", 10)
    time.sleep(0.8)
    run.screenshot("4-credentials.png", shots)
    refuser.shutdown()
    run.stop()
    return result


def png(width: int, height: int) -> bytes:
    """A picture to look at: a colour gradient with a grid over it."""
    rows = b"".join(
        b"\0" + bytes(channel for x in range(width) for channel in (
            (40, 40, 48) if x % 32 == 0 or y % 32 == 0 else (255 * x // width, 255 * y // height, 160)))
        for y in range(height))
    chunk = lambda kind, data: (struct.pack(">I", len(data)) + kind + data
                                + struct.pack(">I", zlib.crc32(kind + data)))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def check_files() -> dict:
    """The files panel beside a conversation, against a scratch folder."""
    data, folder = REPO / ".native-work" / "files-data", REPO / ".native-work" / "files-folder"
    shots = EVIDENCE / "phase4"
    for scratch in (data, folder):
        shutil.rmtree(scratch, ignore_errors=True)
    (folder / "src" / "内部").mkdir(parents=True)
    (folder / ".git").mkdir()
    (folder / ".git" / "HEAD").write_text("ref: refs/heads/main\n")
    (folder / "Cargo.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\nedition = "2021"\n')
    (folder / "README.md").write_text("# 演示\n\n一个用来看文件面板的目录。\n\n- 目录在前，文件在后\n- `.git` 不列出\n")
    source = (
        "//! 入口：读一个名字，打个招呼。\n\nuse std::env;\n\n/// 招呼的对象，没给就是全世界。\n"
        'fn name() -> String {\n    env::args().nth(1).unwrap_or_else(|| "世界".to_string())\n}\n\n'
        'fn main() {\n    let name = name();\n    for round in 0..3 {\n        println!("第 {round} 次：你好，{name}！");\n    }\n}\n'
        + "".join(f"\n/// 第 {index} 个凑数的函数。\nfn filler_{index}() -> usize {{\n    {index} * 2\n}}\n" for index in range(40)))
    (folder / "src" / "main.rs").write_text(source)
    (folder / "src" / "内部" / "笔记.md").write_text("## 笔记\n\n中文路径下的文件。\n")
    (folder / "图.png").write_bytes(png(480, 320))
    (folder / "blob.bin").write_bytes(bytes(range(256)) * 4)
    (folder / "big.log").write_text("".join(f"{index:06d} 一行日志 a line of log\n" for index in range(40_000)))
    subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(folder)], capture_output=True, text=True, timeout=60, check=False)

    # PS1: the prompt of the shell a folder's command runs in says nothing
    # about the user or the machine.
    run = Run("files", env=dict(os.environ, CODEG_NATIVE_DEV="1", PS1="$ "), seconds=60, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    run.link("codeg://dev/new?folder=1&agent=custom:codeg-missing-agent")
    time.sleep(0.6)
    result: dict = {}

    def pick(path: str, expect: str) -> bool:
        before = run.count(expect)
        run.link("codeg://dev/file?path=" + urllib.parse.quote(path, safe=""))
        return run.wait_for_count(expect, before + 1, timeout=8)

    run.link("codeg://dev/files")
    result["tree"] = run.wait_for("[native] files rows=6", timeout=8)
    result["opened"] = pick("src", "[native] files rows=8") and pick("src/内部", "[native] files rows=9")
    time.sleep(0.4)
    run.screenshot("5-files-tree.png", shots)
    result["code"] = pick("src/main.rs", f"[native] file shown kind=code language=rust lines={len(source.splitlines())}")
    time.sleep(0.8)
    run.screenshot("5-files-code.png", shots)
    result["editor_idle_cpu_percent"] = run.cpu_percent(4)
    result["picture"] = pick("图.png", "[native] file shown kind=image")
    time.sleep(0.8)
    run.screenshot("5-files-picture.png", shots)
    result["too_long_for_the_editor"] = pick("big.log", "[native] file shown kind=plain lines=40000")
    time.sleep(0.8)
    run.screenshot("5-files-plain.png", shots)
    result["not_text"] = pick("blob.bin", "[native] file shown kind=binary")
    time.sleep(0.5)
    run.screenshot("5-files-refused.png", shots)

    # A Markdown file read as what it says.
    pick("README.md", "[native] file shown kind=code")
    run.link("codeg://dev/file-render")
    time.sleep(0.8)
    run.screenshot("5-files-markdown.png", shots)
    run.link("codeg://dev/file-render")

    # A file made editable: the header offers to save and to give up.
    pick("src/main.rs", "[native] file shown kind=code")
    run.link("codeg://dev/file-edit")
    time.sleep(0.8)
    run.screenshot("5-files-editing.png", shots)

    # The palette, with part of a file's name typed into it.
    run.link("codeg://dev/palette?query=main")
    time.sleep(1.2)
    run.screenshot("5-palette.png", shots)
    run.link("codeg://dev/palette")
    time.sleep(0.3)
    result["children"] = len(sh(["pgrep", "-P", str(run.proc.pid)]).split())
    result["memory_mb"] = run.memory_mb()

    # The folder's own commands: two kept, the boxes another is added
    # with, and one run in a terminal that starts in the folder.
    for name, line in (("构建", "echo built-in-$(basename \"$PWD\")"), ("测试", "echo tested")):
        run.link("codeg://dev/command?name=" + urllib.parse.quote(name, safe="") + "&line=" + urllib.parse.quote(line, safe=""))
        time.sleep(0.4)
    result["commands_kept"] = run.wait_for("[native] folder commands=2", 5)
    run.link("codeg://dev/command")
    time.sleep(0.6)
    run.screenshot("5-folder-commands.png", shots)
    run.link("codeg://dev/command")
    run.link("codeg://dev/command?run=0&shell=" + urllib.parse.quote("/bin/sh", safe=""))
    time.sleep(1.5)
    run.screenshot("5-folder-command-run.png", shots)
    result["children_with_the_command_run"] = len(sh(["pgrep", "-P", str(run.proc.pid)]).split())

    # Things said in passing: two of them over the foot of the sidebar,
    # gone by themselves a few seconds on, and nothing drawn after that.
    run.link("codeg://dev/say?text=" + urllib.parse.quote("已打开文件夹 files-folder", safe=""))
    run.link("codeg://dev/say?kind=failed&text=" + urllib.parse.quote("打开文件夹失败: /没有这个目录", safe=""))
    time.sleep(1.0)
    run.screenshot("5-said.png", shots)
    time.sleep(6.5)
    run.screenshot("5-said-gone.png", shots)
    result["cpu_percent_after_it_went"] = run.cpu_percent(4)
    run.stop()
    return result


def check_agents() -> dict:
    """The agents part of the settings page. Looks, and presses nothing:
    installing and removing act on the machine's real agents."""
    data, folder = REPO / ".native-work" / "agents-data", REPO / ".native-work" / "agents-folder"
    for scratch in (data, folder):
        shutil.rmtree(scratch, ignore_errors=True)
    folder.mkdir(parents=True)
    subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(folder)], capture_output=True, text=True, timeout=60, check=False)
    run = Run("agents", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=60, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    t0 = time.monotonic()
    run.link("codeg://dev/settings?section=agents")
    listed = run.wait_for("[native] agents listed=", timeout=40)
    result = {"listed": listed, "list_seconds": round(time.monotonic() - t0, 2),
              "agents": run.number(r"agents listed=(\d+)"), "installed": run.number(r"agents listed=\d+ installed=(\d+)")}
    time.sleep(0.6)
    # What is installed on this machine is the user's business: not into the repository.
    run.screenshot("agents-settings.png")
    result["idle_cpu_percent"] = run.cpu_percent(3)
    result["children"] = len(sh(["pgrep", "-P", str(run.proc.pid)]).split())
    run.stop()
    return result


def companions() -> int:
    """Companion programs serving this run's sessions (not the user's own app's)."""
    ours = set(running())
    count = 0
    for pid in sh(["pgrep", "-x", "codeg-mcp"]).split():
        try:
            args = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
        except OSError:
            continue
        if b"--parent-pid" in args and args[args.index(b"--parent-pid") + 1].decode() in ours:
            count += 1
    return count


def check_ask() -> dict:
    """An agent's questions, asked through the companion and answered in
    the window."""
    if not (BINARY.parent / "codeg-mcp").exists():
        return {"error": f"no codeg-mcp beside {BINARY.name}; run docs/native/tools/build.sh"}
    data, folder = REPO / ".native-work" / "ask-data", REPO / ".native-work" / "ask-workspace"
    shots = EVIDENCE / "phase4"
    for scratch in (data, folder):
        shutil.rmtree(scratch, ignore_errors=True)
    setup = subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(folder)], capture_output=True, text=True, timeout=60, check=False)
    made = dict(re.findall(r"(\w+)=(\S+)", setup.stdout))
    if "folder" not in made:
        return {"error": "the setup did not finish", "stderr": setup.stderr[-400:]}
    quote = lambda text: urllib.parse.quote(text, safe="")

    run = Run("ask", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=60, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    result: dict = {"listener_up": run.wait_for("[native] companion listener up", timeout=5)}
    run.link(f"codeg://dev/new?folder={made['folder']}&agent={made['agent']}")
    result["connected"] = run.wait_for("connected as")
    result["companions_before_it_is_used"] = companions()
    run.link("codeg://dev/send?text=" + quote("提问"))
    result["asked"] = run.wait_for("[native] question asked questions=2", timeout=10)
    result["companions_while_asking"] = companions()
    time.sleep(0.5)
    run.screenshot("7-question.png", shots)
    run.link("codeg://dev/answer?option=" + quote("重写"))
    time.sleep(0.3)
    run.link("codeg://dev/answer?option=" + quote("测试"))
    run.link("codeg://dev/answer?option=" + quote("示例"))
    time.sleep(0.5)
    run.screenshot("7-question-several.png", shots)
    run.link("codeg://dev/answer?confirm=1")
    result["answered"] = run.wait_for("[native] question answered declined=false answers=2", timeout=5)
    time.sleep(1.5)
    run.screenshot("7-question-answered.png", shots)
    # Notes for an agent at work: the tool for them is switched on at the
    # settings page, and a session opened after that is given it.
    run.link("codeg://dev/settings?section=collaboration")
    time.sleep(0.8)
    run.link("codeg://dev/tools?group=feedback")
    time.sleep(0.6)
    # The settings page lists what is installed on this machine: its
    # screenshots stay out of the repository.
    run.screenshot("tools-settings.png")
    run.link("codeg://dev/settings")
    sessions = run.count("connected as")
    run.link(f"codeg://dev/new?folder={made['folder']}&agent={made['agent']}")
    result["second_session"] = run.wait_for_count("connected as", sessions + 1, timeout=10)
    time.sleep(0.5)
    run.link("codeg://dev/send?text=" + quote("干活，听反馈"))
    time.sleep(1.0)
    run.link("codeg://dev/send?text=" + quote("先看 README 再动手"))
    result["note_left"] = run.wait_for("[native] note left", timeout=5)
    time.sleep(1.5)
    run.screenshot("8-note.png", shots)
    # Work handed to another agent: switched on the same way, then a third
    # session whose agent hands a question to another of itself.
    run.link("codeg://dev/settings?section=collaboration")
    time.sleep(0.6)
    run.link("codeg://dev/tools?group=delegation")
    time.sleep(0.6)
    run.link("codeg://dev/settings")
    sessions = run.count("connected as")
    run.link(f"codeg://dev/new?folder={made['folder']}&agent={made['agent']}")
    result["third_session"] = run.wait_for_count("connected as", sessions + 1, timeout=10)
    time.sleep(0.5)
    run.link("codeg://dev/send?text=" + quote("委托出去"))
    result["handed_on"] = run.wait_for("[native] handed on=1 ended=0", timeout=10)
    result["came_back"] = run.wait_for("[native] handed on=1 ended=1", timeout=15)
    time.sleep(1.0)
    run.screenshot("9-delegation.png", shots)
    result["children_before_closing"] = len(sh(["pgrep", "-P", str(run.proc.pid)]).split())
    run.stop()
    time.sleep(0.5)
    result["companions_after_closing"] = len(sh(["pgrep", "-x", "codeg-mcp", "-a"]).splitlines()) and companions()
    result["agents_after_closing"] = len(sh(["pgrep", "-f", str(data / "acp-binaries")]).split())
    return result


def check_attach() -> dict:
    """Files that go with a prompt: by `@` and by attaching."""
    data, folder = REPO / ".native-work" / "attach-data", REPO / ".native-work" / "attach-workspace"
    shots = EVIDENCE / "phase4"
    for scratch in (data, folder):
        shutil.rmtree(scratch, ignore_errors=True)
    (folder / "src" / "domain").mkdir(parents=True)
    (folder / "docs").mkdir()
    for name, body in (("src/main.rs", "fn main() {}\n"), ("src/remain.rs", "// 剩下的\n"), ("src/domain/mod.rs", "// 领域\n"),
                       ("docs/main-notes.md", "# 笔记\n"), ("docs/设计 (1).md", "# 设计\n"), ("README.md", "# demo\n")):
        (folder / name).write_text(body)
    setup = subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(folder)], capture_output=True, text=True, timeout=60, check=False)
    made = dict(re.findall(r"(\w+)=(\S+)", setup.stdout))
    if "folder" not in made:
        return {"error": "the setup did not finish", "stderr": setup.stderr[-400:]}
    quote = lambda text: urllib.parse.quote(text, safe="")

    run = Run("attach", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=60, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    run.link(f"codeg://dev/new?folder={made['folder']}&agent={made['agent']}")
    result: dict = {"connected": run.wait_for("connected as")}
    run.link("codeg://dev/compose?text=" + quote("对照 @ma"))
    result["folder_read"] = run.wait_for("[native] folder files for @: ", timeout=8)
    result["files_known"] = run.number(r"folder files for @: (\d+)")
    time.sleep(0.6)
    run.screenshot("10-mention.png", shots)
    run.link("codeg://dev/mention?index=0")
    run.link("codeg://dev/attach?path=" + quote(str(folder / "docs" / "设计 (1).md")))
    time.sleep(0.8)
    run.screenshot("10-attached.png", shots)
    run.link("codeg://dev/send?text=" + quote("对照 @src/main.rs 和设计文档"))
    time.sleep(1.5)
    run.screenshot("10-sent.png", shots)
    result["children"] = len(sh(["pgrep", "-P", str(run.proc.pid)]).split())
    run.stop()
    return result


def check_fonts() -> dict:
    """Fonts chosen on the settings page, seen in code, in the terminal
    and after a restart."""
    data, folder = REPO / ".native-work" / "fonts-data", REPO / ".native-work" / "fonts-folder"
    shots = EVIDENCE / "phase4"
    for scratch in (data, folder):
        shutil.rmtree(scratch, ignore_errors=True)
    folder.mkdir(parents=True)
    (folder / "main.rs").write_text(
        "//! 字号和字体跟着设置走。\n\nfn main() {\n    let greeting = \"你好, fonts\";\n"
        "    for round in 0..3 {\n        println!(\"{round}: {greeting} -> != >= 0O1lI\");\n    }\n}\n")
    subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(folder)], capture_output=True, text=True, timeout=60, check=False)
    # A monospace family this machine has, other than the one code starts in.
    have = {line.split(",")[0].strip() for line in sh(["fc-list", ":spacing=mono", "family"]).splitlines()}
    family = next((name for name in ("JetBrains Mono", "Fira Code", "Source Code Pro", "Cascadia Code",
                                     "DejaVu Sans Mono", "Liberation Mono") if name in have), None)
    env = dict(os.environ, CODEG_NATIVE_DEV="1", PS1="$ ")
    quote = lambda text: urllib.parse.quote(text, safe="")

    run = Run("fonts", env=env, seconds=60, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    run.link("codeg://dev/new?folder=1&agent=custom:codeg-missing-agent")
    time.sleep(0.6)
    run.link("codeg://dev/settings?section=appearance")
    time.sleep(1.0)
    result: dict = {"family": family}

    def choose(link: str, expect: str) -> bool:
        before = run.count(expect)
        run.link(link)
        return run.wait_for_count(expect, before + 1, timeout=8)

    result["interface_size"] = choose("codeg://dev/font?slot=interface&size=18", "[native] fonts interface=18px/default")
    result["terminal_size"] = choose("codeg://dev/font?slot=terminal&size=16", "terminal=16px/default")
    if family:
        result["editor_family"] = choose(f"codeg://dev/font?slot=editor&family={quote(family)}&size=16", "editor=16px/chosen")
    # A family that is not installed: nothing is applied, and the window lives.
    applied = run.count("[native] fonts ")
    run.link("codeg://dev/font?slot=interface&family=" + quote("No Such Family 4711"))
    time.sleep(1.0)
    result["unknown_family_refused"] = run.count("[native] fonts ") == applied and run.proc.poll() is None
    # Out of the repository, like every screenshot of the settings page.
    run.screenshot("fonts-settings.png")
    run.link("codeg://dev/settings")
    run.link("codeg://dev/files")
    run.wait_for("[native] files rows=", timeout=8)
    run.link("codeg://dev/file?path=main.rs")
    run.wait_for("[native] file shown kind=code", timeout=8)
    run.link("codeg://dev/terminal?shell=" + quote("/bin/sh"))
    time.sleep(1.0)
    run.link("codeg://dev/type?text=" + quote("echo 字体 fonts 0O1lI\r"))
    time.sleep(1.0)
    run.screenshot("6-fonts-in-use.png", shots)
    run.stop()

    # Started again: the choice is in force before anything is pressed.
    again = Run("fonts-again", env=env, seconds=30, data=data)
    wanted = "[native] fonts interface=18px/default editor=16px/" + ("chosen" if family else "default") + " terminal=16px/default"
    result["restored_after_restart"] = again.wait_for(wanted, timeout=10)
    again.find_window()
    time.sleep(1.0)
    again.screenshot("6-fonts-restarted.png", shots)
    again.stop()
    return result


def check_usage() -> dict:
    """The usage page, against made-up sessions under a home directory of
    its own: nothing of the user's is read."""
    data, home, work = (REPO / ".native-work" / name for name in ("usage-data", "usage-home", "usage-work"))
    shots = EVIDENCE / "phase4"
    for scratch in (data, home, work):
        shutil.rmtree(scratch, ignore_errors=True)
    projects = home / ".claude" / "projects"
    now = time.time()
    stamp = lambda ago: time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(now - ago))
    models = ["claude-sonnet-4-6", "claude-opus-4-6", "claude-haiku-4-6"]
    for index in range(24):
        cwd = work / ("前端" if index % 3 == 0 else "后端" if index % 3 == 1 else "文档")
        cwd.mkdir(parents=True, exist_ok=True)
        session, ago = f"usage-sess-{index:03d}", index * 86400 * 1.3 + 3600 * (index % 7)
        lines = [
            {"type": "user", "sessionId": session, "timestamp": stamp(ago + 60), "uuid": f"{session}-u", "cwd": str(cwd),
             "message": {"content": [{"type": "text", "text": f"第 {index} 个问题"}]}},
            {"type": "assistant", "sessionId": session, "timestamp": stamp(ago), "uuid": f"{session}-a",
             "message": {"model": models[index % len(models)], "content": [{"type": "text", "text": "答"}],
                         "usage": {"input_tokens": 800 + 37 * index, "output_tokens": 300 + 91 * (index % 5),
                                   "cache_creation_input_tokens": 1500 * (index % 4), "cache_read_input_tokens": 9000 + 2100 * (index % 6)}}},
        ]
        project = projects / str(cwd).replace("/", "-")
        project.mkdir(parents=True, exist_ok=True)
        (project / f"{session}.jsonl").write_text("".join(json.dumps(line, ensure_ascii=False) + "\n" for line in lines))
    run = Run("usage", ["--import"], env=dict(os.environ, CODEG_NATIVE_DEV="1", HOME=str(home)), seconds=60, data=data)
    result = {"imported": run.wait_for("[native] import ", timeout=30)}
    run.find_window()
    run.link("codeg://dev/usage")
    time.sleep(0.8)
    run.link("codeg://dev/usage?do=count")
    result["counted"] = run.wait_for("[native] usage counted", timeout=30)
    run.link("codeg://dev/usage?do=90")
    time.sleep(1.2)
    run.screenshot("6-usage.png", shots)
    result["children"] = len(sh(["pgrep", "-P", str(run.proc.pid)]).split())
    run.stop()
    return result


def check_automations() -> dict:
    """The automations page against the scripted agent: two are made, one
    of them is started by hand and runs with nobody at the window."""
    data, folder = REPO / ".native-work" / "automations-data", REPO / ".native-work" / "automations-folder"
    shots = EVIDENCE / "phase4"
    for scratch in (data, folder):
        shutil.rmtree(scratch, ignore_errors=True)
    folder.mkdir(parents=True)
    (folder / "README.md").write_text("# 演示\n")
    subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(folder)], capture_output=True, text=True, timeout=60, check=False)

    run = Run("automations", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=60, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    result: dict = {"engine": run.wait_for("[native] automation engine up", 5)}
    # Nothing is open yet: the welcome.
    time.sleep(0.8)
    run.screenshot("0-welcome.png", shots)
    make = lambda **fields: run.link("codeg://dev/automations?" + urllib.parse.urlencode(fields, quote_via=urllib.parse.quote))
    make(name="工作日晨间检查", prompt="which model? 看一下昨天的改动。", folder=1, agent="custom:codeg-fake-agent", cron="0 9 * * 1-5")
    time.sleep(0.5)
    make(name="问模型", prompt="which model?", folder=1, agent="custom:codeg-fake-agent")
    time.sleep(0.5)
    run.link("codeg://dev/automations")
    result["listed"] = run.wait_for("[native] automations=2", 8)
    time.sleep(0.8)
    run.screenshot("7-automations.png", shots)
    # The one made last is the one selected: started by hand.
    run.link("codeg://dev/automations?run=1")
    time.sleep(4.0)
    run.screenshot("7-automation-run.png", shots)
    result["agents_after_the_run"] = len(sh(["pgrep", "-f", "fake_agent.py"]).split())
    result["memory_mb"] = run.memory_mb()
    run.stop()
    return result


def check_groups() -> dict:
    """The sidebar's arrangement: folders gathered into groups, in colour."""
    data, root = REPO / ".native-work" / "groups-data", REPO / ".native-work" / "groups-folders"
    shots = EVIDENCE / "phase4"
    for scratch in (data, root):
        shutil.rmtree(scratch, ignore_errors=True)
    names = ("api", "web", "docs", "scratch")
    for name in names:
        (root / name).mkdir(parents=True)
    subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(root / names[0])], capture_output=True, text=True, timeout=60, check=False)

    run = Run("groups", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=40, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    for name in names[1:]:
        run.link("codeg://dev/open-folder?" + urllib.parse.urlencode({"path": str(root / name)}))
        time.sleep(0.4)
    result: dict = {"folders": run.wait_for("[native] sidebar folders=4", 8)}
    make = lambda **fields: run.link("codeg://dev/group?" + urllib.parse.urlencode(fields, quote_via=urllib.parse.quote))
    make(name="工作", folder="api", colour="blue")
    time.sleep(0.8)
    make(name="工作", folder="web")
    time.sleep(0.8)
    make(name="文档", folder="docs", colour="orange")
    # Until the toasts for the folders that were opened have gone.
    time.sleep(6.5)
    run.screenshot("3-groups.png", shots)
    result["panics"] = run.count("panicked")
    run.stop()
    return result


class Forge(http.server.BaseHTTPRequestHandler):
    """A Gitea that keeps one repository (`acme/app`) in memory and knows
    one token: enough of its API for the repository panel to read issues
    and pull requests, their comments, and to be answered."""

    TOKEN = "smoke-token"
    DIFF = """diff --git a/src/files.rs b/src/files.rs
index 1..2 100644
--- a/src/files.rs
+++ b/src/files.rs
@@ -40,4 +40,6 @@ fn read(dir: &Path) {
     let entries = list(dir);
-    let first = entries[0];
+    let Some(first) = entries.first() else {
+        return;
+    };
     show(first);
diff --git a/tests/empty.rs b/tests/empty.rs
new file mode 100644
--- /dev/null
+++ b/tests/empty.rs
@@ -0,0 +1,5 @@
+#[test]
+fn an_empty_folder_opens() {
+    let dir = tempdir();
+    open(dir.path());
+}
"""
    items: list[dict] = []
    asked: list[str] = []

    @classmethod
    def fill(cls) -> None:
        said = lambda number, author, body: {"id": 100 * number + len(body), "body": body, "user": {"login": author},
                                             "created_at": "2026-10-11T09:30:00Z", "updated_at": "2026-10-11T09:30:00Z"}
        cls.asked = []
        cls.items = [
            {"number": 7, "title": "空文件夹打开后崩溃", "open": True, "labels": [("bug", "d73a4a"), ("桌面端", "0e8a16")],
             "body": "打开一个**空文件夹**就崩。\n\n复现步骤：\n\n1. 新建一个空目录\n2. 在侧栏点「打开文件夹」\n3. 选它\n\n```\nthread 'main' panicked at files.rs:42\n```",
             "comments": [said(7, "alice", "我这边也能复现，是读目录时没处理空的情况。"), said(7, "bob", "修的时候顺手加一条测试吧。")]},
            {"number": 6, "title": "侧栏的文件夹希望能拖动排序", "open": True, "labels": [("enhancement", "a2eeef")], "body": "", "comments": []},
            {"number": 5, "title": "导出的 HTML 里代码块没有着色", "open": True, "labels": [("bug", "d73a4a")], "body": "", "comments": [said(5, "alice", "确认。")]},
            {"number": 4, "title": "终端里中文偶尔变成问号", "open": True, "labels": [], "body": "", "comments": []},
            {"number": 3, "title": "README 里的安装步骤过时了", "open": False, "labels": [("docs", "0075ca")], "body": "", "comments": []},
            {"number": 12, "title": "修复空文件夹崩溃", "open": True, "pull": (False, False), "labels": [("bug", "d73a4a")], "body": "关联 #7。", "comments": []},
            {"number": 11, "title": "WIP：文件夹拖动排序", "open": True, "pull": (False, True), "labels": [], "body": "", "comments": []},
            {"number": 10, "title": "文档：更新安装步骤", "open": False, "pull": (True, False), "labels": [("docs", "0075ca")], "body": "", "comments": []},
        ]

    @staticmethod
    def row(item: dict) -> dict:
        row = {"number": item["number"], "title": item["title"], "body": item["body"], "state": "open" if item["open"] else "closed",
               "comments": len(item["comments"]), "updated_at": "2026-10-12T08:15:00Z", "user": {"login": "alice"},
               "html_url": f"http://forge.invalid/acme/app/issues/{item['number']}",
               "labels": [{"id": at, "name": name, "color": colour} for at, (name, colour) in enumerate(item["labels"], 1)]}
        if "pull" in item:
            merged, draft = item["pull"]
            row.update(pull_request={"merged": merged, "draft": draft}, merged=merged, draft=draft)
        return row

    def answer(self, status: int, body, headers: dict | None = None) -> None:
        raw = json.dumps(body, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        for name, value in (headers or {}).items():
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(raw)

    def handle_one(self, method: str) -> None:
        if self.headers.get("Authorization") != f"token {self.TOKEN}":
            return self.answer(401, {"message": "token is required"})
        Forge.asked.append(f"{method} {self.path}")
        url = urllib.parse.urlsplit(self.path)
        query = dict(urllib.parse.parse_qsl(url.query))
        parts = url.path.removeprefix("/api/v1/").split("/")
        length = int(self.headers.get("Content-Length") or 0)
        sent = json.loads(self.rfile.read(length) or b"{}") if length else {}
        by_number = lambda number: next((item for item in Forge.items if str(item["number"]) == number), None)
        if (method, parts) == ("GET", ["user"]):
            return self.answer(200, {"login": "smoke", "avatar_url": None})
        if parts[:3] != ["repos", "acme", "app"]:
            return self.answer(404, {"message": "not found"})
        rest = parts[3:]
        if (method, rest) == ("GET", []):
            return self.answer(200, {"allow_merge_commits": True, "allow_squash_merge": True, "allow_rebase": True, "default_merge_style": "squash"})
        if (method, rest) == ("GET", ["labels"]):
            names = sorted({label for item in Forge.items for label in item["labels"]})
            return self.answer(200, [{"id": at, "name": name, "color": colour} for at, (name, colour) in enumerate(names, 1)], {"X-Total-Count": str(len(names))})
        if method == "GET" and rest[:1] == ["commits"] and rest[2:] == ["status"]:
            return self.answer(200, {"statuses": [
                {"id": 1, "status": "success", "context": "ci/build", "description": "41 秒"},
                {"id": 2, "status": "success", "context": "ci/clippy"},
                {"id": 3, "status": "pending", "context": "ci/test", "description": "正在跑"}]})
        if method == "GET" and len(rest) == 2 and rest[0] == "pulls" and rest[1].endswith(".diff"):
            raw = self.DIFF.encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            return self.wfile.write(raw)
        if method == "GET" and len(rest) == 3 and rest[0] == "pulls" and rest[2] == "files":
            return self.answer(200, [{"filename": "src/files.rs", "status": "modified", "additions": 3, "deletions": 1},
                                     {"filename": "tests/empty.rs", "status": "added", "additions": 5, "deletions": 0}])
        if method == "GET" and len(rest) == 2 and rest[0] == "pulls" and (item := by_number(rest[1])) and "pull" in item:
            return self.answer(200, self.row(item) | {
                "mergeable": True, "additions": 8, "deletions": 1, "changed_files": 2,
                "head": {"ref": "fix-empty-folder", "sha": "deadbee", "repo": {"full_name": "acme/app"}},
                "base": {"ref": "main", "sha": "cafe", "repo": {"full_name": "acme/app"}}})
        if (method, rest) == ("GET", ["issues"]):
            pulls, state = query.get("type") == "pulls", query.get("state", "open")
            found = [item for item in Forge.items if ("pull" in item) == pulls and (state == "all" or item["open"] == (state == "open"))
                     and query.get("q", "") in item["title"]]
            return self.answer(200, [self.row(item) for item in found], {"X-Total-Count": str(len(found))})
        if method == "GET" and len(rest) == 3 and rest[0] == "issues" and rest[2] == "comments" and (item := by_number(rest[1])):
            return self.answer(200, item["comments"])
        if method == "POST" and len(rest) == 3 and rest[0] == "issues" and rest[2] == "comments" and (item := by_number(rest[1])):
            comment = {"id": 9000 + len(Forge.asked), "body": sent.get("body", "").strip(), "user": {"login": "smoke"},
                       "created_at": "2026-10-13T10:00:00Z", "updated_at": "2026-10-13T10:00:00Z"}
            item["comments"].append(comment)
            return self.answer(201, comment)
        if method == "PATCH" and len(rest) == 2 and rest[0] in ("issues", "pulls") and (item := by_number(rest[1])):
            item["open"] = sent.get("state") == "open"
            return self.answer(200, self.row(item))
        self.answer(404, {"message": "not found"})

    def do_GET(self):
        self.handle_one("GET")

    def do_POST(self):
        self.handle_one("POST")

    def do_PATCH(self):
        self.handle_one("PATCH")

    def log_message(self, *args):
        pass


def check_forge() -> dict:
    """The repository panel against a forge of this script's own: an
    account is stored for it, the folder's issues are listed, one is
    opened with its comments, and the pull requests are listed."""
    data, repo = REPO / ".native-work" / "forge-data", REPO / ".native-work" / "forge-repo" / "app"
    shots = EVIDENCE / "phase4"
    for scratch in (data, repo.parent):
        shutil.rmtree(scratch, ignore_errors=True)
    repo.mkdir(parents=True)
    Forge.fill()
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Forge)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    address = f"http://127.0.0.1:{server.server_address[1]}"
    git = lambda *args: subprocess.run(["git", *args], cwd=repo, capture_output=True, text=True, timeout=30, check=True)
    git("init", "-q")
    git("remote", "add", "origin", f"{address}/acme/app.git")
    subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(repo)], capture_output=True, text=True, timeout=60, check=False)

    run = Run("forge", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=45, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    link = lambda what, **fields: run.link(f"codeg://dev/{what}?" + urllib.parse.urlencode(fields, quote_via=urllib.parse.quote))
    # Nothing was asked of the forge by starting up.
    result: dict = {"asked_before_the_panel": len(Forge.asked)}
    link("account", kind="gitea", server=address, token=Forge.TOKEN)
    result["account_stored"] = run.wait_for("[native] dev account stored=true", 10)
    asked_by_the_account = len(Forge.asked)
    run.link("codeg://dev/forge")
    result["listed"] = run.wait_for("[native] forge items=4", 10)
    link("forge", open=7)
    time.sleep(1.5)
    run.screenshot("8-forge.png", shots)
    link("forge", tab="prs", state="all")
    result["pull_requests"] = run.wait_for("[native] forge items=3", 10)
    time.sleep(0.8)
    run.screenshot("8-forge-prs.png", shots)
    # A pull request: its branches, checks and ways to merge; then its files, one unfolded.
    link("forge", open=12)
    time.sleep(1.5)
    run.screenshot("8-forge-pr.png", shots)
    link("forge", files=0)
    time.sleep(1.5)
    link("forge", files=0)
    time.sleep(0.8)
    run.screenshot("8-forge-pr-files.png", shots)
    # The form a task is made of an issue in. Nothing is made: the form is only looked at.
    link("forge", tab="issues", state="open")
    time.sleep(1.2)
    link("forge", open=7)
    time.sleep(1.2)
    link("forge", task=1)
    time.sleep(1.0)
    run.screenshot("8-forge-task.png", shots)
    result["written_by_looking"] = any(line.startswith(("POST", "PATCH")) for line in Forge.asked)
    # The panel's settings: looked at, and like every picture of settings, not kept with the evidence.
    link("forge", settings=1)
    time.sleep(1.2)
    run.screenshot("forge-settings.png")
    result["asked"] = sorted({line.split("?")[0] for line in Forge.asked[asked_by_the_account:]})
    result["token_in_log"] = Forge.TOKEN in run.text()
    result["panics"] = run.count("panicked")
    result["errors_logged"] = run.count(" ERROR ")
    run.stop()
    server.shutdown()
    return result


class ILink(http.server.BaseHTTPRequestHandler):
    """What WeChat's bots are spoken to through, as far as a channel uses
    it: one user, who writes what `inbox` holds, and what the bot sends."""
    TOKEN = "wx-smoke-token"
    inbox: list[str] = []
    sent: list[str] = []
    tokens: set[str] = set()

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(length) or b"null") or {}
        bearer = self.headers.get("Authorization", "")
        if bearer.startswith("Bearer "):
            ILink.tokens.add(bearer[len("Bearer "):])
        if self.path == "/ilink/bot/getupdates":
            # Asked with no cursor: the connection being checked or tried. Answered at once.
            first = not body.get("get_updates_buf")
            if not first and ILink.inbox:
                written = ILink.inbox.pop(0)
                reply = {"ret": 0, "get_updates_buf": "c2", "msgs": [{"message_type": 1, "from_user_id": "u1", "context_token": "ctx-1",
                                                                       "item_list": [{"type": 1, "text_item": {"text": written}}]}]}
            else:
                if not first:
                    time.sleep(0.25)
                reply = {"ret": 0, "get_updates_buf": "c1", "msgs": []}
        elif self.path == "/ilink/bot/sendmessage":
            ILink.sent.append(body["msg"]["item_list"][0]["text_item"]["text"])
            reply = {"ret": 0}
        else:
            reply = {"ret": -1, "errmsg": "no such path"}
        raw = json.dumps(reply).encode()
        try:
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
        except (BrokenPipeError, ConnectionResetError):
            pass  # A long poll still held when the application quit.

    def log_message(self, *args):
        pass


def check_channels() -> dict:
    """The chat channels against an iLink of this script's own: a WeChat
    channel spoken to there is made, connected, written a command to, and
    answers it. Nothing is asked of a real chat service."""
    data = REPO / ".native-work" / "channels-data"
    shutil.rmtree(data, ignore_errors=True)
    ILink.inbox, ILink.sent, ILink.tokens = [], [], set()
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), ILink)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    address = f"http://127.0.0.1:{server.server_address[1]}"

    run = Run("channels", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=40, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    link = lambda **fields: run.link("codeg://dev/channel?" + urllib.parse.urlencode(fields, quote_via=urllib.parse.quote))
    run.link("codeg://dev/settings?section=chat_channels")
    result: dict = {"listed_empty": run.wait_for("[native] chat channels=0 connected=0", 8)}
    # Started behind the window with nothing stored: nothing was asked of anyone.
    result["started_behind"] = "the chat channels were not started" not in run.text()
    result["asked_before_a_channel"] = len(ILink.tokens)
    link(name="微信冒烟", address=address, token=ILink.TOKEN)
    result["made"] = run.wait_for("[native] dev: chat channel made=true", 8)
    result["listed"] = run.wait_for("[native] chat channels=1 connected=0", 8)
    link(connect=1)
    result["connected"] = run.wait_for("[native] chat channels=1 connected=1", 10)
    ILink.inbox.append("/help")
    deadline = time.monotonic() + 10
    while not ILink.sent and time.monotonic() < deadline:
        time.sleep(0.1)
    result["answered"] = bool(ILink.sent) and ILink.sent[0].startswith("Codeg Bot Help")
    link(log=1)
    result["log"] = run.wait_for("[native] chat channel log lines=2", 8)
    time.sleep(0.8)
    # Like every picture of settings, looked at and not kept with the evidence.
    run.screenshot("channels-settings.png")
    for tab in ("commands", "events", "other"):
        link(tab=tab)
        time.sleep(0.8)
        run.screenshot(f"channels-{tab}.png")
    link(tab="channels", new=1)
    time.sleep(0.8)
    run.screenshot("channels-form.png")
    result["tokens_seen_by_the_service"] = sorted(ILink.tokens)
    result["token_in_log"] = ILink.TOKEN in run.text()
    result["panics"] = run.count("panicked")
    result["errors_logged"] = run.count(" ERROR ")
    run.stop()
    server.shutdown()
    return result


def check_tasks() -> dict:
    """The board of tasks against the scripted agent and a repository of
    its own: two tasks are made, and one is started, done in a worktree
    and comes up for review."""
    data, repo = REPO / ".native-work" / "tasks-data", REPO / ".native-work" / "tasks-repo"
    shots = EVIDENCE / "phase4"
    # With the worktrees of the tasks of an earlier run: one left behind is in the way of the next.
    for scratch in (data, repo, *repo.parent.glob("tasks-repo-task-*")):
        shutil.rmtree(scratch, ignore_errors=True)
    repo.mkdir(parents=True)
    git = lambda *args: subprocess.run(["git", *args], cwd=repo, capture_output=True, text=True, check=True)
    git("init", "-q", "-b", "main")
    for key, value in (("user.name", "smoke"), ("user.email", "smoke@example.invalid"), ("commit.gpgsign", "false")):
        git("config", key, value)
    (repo / "README.md").write_text("# 演示\n")
    git("add", ".")
    git("commit", "-q", "-m", "first")
    subprocess.run([str(FAKE_AGENT_SETUP), str(data), str(repo)], capture_output=True, text=True, timeout=60, check=False)

    run = Run("tasks", env=dict(os.environ, CODEG_NATIVE_DEV="1"), seconds=60, data=data)
    run.wait_for("[native] sidebar folders=")
    run.find_window()
    result: dict = {"engine": run.wait_for("[native] task engine up", 5)}
    make = lambda **fields: run.link("codeg://dev/tasks?" + urllib.parse.urlencode(fields, quote_via=urllib.parse.quote))
    make(title="把结果写进文件", prompt="落盘：把结果写进文件", folder=1, agent="custom:codeg-fake-agent")
    time.sleep(0.5)
    make(title="整理一下 README", prompt="which model? 顺便看看 README。", folder=1, agent="custom:codeg-fake-agent")
    time.sleep(0.5)
    run.link("codeg://dev/tasks")
    result["listed"] = run.wait_for("[native] tasks=2", 8)
    time.sleep(0.6)
    run.link("codeg://dev/tasks?start=1")
    result["reviewed"] = run.wait_for("[native] tasks=2 review=1", 20)
    time.sleep(1.2)
    run.screenshot("7-tasks.png", shots)
    # The same tasks as a list, and back.
    run.link("codeg://dev/tasks?list=1")
    time.sleep(0.8)
    run.screenshot("7-tasks-list.png", shots)
    run.link("codeg://dev/tasks?list=1")
    time.sleep(0.4)
    # The settings of tasks: looked at, and like every picture of settings, not kept with the evidence.
    run.link("codeg://dev/tasks?settings=1")
    time.sleep(1.0)
    run.screenshot("tasks-settings.png")
    run.link("codeg://dev/tasks")
    time.sleep(0.3)
    run.link("codeg://dev/tasks")
    time.sleep(0.8)
    result["worktrees"] = len(git("worktree", "list").stdout.strip().splitlines())
    result["folder_untouched"] = not (repo / "task-output.txt").exists()
    result["memory_mb"] = run.memory_mb()
    # A task that takes its time, watched while it is at work: the second
    # task is done first, then the slow one is started, and its conversation
    # opened. The view joins the session the engine has running.
    make(title="慢慢数", prompt="慢慢数", folder=1, agent="custom:codeg-fake-agent")
    time.sleep(0.5)
    run.link("codeg://dev/tasks?start=1")
    result["second_reviewed"] = run.wait_for("[native] tasks=3 review=2", 20)
    run.link("codeg://dev/tasks?start=1")
    time.sleep(2.0)
    run.link("codeg://session/3")
    result["joined_the_running_task"] = run.wait_for("joined=true", 8)
    time.sleep(1.2)
    run.screenshot("7-task-live.png", shots)
    run.stop()
    return result


def listing(root: Path) -> dict:
    """What a directory holds: each file's size and when it last changed."""
    found = {}
    for path in sorted(root.rglob("*")) if root.is_dir() else []:
        if path.is_file() and not path.is_symlink():
            stat = path.stat()
            found[str(path.relative_to(root))] = (stat.st_size, stat.st_mtime_ns)
    return found


def rows(database: Path, tables: tuple[str, ...]) -> dict:
    """How many rows each table has. Numbers only: what the rows say is not this script's to read."""
    with contextlib.closing(sqlite3.connect(f"file:{database}?mode=ro", uri=True)) as db:
        return {table: db.execute(f'select count(*) from "{table}"').fetchone()[0] for table in tables}


def check_installed() -> dict:
    """The build `install.sh` makes, started on a copy of the data the Tauri
    build has been keeping: that it opens that database (moving it to the
    shape this core wants), lists what is in it and leaves quietly. The
    directories themselves are only read, and are compared afterwards with
    what they were."""
    # What is installed, where something is: that has its companion beside
    # it, as the user's own runs do. Before the first install, the build.
    in_place = Path(os.environ.get("CODEG_PREFIX", Path.home() / ".local")) / "lib" / "codeg-native" / "codeg-native"
    binary = in_place if in_place.exists() else INSTALLED
    if not binary.exists():
        return {"error": f"{INSTALLED} is missing; run docs/native/tools/install.sh --build-only"}
    real = {"app.codeg": Path.home() / ".local" / "share" / "app.codeg", "dot-codeg": Path.home() / ".codeg"}
    lock = real["app.codeg"] / "codeg.db.lock"
    if lock.exists() and subprocess.run(["flock", "--nonblock", str(lock), "true"], check=False).returncode != 0:
        return {"error": "a Codeg is running on the real data; close it first"}
    before = {name: listing(path) for name, path in real.items()}
    scratch = REPO / ".native-work" / "dryrun"
    shutil.rmtree(scratch, ignore_errors=True)
    scratch.mkdir(parents=True)
    for name, path in real.items():
        if path.is_dir():
            shutil.copytree(path, scratch / name, symlinks=True)
        else:
            (scratch / name).mkdir()
    database = scratch / "app.codeg" / "codeg.db"
    counted = ("seaql_migrations", "folder", "conversation", "agent_setting")
    result: dict = {"binary": str(binary), "copied_files": {name: len(files) for name, files in before.items()}}
    if database.exists():
        result["rows_before"] = rows(database, counted)

    env = dict(os.environ, CODEG_HOME=str(scratch / "dot-codeg"), CODEG_NATIVE_DEV="1")
    run = Run("installed", env=env, seconds=10, data=scratch / "app.codeg", binary=binary)
    result["listed"] = run.wait_for("[native] sidebar folders=", 30)
    result["sidebar"] = next((l.split("[native] ")[-1] for l in run.text().splitlines() if "[native] sidebar folders=" in l), "")
    result["first_frame_ms"] = run.number(r"first frame after (\d+) ms")
    result["companion"] = "found" if run.wait_for("[native] companion service", 5) and "no codeg-mcp beside" not in run.text() else "missing"
    try:
        result["exit"] = run.proc.wait(25)
    except subprocess.TimeoutExpired:
        result["exit"] = "did not leave by itself"
    run.stop()
    result["panics"] = run.count("panicked")
    result["errors_logged"] = run.count(" ERROR ")
    result["rows_after"] = rows(database, counted)
    result["real_directories_untouched"] = before == {name: listing(path) for name, path in real.items()}
    return result


#: Checks that cost something and so only run when asked for by name.
OPT_IN = {"claude", "installed"}
#: Checks that measure the real displays, so mean nothing off-screen.
ON_DISPLAY = {"startup", "wayland", "geometry", "idle", "long"}

CHECKS = {"guard": check_guard, "instance": check_instance, "startup": check_startup,
          "wayland": check_wayland, "geometry": check_geometry, "idle": check_idle,
          "session": check_session, "long": check_long, "terminal": check_terminal, "changes": check_changes,
          "files": check_files, "attach": check_attach, "ask": check_ask, "fonts": check_fonts, "agents": check_agents, "usage": check_usage, "automations": check_automations, "tasks": check_tasks, "groups": check_groups, "forge": check_forge, "channels": check_channels, "claude": check_claude,
          "installed": check_installed}


def main() -> int:
    # Nothing these runs start may ask its questions on the desktop: a
    # desktop session names a program for git and ssh to ask passwords
    # through, which puts a dialog on the real screen and waits on it.
    for name in ("SSH_ASKPASS", "SSH_ASKPASS_REQUIRE", "GIT_ASKPASS"):
        os.environ.pop(name, None)
    offscreen = "--offscreen" in sys.argv[1:]
    named = [arg for arg in sys.argv[1:] if not arg.startswith("--")]
    if not BINARY.exists():
        print(f"{BINARY} is missing; run `cargo build --release` in native/ first")
        return 2
    if unknown := [name for name in named if name not in CHECKS]:
        print(f"no such check: {', '.join(unknown)}")
        return 2
    if offscreen:
        if wrong := [name for name in named if name in ON_DISPLAY]:
            print(f"{', '.join(wrong)}: measured against the real displays, not run off-screen")
            return 2
        # Whatever the user has open stays open, uncounted and untouched.
        FOREIGN.update(sh(["pgrep", "-x", APP_ID]).split())
    elif instances():
        print("a codeg-native is already running; close it first, or run with --offscreen")
        return 2
    elif not displays_on():
        print("the displays are asleep, so nothing would be drawn; wake them "
              "(`kscreen-doctor --dpms on`) and run this again, or run with --offscreen")
        return 2
    wanted = named or [name for name in CHECKS if name not in OPT_IN and not (offscreen and name in ON_DISPLAY)]
    screen = Offscreen() if offscreen else None
    if offscreen:
        # Kept apart from what was taken on the real displays.
        global EVIDENCE
        EVIDENCE = EVIDENCE / "offscreen"
    try:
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
        if leftover := running():
            print("leftover codeg-native processes; killing")
            sh(["kill", *leftover])
    finally:
        if screen:
            screen.stop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
