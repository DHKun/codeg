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
how many there were.
"""
import json
import queue
import sys
import threading
import time

out_lock = threading.Lock()
replies = {}  # id of a request we sent -> queue for its response
cancelled = threading.Event()
next_id = [1000]
config = {"model": "fast"}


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


def run_prompt(request_id, params):
    session = params["sessionId"]
    said = " ".join(block.get("text", "") for block in params.get("prompt", []) if block.get("type") == "text")
    cancelled.clear()

    pictures = [block for block in params.get("prompt", []) if block.get("type") == "image"]
    if pictures:
        text(session, f"收到 {len(pictures)} 张图片（{pictures[0].get('mimeType')}）")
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
    if "model" in said:
        text(session, f"model={config['model']}")
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
        return
    if "fail" in said:
        send({"jsonrpc": "2.0", "id": request_id, "error": {"code": -32000, "message": "the fake agent was told to fail"}})
        return
    if "slow" in said:
        for n in range(400):
            if cancelled.is_set():
                send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "cancelled"}})
                return
            text(session, f"tick {n} ")
            time.sleep(0.025)
        send({"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}})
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
                "agentCapabilities": {"loadSession": True,
                                      "promptCapabilities": {"image": True, "audio": False, "embeddedContext": False}},
                "authMethods": [],
            }})
        elif method == "session/new":
            sessions += 1
            send({"jsonrpc": "2.0", "id": request_id,
                  "result": {"sessionId": f"fake-session-{sessions}", "configOptions": config_options()}})
        elif method == "session/set_config_option":
            config[params["configId"]] = params["value"]
            send({"jsonrpc": "2.0", "id": request_id, "result": {"configOptions": config_options()}})
        elif method == "session/load":
            session = params["sessionId"]
            update(session, {"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "旧问题"}})
            text(session, "旧回答")
            send({"jsonrpc": "2.0", "id": request_id, "result": {"configOptions": config_options()}})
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
