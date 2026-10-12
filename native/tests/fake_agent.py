#!/usr/bin/env python3
"""A scripted ACP agent for tests: no model, no network, no tokens.

It speaks the Agent Client Protocol (JSON-RPC, one message per line on
stdin/stdout) and plays the same turn every time:

  some text -> a tool call that asks permission -> the tool's result -> text

A prompt containing "slow" streams until it is cancelled instead, and one
containing "fail" answers the prompt with an error.

It can also load a session it is given the id of, replaying one old exchange
the way real agents replay their history.

It offers one selector, a model with two values, and a prompt containing
"model" is answered with the one in force. A prompt containing "tools" runs
one tool of each common kind (a command, a read, a search, an edit) without
asking, to show their cards, and one containing "code" is answered with
code blocks in two languages. A prompt with images in it is answered with
how many there were, and one with files linked to it with their names.

A prompt containing "提问" uses the MCP server named `codeg-mcp` it was
handed with the session, the way an agent's runtime does: it starts the
server, lists its tools, and calls `ask_user_question`, which returns when
the user has answered. It says what tools there were and what came back.

A prompt containing "反馈" works on, looking through the same server's
`check_user_feedback` every so often the way an agent does between steps,
until the user has left a note; it then says what the note was.

Every session is told two commands (`/compact`, `/review`); a prompt that
starts with a slash is answered with the command and what followed it. A
prompt containing "计划" works through a plan of three steps, reporting
each as it goes, and how full its context is.

A prompt of the form "环境变量 NAME" is answered with what that variable
is in the agent's own environment.

A prompt that is the application's recipe for landing an accepted task
("land it onto the base branch") is followed with git itself: what the
worktree holds is committed, the base branch taken in, and the command the
recipe gives for the checkout run.

A prompt containing "慢慢数" is the same slow turn as "slow", looked for
before anything else for the reason below.

A prompt containing "落盘" really writes a file, `task-output.txt`, into
the directory its session works in, and says so. It is looked for before
anything else, since it comes wrapped in whatever the application adds
around a task's description.

A prompt containing "压缩" compacts the conversation the way the adapters
report it: a tool call marked in its `_meta`, bare at first and with the
counts when it ends.

A prompt containing "画图" makes a picture: a tool call that comes back
with an image in its content.

A prompt containing "后台" leaves two things running behind its turn: a
shell, which stops when asked to, and a workflow, which reports how far it
is and declines to be stopped.

A prompt containing "委托" hands a question ("which model?") to another
agent through `delegate_to_agent` (to this same scripted agent, under the
name the server lists it by), waits for it with `get_delegation_status`,
and says what came back.
"""
import base64
import json
import os
import queue
import re
import struct
import subprocess
import sys
import threading
import time
import urllib.parse
import zlib

out_lock = threading.Lock()
replies = {}  # id of a request we sent -> queue for its response
cancelled = threading.Event()
next_id = [1000]
config = {"model": "fast"}
mcp_servers = {}  # session id -> the MCP servers handed over with it
working_dirs = {}  # session id -> the directory it works in
background = {}  # id of something left running behind a turn -> its session


class Mcp:
    """An MCP server spoken to over its standard streams, one JSON message
    per line."""

    def __init__(self, server):
        env = dict(os.environ)
        for pair in server.get("env") or []:
            env[pair["name"]] = pair["value"]
        self.child = subprocess.Popen([server["command"], *(server.get("args") or [])], env=env, text=True,
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.last = 0
        self.call("initialize", {"protocolVersion": "2024-11-05", "capabilities": {},
                                 "clientInfo": {"name": "fake-agent", "version": "1"}})
        self.write({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def write(self, message):
        self.child.stdin.write(json.dumps(message, ensure_ascii=False) + "\n")
        self.child.stdin.flush()

    def call(self, method, params):
        self.last += 1
        self.write({"jsonrpc": "2.0", "id": self.last, "method": method, "params": params})
        while True:
            line = self.child.stdout.readline()
            if not line:
                return {"error": {"message": "the MCP server went away"}}
            message = json.loads(line)
            if message.get("id") == self.last:
                return message


mcp_clients = {}  # session id -> the companion, once it has been started


def companion(session):
    """The `codeg-mcp` server of a session, started the first time it is
    wanted and kept for as long as the agent runs, as an agent's runtime
    keeps its MCP servers. (Not closed after a call: the server does part
    of its work, such as marking notes as read, after it has answered.)"""
    if session not in mcp_clients:
        server = next((server for server in mcp_servers.get(session, []) if server.get("name") == "codeg-mcp"), None)
        mcp_clients[session] = Mcp(server) if server else None
    return mcp_clients[session]


def picture(width, height):
    """A PNG to look at: a gradient with a grid over it."""
    rows = b"".join(
        b"\0" + bytes(channel for x in range(width) for channel in (
            (40, 40, 48) if x % 16 == 0 or y % 16 == 0 else (255 * x // width, 255 * y // height, 160)))
        for y in range(height))
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def offer_commands(session):
    update(session, {"sessionUpdate": "available_commands_update", "availableCommands": [
        {"name": "compact", "description": "压缩上下文"},
        {"name": "review", "description": "审查改动", "input": {"hint": "要审查什么"}},
    ]})


def said_by(result):
    """The text of an MCP tool's result, or of its error."""
    if "error" in result:
        return "error: " + str(result["error"].get("message"))
    return " ".join(block.get("text", "") for block in (result.get("result") or {}).get("content", []))


def config_options():
    return [{
        "id": "model", "name": "Model", "category": "model", "type": "select",
        "currentValue": config["model"],
        "options": [{"value": "fast", "name": "Fast"}, {"value": "smart", "name": "Smart"}],
    }]


def send(message):
    with out_lock:
        sys.stdout.write(json.dumps(message, ensure_ascii=False) + "\n")
        sys.stdout.flush()


def update(session, body):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": body}})


def text(session, chunk):
    update(session, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": chunk}})


def ask(method, params):
    next_id[0] += 1
    request_id = next_id[0]
    replies[request_id] = queue.Queue()
    send({"jsonrpc": "2.0", "id": request_id, "method": method, "params": params})
    return replies[request_id].get()



def count_slowly(session, request_id):
    """A turn that goes on for ten seconds unless it is stopped: a tick
    every fortieth of a second."""
    for n in range(400):
        if cancelled.is_set():
            send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "cancelled"}})
            return
        text(session, f"tick {n} ")
        time.sleep(0.025)
    send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})


def run_prompt(request_id, params):
    session = params["sessionId"]
    said = " ".join(block.get("text", "") for block in params.get("prompt", []) if block.get("type") == "text")
    cancelled.clear()

    if "land it onto the base branch" in said:
        # The application's recipe for landing an accepted task, followed
        # the way an agent follows it: commit what the worktree holds, take
        # in the base branch, and run the command given for the checkout.
        here = working_dirs.get(session) or os.getcwd()
        base = re.search(r"base branch `([^`]+)`", said).group(1)
        given = re.search(r"Use exactly this commit message:\n\s*(.+)", said)
        message = given.group(1).strip() if given else "chore: land the task"
        land = re.search(r"Land onto the base checkout at `[^`]+`:\n\s*(.+)", said).group(1).strip().replace("<message>", message)
        steps = [
            subprocess.run(["git", "add", "-A"], cwd=here, capture_output=True, text=True),
            subprocess.run(["git", "commit", "-q", "-m", message], cwd=here, capture_output=True, text=True),
            subprocess.run(["git", "merge", "-q", base], cwd=here, capture_output=True, text=True),
            subprocess.run(land, shell=True, cwd=here, capture_output=True, text=True),
        ]
        failed = steps[-1].returncode != 0
        text(session, f"没有合进去：{steps[-1].stderr.strip()}" if failed else f"已合并到 {base}")
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "慢慢数" in said:
        # Looked for early, like the one below: a task's description comes
        # wrapped in words of the application's that name other things.
        count_slowly(session, request_id)
        return
    if "落盘" in said:
        target = os.path.join(working_dirs.get(session) or os.getcwd(), "task-output.txt")
        with open(target, "a", encoding="utf-8") as written:
            written.write("由假 agent 写入\n")
        text(session, "已写入 task-output.txt")
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return

    pictures = [block for block in params.get("prompt", []) if block.get("type") == "image"]
    if pictures:
        text(session, f"收到 {len(pictures)} 张图片（{pictures[0].get('mimeType')}）")
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    links = [block for block in params.get("prompt", []) if block.get("type") == "resource_link"]
    if links:
        named = "、".join(block.get("name", "") for block in links)
        there = sum(1 for block in links if os.path.exists(urllib.parse.unquote(block.get("uri", "")[len("file://"):])))
        text(session, f"收到 {len(links)} 个文件：{named}（{there} 个读得到）")
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if said.startswith("/"):
        name, _, rest = said[1:].partition(" ")
        text(session, f"命令：{name}；后面是：{rest.strip() or '（没有）'}")
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "压缩" in said:
        # As the adapters report it: one tool call, told apart by its
        # `_meta`, that starts bare and ends with the counts.
        update(session, {"sessionUpdate": "tool_call", "toolCallId": "compact-1", "title": "Compact conversation", "kind": "think",
                         "status": "in_progress", "_meta": {"contextCompaction": {"version": 1, "trigger": "manual"}}})
        time.sleep(0.3)
        update(session, {"sessionUpdate": "tool_call_update", "toolCallId": "compact-1", "status": "completed",
                         "_meta": {"contextCompaction": {"version": 1, "trigger": "manual", "preTokens": 152340,
                                                         "postTokens": 31200, "durationMs": 3240}}})
        text(session, "腾出地方了。")
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "画图" in said:
        update(session, {"sessionUpdate": "tool_call", "toolCallId": "img-1", "title": "Image generation", "kind": "other",
                         "status": "in_progress", "rawInput": {"prompt": "一张带格子的渐变图"}})
        time.sleep(0.05)
        drawn = {"type": "content", "content": {"type": "image", "mimeType": "image/png",
                                                "data": base64.b64encode(picture(192, 128)).decode()}}
        update(session, {"sessionUpdate": "tool_call_update", "toolCallId": "img-1", "status": "completed", "content": [drawn]})
        text(session, "画好了。")
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "后台" in said:
        call = {"toolCallId": "exec-1", "title": "sleep 400", "kind": "execute", "status": "in_progress",
                "rawInput": {"command": "sleep 400"}}
        update(session, {"sessionUpdate": "tool_call", **call})
        update(session, {"sessionUpdate": "async_task_spawned", "asyncTaskId": "exec-1", "name": "sleep 400",
                         "taskType": "shell", "showInTranscript": False, "canStop": True, "toolCallId": "exec-1"})
        update(session, {"sessionUpdate": "async_task_spawned", "asyncTaskId": "wf-1", "name": "nightly",
                         "taskType": "workflow", "description": "跑一遍夜间检查", "showInTranscript": True, "canStop": True})
        update(session, {"sessionUpdate": "async_task_progress", "asyncTaskId": "wf-1", "summary": "第 2 步，共 5 步",
                         "usage": {"totalTokens": 1200, "toolUses": 3, "durationMs": 4000}})
        # Word of something never announced: to be ignored.
        update(session, {"sessionUpdate": "async_task_progress", "asyncTaskId": "ghost", "summary": "不该出现"})
        background["exec-1"] = background["wf-1"] = session
        text(session, "放到后台了。")
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "计划" in said:
        steps = ["读一遍代码", "改 main.rs", "跑测试"]
        for doing in range(len(steps) + 1):
            entries = [{"content": step, "priority": "medium",
                        "status": "completed" if at < doing else "in_progress" if at == doing else "pending"}
                       for at, step in enumerate(steps)]
            update(session, {"sessionUpdate": "plan", "entries": entries})
            update(session, {"sessionUpdate": "usage_update", "used": 40000 + 20000 * doing, "size": 200000})
            if cancelled.is_set():
                send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "cancelled"}})
                return
            # Long enough on the second step to be seen there.
            time.sleep(0.6 if doing == 1 and "慢" in said else 0.05)
        text(session, "按计划做完了。")
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "委托" in said:
        mcp = companion(session)
        tools = (mcp.call("tools/list", {}).get("result") or {}).get("tools", []) if mcp else []
        text(session, "工具：" + " ".join(sorted(tool["name"] for tool in tools)) + "\n\n")
        delegate = next((tool for tool in tools if tool["name"] == "delegate_to_agent"), None)
        slugs = ((delegate or {}).get("inputSchema", {}).get("properties", {}).get("agent_type", {}).get("enum") or [])
        target = next((slug for slug in slugs if "fake" in slug), None)
        if target is None:
            text(session, "没法委托：" + ("没有这个工具。" if delegate is None else "对象里没有我自己：" + " ".join(slugs)))
            send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
            return
        arguments = {"agent_type": target, "task": "which model?"}
        update(session, {"sessionUpdate": "tool_call", "toolCallId": "delegate-1", "title": "mcp__codeg-mcp__delegate_to_agent",
                         "kind": "other", "status": "in_progress", "rawInput": arguments})
        started = said_by(mcp.call("tools/call", {"name": "delegate_to_agent", "arguments": arguments,
                                                  "_meta": {"tool_use_id": "delegate-1"}}))
        update(session, {"sessionUpdate": "tool_call_update", "toolCallId": "delegate-1", "status": "completed",
                         "rawOutput": started})
        task = re.search(r"task_id=([\w-]+)", started)
        if task is None:
            text(session, "没有拿到任务号：" + started)
            send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
            return
        report = said_by(mcp.call("tools/call", {"name": "get_delegation_status",
                                                 "arguments": {"task_ids": [task.group(1)], "wait_ms": 20000}}))
        text(session, "子 agent 的结果：" + report)
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "反馈" in said:
        mcp = companion(session)
        names = sorted(tool["name"] for tool in (mcp.call("tools/list", {}).get("result") or {}).get("tools", [])) if mcp else []
        text(session, "工具：" + " ".join(names) + "\n\n")
        if "check_user_feedback" not in names:
            text(session, "没有看反馈的工具。")
            send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
            return
        text(session, "在干活，有话直接说。\n\n")
        heard = None
        for _ in range(400):
            if cancelled.is_set():
                send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "cancelled"}})
                return
            looked = said_by(mcp.call("tools/call", {"name": "check_user_feedback", "arguments": {}}))
            if "No new feedback" not in looked:
                heard = looked
                break
            time.sleep(0.05)
        text(session, "收到反馈：" + (heard or "（一直没有）"))
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "提问" in said:
        mcp = companion(session)
        if mcp is None:
            text(session, "没有拿到 codeg-mcp。")
            send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
            return
        names = sorted(tool["name"] for tool in (mcp.call("tools/list", {}).get("result") or {}).get("tools", []))
        text(session, "工具：" + " ".join(names) + "\n\n")
        questions = {"questions": [
            {"question": "用哪种做法？", "header": "做法", "multiSelect": False,
             "options": [{"label": "小步改", "description": "每次改动都小"}, {"label": "重写", "description": "一次到位"}]},
            {"question": "要带上哪些？", "header": "范围", "multiSelect": True,
             "options": [{"label": "测试", "description": ""}, {"label": "文档", "description": ""},
                         {"label": "示例", "description": ""}]},
        ]}
        update(session, {"sessionUpdate": "tool_call", "toolCallId": "ask-1", "title": "mcp__codeg-mcp__ask_user_question",
                         "kind": "other", "status": "in_progress", "rawInput": questions})
        answer = said_by(mcp.call("tools/call", {"name": "ask_user_question", "arguments": questions}))
        update(session, {"sessionUpdate": "tool_call_update", "toolCallId": "ask-1", "status": "completed",
                         "rawOutput": answer})
        text(session, "回答：" + answer)
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "tools" in said:
        calls = [
            ("t-run", "execute", "Run the tests", {"command": "cargo test --lib", "description": "Run the tests"},
             "running 20 tests\n" + "\n".join(f"test case_{n} ... ok" for n in range(20)) + "\ntest result: ok"),
            ("t-read", "read", "Read src/main.rs", {"file_path": "/w/src/main.rs"},
             "fn main() {\n    println!(\"hi\");\n}\n"),
            ("t-grep", "search", "Search for TODO", {"pattern": "TODO", "path": "src"},
             "src/a.rs:3: // TODO\nsrc/b.rs:9: // TODO"),
            ("t-edit", "edit", "Edit src/main.rs",
             {"file_path": "/w/src/main.rs",
              "old_string": "fn main() {\n    println!(\"hi\");\n}",
              "new_string": "fn main() {\n    println!(\"你好\");\n    done();\n}"}, None),
        ]
        for call_id, kind, title, raw_input, output in calls:
            update(session, {"sessionUpdate": "tool_call", "toolCallId": call_id, "title": title, "kind": kind,
                             "status": "in_progress", "rawInput": raw_input})
            done = {"sessionUpdate": "tool_call_update", "toolCallId": call_id, "status": "completed"}
            if output is not None:
                done["rawOutput"] = output
            update(session, done)
        text(session, "四个工具都跑完了。")
        # Real agents do not answer in the same instant as their last update.
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "code" in said:
        answer = (
            "两段代码：\n\n"
            "```rust\n"
            "/// 把两个数加起来。\n"
            "fn add(a: i32, b: i32) -> i32 {\n"
            "    let sum = a + b; // 注释\n"
            "    println!(\"{sum}\");\n"
            "    sum\n"
            "}\n"
            "```\n\n"
            "```python\n"
            "def add(a: int, b: int) -> int:\n"
            "    \"\"\"把两个数加起来。\"\"\"\n"
            "    return a + b\n"
            "```\n\n"
            "还有一段行内的 `cargo test`。"
        )
        for start in range(0, len(answer), 24):
            text(session, answer[start:start + 24])
            time.sleep(0.005)
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if said.startswith("环境变量 "):
        name = said.split(None, 1)[1].strip()
        text(session, f"{name}={os.environ.get(name, '（未设置）')}")
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "model" in said:
        text(session, f"model={config['model']}")
        # Not in the same instant as the text: the core may then take the end
        # of the turn first, and an agent that was handed this as its task
        # is found to have said nothing.
        time.sleep(0.05)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "fail" in said:
        send({"jsonrpc": "2.0", "id": request_id, "error": {"code": -32000, "message": "the fake agent was told to fail"}})
        return
    if "slow" in said:
        count_slowly(session, request_id)
        return

    update(session, {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "先写个文件。"}})
    for chunk in ["好的，", "我来", "写入 notes.txt。"]:
        text(session, chunk)
        time.sleep(0.01)
    call = {"toolCallId": "call-1", "title": "Write notes.txt", "kind": "edit", "status": "pending",
            "rawInput": {"path": "notes.txt", "content": "你好 🎉"}}
    update(session, {"sessionUpdate": "tool_call", **call})
    answer = ask("session/request_permission", {
        "sessionId": session,
        "toolCall": call,
        "options": [
            {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
            {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
        ],
    })
    outcome = (answer.get("result") or {}).get("outcome") or {}
    if outcome.get("outcome") == "selected" and outcome.get("optionId") == "allow":
        update(session, {"sessionUpdate": "tool_call_update", "toolCallId": "call-1", "status": "completed",
                         "rawOutput": {"written": 9}})
        text(session, "写好了。")
    else:
        update(session, {"sessionUpdate": "tool_call_update", "toolCallId": "call-1", "status": "failed"})
        text(session, "没有写入。")
    send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})


def main():
    sessions = 0
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        message = json.loads(line)
        method, request_id = message.get("method"), message.get("id")
        if method is None:
            # A response to something we asked.
            waiting = replies.pop(request_id, None)
            if waiting:
                waiting.put(message)
            continue
        params = message.get("params") or {}
        if method == "initialize":
            send({"jsonrpc": "2.0", "id": request_id, "result": {
                "protocolVersion": 1,
                "agentCapabilities": {"loadSession": True, "sessionCapabilities": {"fork": {}},
                                      "promptCapabilities": {"image": True, "audio": False, "embeddedContext": False}},
                "authMethods": [],
            }})
        elif method == "session/new":
            sessions += 1
            # Its own for every session of every run of this script, as a real
            # agent's are: the core will not have one session under two conversations.
            session = f"fake-session-{os.getpid()}-{sessions}"
            mcp_servers[session] = params.get("mcpServers") or []
            working_dirs[session] = params.get("cwd") or os.getcwd()
            send({"jsonrpc": "2.0", "id": request_id, "result": {"sessionId": session, "configOptions": config_options()}})
            offer_commands(session)
        elif method == "session/set_config_option":
            config[params["configId"]] = params["value"]
            send({"jsonrpc": "2.0", "id": request_id, "result": {"configOptions": config_options()}})
        elif method == "session/load":
            session = params["sessionId"]
            mcp_servers[session] = params.get("mcpServers") or []
            update(session, {"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "旧问题"}})
            text(session, "旧回答")
            send({"jsonrpc": "2.0", "id": request_id, "result": {"configOptions": config_options()}})
            offer_commands(session)
        elif method == "session/fork":
            # A branch: a session of its own that starts with what the other had.
            sessions += 1
            session = f"fake-session-{os.getpid()}-{sessions}"
            mcp_servers[session] = mcp_servers.get(params["sessionId"], [])
            send({"jsonrpc": "2.0", "id": request_id, "result": {"sessionId": session, "configOptions": config_options()}})
            offer_commands(session)
        elif method == "_session/async_task/stop":
            task = params.get("asyncTaskId")
            # The shell stops; the workflow will not be stopped.
            session = background.pop(task, None) if task == "exec-1" else None
            send({"jsonrpc": "2.0", "id": request_id, "result": {"stopped": session is not None}})
            if session is not None:
                update(session, {"sessionUpdate": "async_task_state_update", "asyncTaskId": task, "state": "stopped",
                                 "toolCallId": task})
                update(session, {"sessionUpdate": "tool_call_update", "toolCallId": task, "status": "failed"})
        elif method == "session/prompt":
            threading.Thread(target=run_prompt, args=(request_id, params), daemon=True).start()
        elif method == "session/cancel":
            cancelled.set()
            # Anyone still waiting on the user is released as "cancelled".
            for waiting in list(replies.values()):
                waiting.put({"result": {"outcome": {"outcome": "cancelled"}}})
            replies.clear()
        elif request_id is not None:
            send({"jsonrpc": "2.0", "id": request_id, "error": {"code": -32601, "message": f"no such method: {method}"}})


if __name__ == "__main__":
    main()
