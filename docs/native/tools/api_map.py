#!/usr/bin/env python3
"""Generate docs/native/PARITY_API.md: the backend surface the web UI uses.

For every exported function in src/lib/api.ts this lists the backend command
it calls, where that command lives in src-tauri, whether it can be called
without Tauri, and which parts of the UI use it. Re-run after merging
upstream:

    python3 docs/native/tools/api_map.py            # rewrite the file
    python3 docs/native/tools/api_map.py --check    # exit 1 if it is stale

Standard library only.
"""

from __future__ import annotations

import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
API_TS = REPO / "src" / "lib" / "api.ts"
RUST_SRC = REPO / "src-tauri" / "src"
WEB_SRC = REPO / "src"
OUT = REPO / "docs" / "native" / "PARITY_API.md"

EXPORT_FN = re.compile(r"^export (?:async )?function (\w+)", re.M)
CALL = re.compile(r"\.call(?:<[^()]*?>)?\(\s*[\"']([a-z0-9_]+)[\"']")
SECTION = re.compile(r"^// (?:[─\-=]{2,} ?)?([A-Za-z].*?)(?: ?[─\-=]{2,})?\s*$")
RULE = re.compile(r"^// ?[─\-=]{6,}\s*$")
COMMAND_ATTR = re.compile(
    r"^\s*#\[(cfg_attr\(feature = \"tauri-runtime\", tauri::command[^\]]*\)"
    r"|tauri::command[^\]]*)\]"
)
FN_DECL = re.compile(r"^\s*pub(?:\([a-z]+\))? (?:async )?fn (\w+)")
ANY_FN = re.compile(r"\bfn (\w+)\s*[(<]")
ROUTE = re.compile(r"\.route\(\s*\"(/[^\"]*)\"")
EVENT_LITERAL = re.compile(r"\"([a-z][a-z0-9-]*://[a-z0-9/_{}-]+)\"")
# Schemes that look like event channels but are URLs, links or test fixtures.
NOT_EVENTS = (
    "http://", "https://", "file://", "ws://", "wss://", "tauri://", "codeg://",
    "codeg-doc://", "clipboard://", "vscode://", "zed://",
)
IDENT = re.compile(r"[A-Za-z_]\w*")


def rel(path: Path) -> str:
    return path.relative_to(REPO).as_posix()


def parse_api() -> list[dict]:
    """Exported functions of api.ts with their section and backend commands."""
    text = API_TS.read_text(encoding="utf-8")
    lines = text.split("\n")

    # Section headings: a short one-line `//` comment standing on its own, or
    # the title line between two rules.
    section_at: dict[int, str] = {}
    for i, line in enumerate(lines):
        if not line.startswith("// ") or RULE.match(line):
            continue
        match = SECTION.match(line)
        if not match:
            continue
        title = match.group(1).strip()
        before = lines[i - 1] if i else ""
        after = lines[i + 1] if i + 1 < len(lines) else ""
        # The first line under a rule is a title, however many lines follow it.
        boxed = bool(RULE.match(before))
        decorated = bool(re.search(r"[─\-=]{2,}", line))
        alone = before.strip() == "" and after.strip() == ""
        prose = "`" in title or title.endswith((",", ";"))
        if (boxed or decorated or alone) and not prose and len(title.split()) <= 8:
            section_at[i] = title.rstrip(".")

    offsets = [0]
    for line in lines:
        offsets.append(offsets[-1] + len(line) + 1)

    def line_of(pos: int) -> int:
        lo, hi = 0, len(offsets) - 1
        while lo < hi:
            mid = (lo + hi + 1) // 2
            if offsets[mid] <= pos:
                lo = mid
            else:
                hi = mid - 1
        return lo

    matches = list(EXPORT_FN.finditer(text))
    functions = []
    for index, match in enumerate(matches):
        end = matches[index + 1].start() if index + 1 < len(matches) else len(text)
        body = text[match.start() : end]
        line_no = line_of(match.start())
        section = "(file head)"
        for at in sorted(section_at):
            if at <= line_no:
                section = section_at[at]
            else:
                break
        functions.append(
            {
                "name": match.group(1),
                "line": line_no + 1,
                "section": section,
                "commands": list(dict.fromkeys(CALL.findall(body))),
            }
        )
    return functions


def parse_rust() -> tuple[dict, dict, set, dict]:
    """Commands, `_core` functions, routes and event channels in src-tauri."""
    commands: dict[str, dict] = {}
    core_fns: dict[str, str] = {}
    routes: set[str] = set()
    events: dict[str, set[str]] = defaultdict(set)

    for path in sorted(RUST_SRC.rglob("*.rs")):
        text = path.read_text(encoding="utf-8", errors="replace")
        lines = text.split("\n")
        for name in ANY_FN.findall(text):
            if name.endswith("_core"):
                core_fns.setdefault(name, rel(path))
        for channel in EVENT_LITERAL.findall(text):
            if not channel.startswith(NOT_EVENTS):
                events[channel].add(rel(path))
        if path.name == "router.rs":
            routes.update(ROUTE.findall(text))
        for i, line in enumerate(lines):
            attr = COMMAND_ATTR.match(line)
            if not attr:
                continue
            for j in range(i + 1, min(i + 12, len(lines))):
                decl = FN_DECL.match(lines[j])
                if decl:
                    commands[decl.group(1)] = {
                        "file": rel(path),
                        "line": j + 1,
                        "shared": attr.group(1).startswith("cfg_attr"),
                    }
                    break
    return commands, core_fns, routes, events


def availability(name: str, commands: dict, core_fns: dict, routes: set) -> str:
    """How the native shell can reach `name` without the Tauri command layer."""
    command = commands.get(name)
    has_core = f"{name}_core" in core_fns
    has_route = f"/{name}" in routes
    if command is None:
        return "route only" if has_route else "MISSING"
    if has_core:
        return "core"
    if command["shared"]:
        return "direct"
    if has_route:
        return "web handler"
    return "desktop shell"


def ui_areas() -> dict[str, set[str]]:
    """Identifier sets per UI area, for 'who uses this function'."""
    areas: dict[str, set[str]] = defaultdict(set)
    for path in WEB_SRC.rglob("*"):
        if path.suffix not in (".ts", ".tsx") or ".test." in path.name:
            continue
        if path == API_TS:
            continue
        parts = path.relative_to(WEB_SRC).parts
        if parts[0] in ("components", "app") and len(parts) > 2:
            area = f"{parts[0]}/{parts[1]}"
        elif parts[0] == "lib" and len(parts) > 2:
            area = f"lib/{parts[1]}"
        else:
            area = parts[0]
        areas[area].update(IDENT.findall(path.read_text(encoding="utf-8", errors="replace")))
    return areas


def web_event_channels() -> dict[str, set[str]]:
    channels: dict[str, set[str]] = defaultdict(set)
    for path in WEB_SRC.rglob("*"):
        if path.suffix not in (".ts", ".tsx") or ".test." in path.name:
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        for channel in EVENT_LITERAL.findall(text):
            if channel.startswith(NOT_EVENTS):
                continue
            parts = path.relative_to(WEB_SRC).parts
            channels[channel].add("/".join(parts[:2]) if len(parts) > 2 else parts[0])
    return channels


LEGEND = """\
| 标记 | 含义 |
|---|---|
| `core` | 有同名的 `_core` 函数，原生端直接调用它 |
| `direct` | 命令函数本身不依赖 Tauri（`cfg_attr` 标注），原生端可直接调用 |
| `web handler` | 只有 `#[tauri::command]` 版本和一条 Axum 路由，逻辑在 web handler 里，需要逐个看怎么复用 |
| `desktop shell` | 只有 `#[tauri::command]` 版本，没有 `_core` 也没有路由：窗口、对话框这类桌面壳职责，原生端要自己实现 |
| `route only` | 没有 Tauri 命令，只有路由（web 模式专用） |
| `MISSING` | 在 Rust 侧没找到同名命令，需要人工确认 |
"""


def render() -> str:
    functions = parse_api()
    commands, core_fns, routes, events = parse_rust()
    areas = ui_areas()
    web_channels = web_event_channels()

    out: list[str] = []
    out.append("# PARITY 附录：界面用到的后端接口\n")
    out.append(
        "本文件由 `docs/native/tools/api_map.py` 生成，不要手改。"
        "合并上游后重新运行脚本即可更新。\n"
    )

    called = Counter()
    kinds = Counter()
    for fn in functions:
        for name in fn["commands"]:
            called[name] += 1
    for name in called:
        kinds[availability(name, commands, core_fns, routes)] += 1

    shared = sum(1 for c in commands.values() if c["shared"])
    out.append("## 总览\n")
    out.append("| 项目 | 数量 |\n|---|---|")
    out.append(f"| `api.ts` 导出函数 | {len(functions)} |")
    out.append(f"| 其中直接调用后端命令的 | {sum(1 for f in functions if f['commands'])} |")
    out.append(f"| 被 `api.ts` 调用到的不同命令 | {len(called)} |")
    out.append(f"| Rust 侧 Tauri 命令总数 | {len(commands)} |")
    out.append(f"| 其中不依赖 Tauri 的（`cfg_attr`） | {shared} |")
    out.append(f"| 其中仅桌面的（`#[tauri::command]`） | {len(commands) - shared} |")
    out.append(f"| `_core` 函数 | {len(core_fns)} |")
    out.append(f"| Axum 路由（`web/router.rs`） | {len(routes)} |")
    out.append("")
    out.append("`api.ts` 调用到的命令，按原生端的可达方式分：\n")
    out.append("| 可达方式 | 命令数 |\n|---|---|")
    for kind in ("core", "direct", "web handler", "desktop shell", "route only", "MISSING"):
        if kinds[kind]:
            out.append(f"| `{kind}` | {kinds[kind]} |")
    out.append("")
    out.append(LEGEND)

    out.append("## 按 `api.ts` 的分节\n")
    by_section: dict[str, list[dict]] = defaultdict(list)
    order: list[str] = []
    for fn in functions:
        if fn["section"] not in by_section:
            order.append(fn["section"])
        by_section[fn["section"]].append(fn)

    for section in order:
        out.append(f"### {section}\n")
        out.append("| 函数 | 命令 | 可达方式 | Rust 位置 | 使用它的界面区域 |")
        out.append("|---|---|---|---|---|")
        for fn in by_section[section]:
            users = sorted(a for a, idents in areas.items() if fn["name"] in idents)
            users_text = ", ".join(users) if users else "—"
            if not fn["commands"]:
                out.append(f"| `{fn['name']}` | — | — | — | {users_text} |")
                continue
            for i, name in enumerate(fn["commands"]):
                command = commands.get(name)
                where = f"`{command['file'].removeprefix('src-tauri/src/')}`" if command else "—"
                kind = availability(name, commands, core_fns, routes)
                label = f"`{fn['name']}`" if i == 0 else ""
                out.append(
                    f"| {label} | `{name}` | `{kind}` | {where} | {users_text if i == 0 else ''} |"
                )
        out.append("")

    uncalled = sorted(set(commands) - set(called))
    out.append("## `api.ts` 没有调用到的 Tauri 命令\n")
    out.append(
        "这些命令由别处调用（其他 TS 模块直接走 transport、桌宠和浮层窗口、"
        "或只在桌面壳内部使用）。\n"
    )
    out.append("| 命令 | 可达方式 | Rust 位置 |\n|---|---|---|")
    for name in uncalled:
        command = commands[name]
        out.append(
            f"| `{name}` | `{availability(name, commands, core_fns, routes)}` "
            f"| `{command['file'].removeprefix('src-tauri/src/')}` |"
        )
    out.append("")

    out.append("## 事件通道\n")
    out.append(
        "形如 `xxx://yyy` 的字符串字面量。左列在 Rust 侧出现，右列是前端里"
        "提到它的位置。ACP 流式事件走 `acp://event`，在核心内部由 "
        "`InternalEventBus` 和每个连接自己的事件流承载。\n"
    )
    out.append("| 通道 | Rust 位置 | 前端位置 |\n|---|---|---|")
    for channel in sorted(set(events) | set(web_channels)):
        rust = ", ".join(
            f"`{p.removeprefix('src-tauri/src/')}`" for p in sorted(events.get(channel, []))[:3]
        )
        more = len(events.get(channel, [])) - 3
        if more > 0:
            rust += f" 等 {more + 3} 处"
        web = ", ".join(sorted(web_channels.get(channel, []))[:4]) or "—"
        out.append(f"| `{channel}` | {rust or '—'} | {web} |")
    out.append("")
    return "\n".join(out)


def main() -> int:
    text = render()
    if "--check" in sys.argv:
        current = OUT.read_text(encoding="utf-8") if OUT.exists() else ""
        if current != text:
            print(f"{rel(OUT)} is stale; re-run docs/native/tools/api_map.py")
            return 1
        print(f"{rel(OUT)} is up to date")
        return 0
    OUT.write_text(text, encoding="utf-8")
    print(f"wrote {rel(OUT)} ({len(text.splitlines())} lines)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
