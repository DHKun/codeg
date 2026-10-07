#!/usr/bin/env python3
"""Drive a toolkit prototype through the checks in docs/native/TOOLKIT.md.

    harness.py <toolkit> <check> [<check> ...]
    harness.py gpui all

Checks:
  wayland    starts without DISPLAY; is not an X11 client; protocols it binds
  startup    process start to first frame, five runs
  idle       frames committed and CPU used while sitting still for a minute
  idle-unfocused  the same with nothing focused, so no caret blinks
  scroll     scripted scroll through 5000 messages, on each display
  stream     streamed reply while following the bottom
  scrollstream  scripted scroll while a reply streams in
  canvas     scripted pan and zoom over 500 nodes
  geometry   maximise, restore, tile, move to the other display; screenshots
  resize     frame pacing while the window is resized from outside
  ime        whether text-input-v3 is enabled and the caret rectangle reported
  paste      reading an image from the clipboard
  shots      screenshots of every screen
  term       btop, nvim and wide characters in the terminal
  overlay    layer-shell surface and empty input region
  size       binary size and shared libraries

Raw output goes to spikes/results/raw/ (ignored); summaries and screenshots
to spikes/results/<toolkit>/. Needs kdotool, spectacle, wl-copy.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

SPIKES = Path(__file__).resolve().parents[1]
RAW = SPIKES / "results" / "raw"
TOOLKITS = {
    "gpui": {"bin": "spike-gpui", "app_id": "codeg-spike-gpui"},
    "iced": {"bin": "spike-iced", "app_id": "codeg-spike-iced"},
    "egui": {"bin": "spike-egui", "app_id": "codeg-spike-egui"},
}
PROTOCOLS = [
    "wp_fractional_scale_manager_v1",
    "wp_viewporter",
    "zwp_text_input_manager_v3",
    "zwlr_layer_shell_v1",
    "zxdg_decoration_manager_v1",
    "wp_cursor_shape_manager_v1",
    "xdg_activation_v1",
    "wl_data_device_manager",
    "zwp_primary_selection_device_manager_v1",
    "xdg_wm_base",
]


def sh(cmd: list[str], timeout: float = 20, env: dict | None = None) -> str:
    try:
        return subprocess.run(
            cmd, capture_output=True, text=True, timeout=timeout, env=env, check=False
        ).stdout
    except (subprocess.TimeoutExpired, FileNotFoundError):
        return ""


class Spike:
    def __init__(self, name: str):
        self.name = name
        self.binary = SPIKES / "target" / "release" / TOOLKITS[name]["bin"]
        self.app_id = TOOLKITS[name]["app_id"]
        self.out = SPIKES / "results" / name
        self.out.mkdir(parents=True, exist_ok=True)
        RAW.mkdir(parents=True, exist_ok=True)

    def launch(self, args: list[str], tag: str, env: dict | None = None) -> "Run":
        return Run(self, args, tag, env)

    def bench(self, scenario: str, tag: str | None = None, extra: list[str] | None = None,
              during=None, timeout: float = 120) -> dict:
        tag = tag or scenario
        report = RAW / f"{self.name}-{tag}.json"
        report.unlink(missing_ok=True)
        run = self.launch(["--bench", scenario, "--report", str(report), *(extra or [])], tag)
        if during:
            during(run)
        run.wait(timeout)
        return json.loads(report.read_text()) if report.exists() else {"error": "no report"}


class Run:
    def __init__(self, spike: Spike, args: list[str], tag: str, env: dict | None):
        self.spike = spike
        self.log_path = RAW / f"{spike.name}-{tag}.log"
        self.log = open(self.log_path, "wb")
        self.proc = subprocess.Popen(
            [str(spike.binary), *args], stdout=self.log, stderr=self.log,
            stdin=subprocess.DEVNULL, env=env or dict(os.environ),
        )
        self.window: str | None = None

    def find_window(self, timeout: float = 10) -> str | None:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline and self.proc.poll() is None:
            found = sh(["kdotool", "search", "--class", self.spike.app_id]).split()
            if found:
                self.window = found[0]
                return self.window
            time.sleep(0.1)
        return None

    def kdo(self, *args: str) -> str:
        return sh(["kdotool", *args[:1], self.window, *args[1:]]) if self.window else ""

    def geometry(self) -> dict:
        text = self.kdo("getwindowgeometry")
        pos = re.search(r"Position:\s*(-?\d+),(-?\d+)", text)
        size = re.search(r"Geometry:\s*(\d+)x(\d+)", text)
        return {
            "x": int(pos.group(1)) if pos else None, "y": int(pos.group(2)) if pos else None,
            "w": int(size.group(1)) if size else None, "h": int(size.group(2)) if size else None,
        }

    def screenshot(self, path: Path) -> None:
        self.kdo("windowactivate")
        time.sleep(0.4)
        sh(["spectacle", "-b", "-n", "-a", "-o", str(path)], timeout=20)

    def last_report(self) -> dict:
        """What the prototype last said about its own viewport and scale."""
        self.log.flush()
        lines = [l for l in self.text().splitlines() if l.startswith("[spike] toolkit=")]
        if not lines:
            return {}
        fields = dict(re.findall(r"(\w+)=(\S+)", lines[-1]))
        return {k: fields.get(k) for k in ("viewport", "scale", "maximized")}

    def text(self) -> str:
        return self.log_path.read_text(errors="replace")

    def wait(self, timeout: float = 60) -> int | None:
        try:
            return self.proc.wait(timeout)
        except subprocess.TimeoutExpired:
            self.stop()
            return None

    def stop(self) -> None:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        self.log.close()


def outputs() -> list[dict]:
    """Enabled displays with their logical geometry, primary first."""
    data = json.loads(sh(["kscreen-doctor", "-j"]) or "{}")
    found = []
    for out in data.get("outputs", []):
        if not out.get("enabled"):
            continue
        scale = out.get("scale", 1)
        size = out.get("size", {})
        pos = out.get("pos", {})
        mode = next((m for m in out.get("modes", []) if m.get("id") == out.get("currentModeId")), {})
        found.append({
            "name": out.get("name"), "priority": out.get("priority", 99), "scale": scale,
            "x": pos.get("x", 0), "y": pos.get("y", 0),
            "w": round(size.get("width", 0) / scale), "h": round(size.get("height", 0) / scale),
            "hz": round(mode.get("refreshRate", 0)),
        })
    return sorted(found, key=lambda o: o["priority"])


def frames_line(report: dict) -> str:
    f = report.get("frames", {})
    return (f"{f.get('fps')} fps, p50 {f.get('p50_ms')} / p95 {f.get('p95_ms')} / "
            f"p99 {f.get('p99_ms')} / max {f.get('max_ms')} ms, "
            f"missed@170Hz {f.get('missed_170hz_percent')}%, >16.7ms {f.get('over_16ms')}")


# --------------------------------------------------------------------------
# Checks
# --------------------------------------------------------------------------


def check_wayland(spike: Spike) -> dict:
    env = {k: v for k, v in os.environ.items() if k != "DISPLAY"}
    env["WAYLAND_DEBUG"] = "1"
    run = spike.launch(["--exit-after", "4"], "wayland", env)
    window = run.find_window()
    x11 = spike.app_id in sh(["xlsclients", "-l"]) or TOOLKITS[spike.name]["bin"] in sh(["xlsclients"])
    run.wait(20)
    text = run.text()
    bound = sorted(set(re.findall(r'bind\(\d+, "([a-z0-9_]+)"', text)))
    return {
        "starts_without_DISPLAY": window is not None,
        "is_x11_client": x11,
        "protocols": {name: name in bound for name in PROTOCOLS},
        "all_bound": bound,
    }


def check_startup(spike: Spike) -> dict:
    runs = [spike.bench("startup", f"startup{i}") for i in range(5)]
    first = sorted(r.get("first_frame_ms", 0) for r in runs)
    return {
        "first_frame_ms": [r.get("first_frame_ms") for r in runs],
        "content_ready_ms": [r.get("content_ready_ms") for r in runs],
        "first_frame_ms_median": first[len(first) // 2],
        "pss_mb": runs[-1].get("process", {}).get("pss_mb"),
        "rss_mb": runs[-1].get("process", {}).get("rss_mb"),
        "threads": runs[-1].get("process", {}).get("threads"),
        "scale_factor": runs[-1].get("scale_factor"),
        "renderer": runs[-1].get("renderer"),
    }


def check_idle(spike: Spike, focused: bool = True) -> dict:
    """Sixty seconds of nothing. With the composer focused its caret blinks,
    which is the honest resting state of a chat window; without focus there
    should be no reason to draw at all."""
    env = dict(os.environ)
    env["WAYLAND_DEBUG"] = "1"
    tag = "idle" if focused else "idle-unfocused"
    report = RAW / f"{spike.name}-{tag}.json"
    report.unlink(missing_ok=True)
    extra = [] if focused else ["--no-focus"]
    run = spike.launch(["--bench", "idle", "--report", str(report), *extra], tag, env)
    run.wait(120)
    text = run.text()
    span = text.split("[spike] idle-span-begin", 1)[-1].split("[spike] idle-span-end", 1)[0]
    data = json.loads(report.read_text()) if report.exists() else {}
    return {
        "seconds": 60,
        "surface_commits": len(re.findall(r"wl_surface[#@]\d+\.commit\(", span)),
        "frame_callbacks_requested": len(re.findall(r"wl_surface[#@]\d+\.frame\(", span)),
        "cpu_ms": data.get("span_cpu_ms"),
        "cpu_percent": round(data.get("span_cpu_ms", 0) / 600, 3),
        "pss_mb": data.get("process", {}).get("pss_mb"),
    }


def moving_to(output: dict):
    def during(run: Run) -> None:
        if run.find_window():
            run.kdo("windowmove", str(output["x"] + 60), str(output["y"] + 60))
    return during


def check_motion(spike: Spike, scenario: str) -> dict:
    result = {}
    for output in outputs():
        report = spike.bench(scenario, f"{scenario}-{output['name']}", ["--settle", "4"],
                             during=moving_to(output))
        result[f"{output['name']}@{output['hz']}Hz"] = {
            "frames": report.get("frames"),
            "summary": frames_line(report),
            "pss_mb": report.get("process", {}).get("pss_mb"),
            "scale_factor": report.get("scale_factor"),
        }
    return result


def check_geometry(spike: Spike) -> dict:
    run = spike.launch(["--exit-after", "40"], "geometry")
    if not run.find_window():
        run.stop()
        return {"error": "window not found"}
    time.sleep(1.5)
    steps = {}

    def record(step: str) -> None:
        time.sleep(1.2)
        run.screenshot(spike.out / f"geometry-{step}.png")
        steps[step] = {"window": run.geometry(), "app": run.last_report()}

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
        run.kdo("windowstate", "--remove", "MAXIMIZED")
        home = displays[0]
        run.kdo("windowmove", str(home["x"] + 80), str(home["y"] + 80))
    run.kdo("windowsize", "50%", "100%")
    run.kdo("windowmove", "0", "0")
    record("6-tiled-left")
    run.stop()
    return steps


def check_resize(spike: Spike) -> dict:
    def during(run: Run) -> None:
        if not run.find_window():
            return
        time.sleep(3.5)
        sizes = [(900, 600), (1400, 900), (1000, 700), (1600, 1000), (800, 560), (1280, 800)]
        end = time.monotonic() + 8
        i = 0
        while time.monotonic() < end and run.proc.poll() is None:
            w, h = sizes[i % len(sizes)]
            run.kdo("windowsize", str(w), str(h))
            i += 1
            time.sleep(0.15)

    report = spike.bench("frames", "resize", ["--settle", "3", "--exit-after", "8"], during=during)
    text = (RAW / f"{spike.name}-resize.log").read_text(errors="replace")
    errors = [l for l in text.splitlines() if re.search(r"(?i)error|panic|lost|outdated|timeout", l)
              and not l.startswith("[spike]")]
    return {"summary": frames_line(report), "frames": report.get("frames"), "log_errors": errors[:10]}


def check_ime(spike: Spike) -> dict:
    env = dict(os.environ)
    env["WAYLAND_DEBUG"] = "1"
    run = spike.launch(["--exit-after", "6"], "ime", env)
    if run.find_window():
        run.kdo("windowactivate")
    run.wait(30)
    text = run.text()
    rect = re.findall(r"zwp_text_input_v3[#@]\d+\.set_cursor_rectangle\(([-\d, ]+)\)", text)
    return {
        "binds_text_input_v3": 'bind' in text and '"zwp_text_input_manager_v3"' in text,
        "enable_calls": len(re.findall(r"zwp_text_input_v3[#@]\d+\.enable\(", text)),
        "cursor_rectangles": len(rect),
        "last_cursor_rectangle": rect[-1] if rect else None,
        "content_type_set": bool(re.search(r"zwp_text_input_v3[#@]\d+\.set_content_type", text)),
        "enter_events": len(re.findall(r"zwp_text_input_v3[#@]\d+\.enter\(", text)),
    }


def check_paste(spike: Spike) -> dict:
    # Save what is on the clipboard, put a PNG there, restore afterwards.
    types = sh(["wl-paste", "-l"]).split()
    saved = None
    if any(t.startswith("text/plain") for t in types):
        saved = ("text/plain", subprocess.run(["wl-paste", "-n"], capture_output=True).stdout)
    elif "image/png" in types:
        saved = ("image/png", subprocess.run(["wl-paste", "-t", "image/png"], capture_output=True).stdout)
    png = RAW / "paste-sample.png"
    sh(["magick", "-size", "320x200", "gradient:#3b82f6-#f59e0b", str(png)])
    with open(png, "rb") as handle:
        subprocess.run(["wl-copy", "-t", "image/png"], stdin=handle, check=False)
    run = spike.launch(["--paste", "--exit-after", "5"], "paste")
    if run.find_window():
        run.kdo("windowactivate")
        time.sleep(2.5)
        run.screenshot(spike.out / "paste.png")
    run.wait(20)
    if saved:
        subprocess.run(["wl-copy", "-t", saved[0]], input=saved[1], check=False)
    else:
        sh(["wl-copy", "--clear"])
    lines = [l for l in run.text().splitlines() if l.startswith("[spike] pasted-image")]
    return {"log": lines[-1] if lines else None, "png_bytes": png.stat().st_size}


def check_shots(spike: Spike) -> dict:
    taken = {}
    for screen in ("chat", "markdown", "code", "canvas"):
        run = spike.launch(["--screen", screen, "--exit-after", "8"], f"shot-{screen}")
        if run.find_window():
            time.sleep(2.5)
            path = spike.out / f"screen-{screen}.png"
            run.screenshot(path)
            taken[screen] = path.name
        run.stop()
    return taken


def check_term(spike: Spike) -> dict:
    cases = {
        # htop and vim are not installed on the target machine; btop and nvim
        # are, and ask at least as much of a terminal (truecolor, box drawing,
        # braille graphs, the alternate screen).
        "btop": ["--term-cmd", "btop"],
        "nvim": ["--term-cmd", "nvim -u NONE", "--term-keys", "ihello 中文宽字符 wide chars ✓\\e:set number\\r"],
        "wide": ["--term-cmd",
                 "printf 'ascii |abcdefgh|\\n中文 |一二三四|\\nmixed|a一b二c三|\\nemoji|🎉🚀✅🐛|\\n\\033[31mred\\033[32mgreen\\033[1;34mbold-blue\\033[0m\\n'; sleep 8"],
    }
    taken = {}
    for name, extra in cases.items():
        run = spike.launch(["--screen", "term", "--exit-after", "8", *extra], f"term-{name}")
        if run.find_window():
            time.sleep(3.0)
            path = spike.out / f"term-{name}.png"
            run.screenshot(path)
            taken[name] = path.name
        run.stop()
    return taken


def check_overlay(spike: Spike) -> dict:
    result = {}
    for mode in ("through", "solid"):
        env = dict(os.environ)
        env["WAYLAND_DEBUG"] = "1"
        run = spike.launch(["--screen", "overlay", "--overlay", mode, "--exit-after", "5"],
                           f"overlay-{mode}", env)
        run.wait(30)
        text = run.text()
        result[mode] = {
            "layer_surface_created": bool(re.search(r"zwlr_layer_shell_v1[#@]\d+\.get_layer_surface", text)),
            "set_input_region_calls": len(re.findall(r"wl_surface[#@]\d+\.set_input_region\(", text)),
            "app_log": [l for l in text.splitlines() if l.startswith("[spike] overlay")][:3],
        }
    return result


def check_size(spike: Spike) -> dict:
    libs = [l.split()[0] for l in sh(["ldd", str(spike.binary)]).splitlines() if "=>" in l]
    return {
        "binary_mb": round(spike.binary.stat().st_size / 2**20, 1),
        "shared_libraries": len(libs),
        "links_gtk_or_webkit": [l for l in libs if re.search(r"gtk|webkit|Qt", l)],
        "links_x11": [l for l in libs if re.search(r"libX|libxcb", l)],
    }


CHECKS = {
    "wayland": check_wayland,
    "startup": check_startup,
    "idle": check_idle,
    "idle-unfocused": lambda s: check_idle(s, focused=False),
    "scroll": lambda s: check_motion(s, "scroll"),
    "stream": lambda s: check_motion(s, "stream"),
    "scrollstream": lambda s: check_motion(s, "scrollstream"),
    "canvas": lambda s: check_motion(s, "canvas"),
    "geometry": check_geometry,
    "resize": check_resize,
    "ime": check_ime,
    "paste": check_paste,
    "shots": check_shots,
    "term": check_term,
    "overlay": check_overlay,
    "size": check_size,
}


def main() -> int:
    if len(sys.argv) < 3 or sys.argv[1] not in TOOLKITS:
        print(__doc__)
        return 2
    spike = Spike(sys.argv[1])
    if not spike.binary.exists():
        print(f"{spike.binary} is missing; build it with `cargo build --release` first")
        return 2
    wanted = list(CHECKS) if sys.argv[2:] == ["all"] else sys.argv[2:]
    summary_path = spike.out / "summary.json"
    summary = json.loads(summary_path.read_text()) if summary_path.exists() else {}
    for name in wanted:
        if name not in CHECKS:
            print(f"unknown check {name!r}")
            continue
        print(f"== {spike.name}: {name}", flush=True)
        try:
            summary[name] = CHECKS[name](spike)
        except Exception as error:  # keep going; one broken check is a finding
            summary[name] = {"error": repr(error)}
        print(json.dumps(summary[name], indent=2, ensure_ascii=False), flush=True)
        summary_path.write_text(json.dumps(summary, indent=2, ensure_ascii=False))
    leftovers = sh(["pgrep", "-x", TOOLKITS[spike.name]["bin"]]).split()
    if leftovers:
        print(f"leftover processes: {leftovers}; killing")
        sh(["pkill", "-x", TOOLKITS[spike.name]["bin"]])
    return 0


if __name__ == "__main__":
    sys.exit(main())
