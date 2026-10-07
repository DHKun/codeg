#!/usr/bin/env python3
"""Print the measured rows of the comparison table in docs/native/TOOLKIT.md
from spikes/results/<toolkit>/summary.json.

    python3 spikes/harness/table.py
"""
import json
from pathlib import Path

SPIKES = Path(__file__).resolve().parents[1]
TOOLKITS = ["gpui", "iced", "egui"]


def load(name: str) -> dict:
    path = SPIKES / "results" / name / "summary.json"
    return json.loads(path.read_text()) if path.exists() else {}


def cell(value) -> str:
    return "—" if value is None else str(value)


def motion(summary: dict, check: str) -> str:
    parts = []
    for output, data in (summary.get(check) or {}).items():
        frames = data.get("frames") or {}
        parts.append(
            f"{output.split('@')[0]}：{frames.get('fps')} fps，p95 {frames.get('p95_ms')} ms，"
            f"p99 {frames.get('p99_ms')} ms，丢帧 {frames.get('missed_170hz_percent')}%"
        )
    return "<br>".join(parts) or "—"


def idle(summary: dict, check: str) -> str:
    data = summary.get(check) or {}
    if not data:
        return "—"
    return f"提交 {data.get('surface_commits')} 帧，CPU {data.get('cpu_percent')}%"


def main() -> None:
    data = {name: load(name) for name in TOOLKITS}
    rows = [
        ("去掉 `DISPLAY` 能启动", lambda s: "是" if (s.get("wayland") or {}).get("starts_without_DISPLAY") else "否"),
        ("是 X11 客户端", lambda s: "是" if (s.get("wayland") or {}).get("is_x11_client") else "否"),
        ("收到的缩放值", lambda s: cell((s.get("startup") or {}).get("scale_factor"))),
        ("渲染器", lambda s: cell((s.get("startup") or {}).get("renderer"))),
        ("首帧（5 次，毫秒）", lambda s: " / ".join(str(int(v)) for v in (s.get("startup") or {}).get("first_frame_ms", []))),
        ("首帧中位数", lambda s: f"{int((s.get('startup') or {}).get('first_frame_ms_median', 0))} ms"),
        ("载入 5000 条后的内存（PSS）", lambda s: f"{(s.get('startup') or {}).get('pss_mb')} MB"),
        ("线程数", lambda s: cell((s.get("startup") or {}).get("threads"))),
        ("空闲 60 秒，输入框有焦点", lambda s: idle(s, "idle")),
        ("空闲 60 秒，无焦点", lambda s: idle(s, "idle-unfocused")),
        ("滚动 5000 条", lambda s: motion(s, "scroll")),
        ("流式追加并跟随底部", lambda s: motion(s, "stream")),
        ("边滚动边流式追加", lambda s: motion(s, "scrollstream")),
        ("画布 500 节点平移缩放", lambda s: motion(s, "canvas")),
        ("外部连续改窗口大小", lambda s: cell((s.get("resize") or {}).get("summary"))),
        ("绑定 text-input-v3", lambda s: "是" if (s.get("ime") or {}).get("binds_text_input_v3") else "否"),
        ("聚焦时启用输入法并上报光标矩形", lambda s: f"enable {(s.get('ime') or {}).get('enable_calls')} 次，矩形 {(s.get('ime') or {}).get('last_cursor_rectangle')}"),
        ("从剪贴板读图片", lambda s: cell((s.get("paste") or {}).get("log")).replace("[spike] pasted-image ", "")),
        ("浮层走 layer-shell", lambda s: "是" if ((s.get("overlay") or {}).get("through") or {}).get("layer_surface_created") else "否"),
        ("穿透模式设置了输入区域", lambda s: "是" if ((s.get("overlay") or {}).get("through") or {}).get("set_input_region_calls") else "否"),
        ("release 二进制", lambda s: f"{(s.get('size') or {}).get('binary_mb')} MB"),
        ("链接的 X11 库", lambda s: ", ".join((s.get("size") or {}).get("links_x11", [])) or "无"),
    ]
    print("| 项目 | " + " | ".join(TOOLKITS) + " |")
    print("|---|" + "---|" * len(TOOLKITS))
    for label, pick in rows:
        print(f"| {label} | " + " | ".join(pick(data[name]) for name in TOOLKITS) + " |")


if __name__ == "__main__":
    main()
