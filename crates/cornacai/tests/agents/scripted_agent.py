#!/usr/bin/env python3
"""A scripted ACP agent for Cornacai's tapes and for trying it by hand: JSON-RPC over stdio.

What it does in a turn depends on a keyword in the prompt's text.
Environment: SCRIPTED_AUTH=1 asks for a sign-in first; SCRIPTED_SLOW_START=N
sleeps before answering initialize; SCRIPTED_NO_MODES=1 offers no modes.
"""
import json
import os
import queue
import sys
import threading
import time

out_lock = threading.Lock()
pending = {}  # id -> queue for answers to our requests
prompts = queue.Queue()
cancelled = set()
state = {"authed": False, "next": 1000, "sessions": 0}


def send(msg):
    with out_lock:
        sys.stdout.write(json.dumps(msg) + "\n")
        sys.stdout.flush()


def raw(text):
    with out_lock:
        sys.stdout.write(text + "\n")
        sys.stdout.flush()


def update(sid, body):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": sid, "update": body}})


def say(sid, text, delay=0.03, size=18):
    for i in range(0, len(text), size):
        if sid in cancelled:
            return False
        update(sid, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text[i:i + size]}})
        time.sleep(delay)
    return True


def think(sid, text):
    update(sid, {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}})


def call(method, params, wait=600):
    state["next"] += 1
    rid = state["next"]
    q = queue.Queue()
    pending[rid] = q
    send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
    try:
        return q.get(timeout=wait)
    except queue.Empty:
        return {"error": {"code": -1, "message": "no answer"}}


def tool(sid, tid, title, kind, status="in_progress", **more):
    body = {"sessionUpdate": "tool_call", "toolCallId": tid, "title": title, "kind": kind, "status": status}
    body.update(more)
    update(sid, body)


def tool_update(sid, tid, **more):
    body = {"sessionUpdate": "tool_call_update", "toolCallId": tid}
    body.update(more)
    update(sid, body)


def text_content(text):
    return [{"type": "content", "content": {"type": "text", "text": text}}]


def plan(sid, *entries):
    update(sid, {"sessionUpdate": "plan", "entries": [
        {"content": c, "priority": "medium", "status": s} for c, s in entries]})


MARKDOWN = """# Release checklist

Here is what I found in the **workspace**, with *emphasis*, ***both***, ~~struck~~ text, `inline code`, and a [link to the docs](https://example.com/docs/getting-started).

## Summary table

| Crate | Version | Status | Notes |
|:------|--------:|:------:|-------|
| `rs-rich` | 0.1.0 | ✅ ready | Golden fixtures pass |
| `rs-rich-ext` | 0.1.0 | ⚠️ review | Two public items lack docs; the `surface` module needs a second look before release |
| `cornacai` | 0.1.0 | ❌ blocked | Never recorded against a real agent |

## Steps

1. Run the tests:
   ```sh
   cargo test --workspace --all-features
   ```
2. Check formatting
   - `cargo fmt --all`
   - `cargo clippy --all-targets -- -D warnings`
     - nested deeper: fix every warning, do not `allow` them
3. Tag the release

- [x] changelog written
- [ ] crates published
- [ ] docs deployed

> **Note**
> A quote that runs long enough to wrap at eighty columns so that we can see how continuation lines of a block quote are drawn in the transcript.

### Code

```rust
/// A long line follows to check how code blocks handle overflow in a narrow terminal window without wrapping badly.
pub fn render<'a>(console: &'a Console, renderable: &dyn Renderable, options: &ConsoleOptions) -> impl Iterator<Item = Segment> + 'a {
    let mut out = Vec::new();
    for (i, line) in renderable.lines(options).enumerate() {
        if i % 2 == 0 { out.push(line); }
    }
    out.into_iter()
}
```

```python
def fib(n: int) -> int:
    return n if n < 2 else fib(n - 1) + fib(n - 2)
```

```json
{"name": "cornacai", "features": ["sessions", "diffs"], "stable": false}
```

```diff
-    println!("Hello");
+    println!("Hello, {name}!");
```

---

Term
: A definition-ish line.

Final paragraph with a bare URL https://example.com/a/very/long/path/that/keeps/going/and/going/to/test/wrapping/of/unbreakable/tokens/in/the/transcript and some `more code`.
"""


def turn_markdown(sid):
    think(sid, "The user wants a release checklist. I should look at the crates, summarise their state in a table, and list the steps.")
    time.sleep(0.2)
    say(sid, MARKDOWN, delay=0.01, size=40)


def turn_long(sid):
    for n in range(1, 61):
        if not say(sid, f"## Section {n}\n\nParagraph {n}: the quick brown fox jumps over the lazy dog, and then does it again to fill the line out past the edge of the screen so it wraps.\n\n", delay=0.002, size=80):
            return


def turn_tools(sid, cwd):
    plan(sid, ("Find the entry point", "in_progress"), ("Read the configuration", "pending"),
         ("Search for callers", "pending"), ("Fetch the upstream docs", "pending"), ("Run the build", "pending"))
    think(sid, "First I need to find where the program starts. ")
    think(sid, "Then read its configuration and search for callers.")
    say(sid, "I'll look around the workspace first.\n")
    tool(sid, "t1", "Read src/main.rs", "read", locations=[{"path": f"{cwd}/src/main.rs", "line": 1}])
    time.sleep(0.3)
    tool_update(sid, "t1", status="completed", content=text_content('fn main() {\n    println!("Hello");\n}\n'))
    plan(sid, ("Find the entry point", "completed"), ("Read the configuration", "in_progress"),
         ("Search for callers", "pending"), ("Fetch the upstream docs", "pending"), ("Run the build", "pending"))
    tool(sid, "t2", "Search for `println!` in src/", "search", rawInput={"pattern": "println!", "path": "src/"})
    time.sleep(0.3)
    tool_update(sid, "t2", status="completed", content=text_content(
        "src/main.rs:2:    println!(\"Hello\");\nsrc/lib.rs:10:    println!(\"debug {x:?}\");\nsrc/lib.rs:44:        println!(\"done\");"))
    tool(sid, "t3", "Fetch https://doc.rust-lang.org/std/env/fn.args.html", "fetch")
    time.sleep(0.3)
    tool_update(sid, "t3", status="failed", content=text_content("error: request timed out after 30s (proxy refused the tunnel)"))
    tool(sid, "t4", "cargo build --release", "execute", rawInput={"command": "cargo build --release"})
    time.sleep(0.2)
    lines = "\n".join(f"   Compiling crate-{i} v0.{i}.0" for i in range(1, 61)) + "\n    Finished `release` profile [optimized] target(s) in 42.17s"
    tool_update(sid, "t4", status="completed", content=text_content(lines))
    tool(sid, "t5", "Delete build/tmp", "delete", status="pending")
    tool(sid, "t6", "Move notes.md to docs/notes.md", "move", status="completed")
    tool(sid, "t7", "Consider the options", "think", status="completed", content=text_content("Option A is simpler; option B is faster."))
    tool(sid, "t8", "mcp__github__create_pull_request", "other", status="in_progress", rawInput={"title": "A PR", "draft": True})
    tool(sid, "t9", "A tool with a very long title that goes on and on describing every argument it was given including /a/very/long/path/to/some/deeply/nested/file/in/the/workspace.rs and more", "edit", status="completed")
    plan(sid, ("Find the entry point", "completed"), ("Read the configuration", "completed"),
         ("Search for callers", "completed"), ("Fetch the upstream docs", "in_progress"), ("Run the build", "pending"))
    say(sid, "\nThe build passes; the docs fetch **failed**, so I used what I know.")


OPTIONS = [
    {"optionId": "once", "name": "Allow once", "kind": "allow_once"},
    {"optionId": "always", "name": "Always allow `cargo`", "kind": "allow_always"},
    {"optionId": "no", "name": "Reject", "kind": "reject_once"},
    {"optionId": "never", "name": "Never allow", "kind": "reject_always"},
]


def turn_perm(sid):
    say(sid, "I need to run the test-suite to check that the change did not break anything.\n")
    tool(sid, "p1", "cargo test --workspace", "execute", status="pending",
         rawInput={"command": "cargo test --workspace --all-features -- --nocapture", "description": "Run all tests"})
    answer = call("session/request_permission", {"sessionId": sid, "toolCall": {
        "toolCallId": "p1", "title": "cargo test --workspace", "kind": "execute",
        "rawInput": {"command": "cargo test --workspace --all-features -- --nocapture"}}, "options": OPTIONS})
    outcome = answer.get("result", {}).get("outcome", {})
    if outcome.get("optionId") in ("once", "always"):
        tool_update(sid, "p1", status="in_progress")
        time.sleep(0.4)
        tool_update(sid, "p1", status="completed", content=text_content("test result: ok. 128 passed; 0 failed"))
        say(sid, "All 128 tests pass.")
    else:
        tool_update(sid, "p1", status="failed", content=text_content("The user refused."))
        say(sid, f"You refused ({json.dumps(outcome)}), so I did not run the tests.")


OLD_LIB = "".join(f"line {i}\n" for i in range(1, 41))
NEW_LIB = OLD_LIB.replace("line 3\n", "line three, changed\n").replace("line 20\n", "line 20\ninserted after twenty\nand another\n").replace("line 38\n", "")


def turn_edit(sid, cwd):
    say(sid, "I'll make three changes to `src/lib.rs`.\n")
    path = f"{cwd}/src/lib.rs"
    tool(sid, "e1", "Edit src/lib.rs", "edit", locations=[{"path": path}],
         content=[{"type": "diff", "path": path, "oldText": OLD_LIB, "newText": NEW_LIB}])
    answer = call("fs/write_text_file", {"sessionId": sid, "path": path, "content": NEW_LIB})
    if "error" in answer:
        tool_update(sid, "e1", status="failed")
        say(sid, f"The write was refused: `{answer['error'].get('message', '')}`.")
    else:
        tool_update(sid, "e1", status="completed")
        say(sid, "Written.")


def turn_newfile(sid, cwd):
    path = f"{cwd}/src/new_module.rs"
    text = "//! A new module.\n\npub fn hello() -> &'static str {\n    \"hello\"\n}\n"
    tool(sid, "n1", "Create src/new_module.rs", "edit", locations=[{"path": path}],
         content=[{"type": "diff", "path": path, "oldText": None, "newText": text}])
    answer = call("fs/write_text_file", {"sessionId": sid, "path": path, "content": text})
    tool_update(sid, "n1", status="failed" if "error" in answer else "completed")
    say(sid, "Done." if "error" not in answer else "Refused.")


def turn_permdiff(sid, cwd):
    path = f"{cwd}/src/main.rs"
    say(sid, "The greeting should take a name.\n")
    diff = [{"type": "diff", "path": path, "oldText": 'fn main() {\n    println!("Hello");\n}\n',
             "newText": 'fn main() {\n    let name = std::env::args().nth(1).unwrap_or("world".into());\n    println!("Hello, {name}!");\n}\n'}]
    tool(sid, "d1", "Edit src/main.rs", "edit", status="pending", content=diff)
    answer = call("session/request_permission", {"sessionId": sid, "toolCall": {
        "toolCallId": "d1", "title": "Edit src/main.rs", "kind": "edit", "content": diff}, "options": [
        {"optionId": "once", "name": "Yes", "kind": "allow_once"},
        {"optionId": "always", "name": "Yes, allow all edits during this session", "kind": "allow_always"},
        {"optionId": "no", "name": "No, and tell the agent what to do differently", "kind": "reject_once"}]})
    tool_update(sid, "d1", status="completed")
    say(sid, "Answered: `" + json.dumps(answer.get("result", answer.get("error"))) + "`")


def write(sid, tid, path, old, new):
    """An edit for the user to review; whether it was written."""
    name = os.path.basename(path)
    tool(sid, tid, f"Edit {name}", "edit", locations=[{"path": path}],
         content=[{"type": "diff", "path": path, "oldText": old, "newText": new}])
    answer = call("fs/write_text_file", {"sessionId": sid, "path": path, "content": new})
    tool_update(sid, tid, status="failed" if "error" in answer else "completed")
    return "error" not in answer


def turn_host_plan(sid, cwd):
    # A host program's first prompt (examples/plan_host.rs): the plan's
    # second step is forgotten, for the host's own check to find.
    say(sid, "I read the plan. First, the greeting takes a name.\n")
    wrote = write(sid, "h1", f"{cwd}/src/main.rs", 'fn main() {\n    println!("Hello");\n}\n',
                  'fn main() {\n    let name = std::env::args().nth(1).unwrap_or("world".into());\n    println!("Hello, {name}!");\n}\n')
    say(sid, "The program greets by name. **The plan is carried out.**" if wrote else "You refused the edit.")


def turn_host_readme(sid, cwd):
    say(sid, "You are right: I left out the README.\n")
    time.sleep(4)  # so the host's prompt can be read before the review covers it
    wrote = write(sid, "h2", f"{cwd}/README.md", "# Greeter\n",
                  "# Greeter\n\nGreet someone by name:\n\n    cargo run -- Ada\n")
    say(sid, "The README says how to run it." if wrote else "You refused the edit.")


def turn_term(sid, cwd):
    say(sid, "Listing the workspace.\n")
    tool(sid, "x1", "ls -la", "execute", rawInput={"command": "ls -la"})
    made = call("terminal/create", {"sessionId": sid, "command": "sh", "args": ["-c", "ls -la; printf '\\033[31mred text\\033[0m\\n'; sleep 1; echo done"],
                                    "cwd": cwd, "env": [{"name": "LC_ALL", "value": "C"}, {"name": "PATH", "value": "/usr/bin:/bin"}],
                                    "outputByteLimit": 65536})
    if "error" in made:
        tool_update(sid, "x1", status="failed")
        say(sid, "The command was refused.")
        return
    tid = made["result"]["terminalId"]
    tool_update(sid, "x1", content=[{"type": "terminal", "terminalId": tid}])
    call("terminal/wait_for_exit", {"sessionId": sid, "terminalId": tid})
    got = call("terminal/output", {"sessionId": sid, "terminalId": tid})
    tool_update(sid, "x1", status="completed")
    call("terminal/release", {"sessionId": sid, "terminalId": tid})
    say(sid, "It printed %d bytes." % len(got.get("result", {}).get("output", "")))


def turn_read(sid, cwd):
    got = call("fs/read_text_file", {"sessionId": sid, "path": f"{cwd}/src/main.rs"})
    env = call("fs/read_text_file", {"sessionId": sid, "path": f"{cwd}/.env"})
    say(sid, "Read main.rs (%s) and .env (%s)." % ("ok" if "result" in got else "refused", "ok" if "result" in env else "refused"))


def turn_slow(sid):
    # One line, then silence until it is cancelled: what is on screen does
    # not depend on how long the turn has run, so a tape's screenshot of it
    # is the same every time.
    tool(sid, "s1", "Long computation", "execute")
    say(sid, "Working on something that takes a while…")
    for _ in range(400):
        if sid in cancelled:
            tool_update(sid, "s1", status="failed")
            return "cancelled"
        time.sleep(0.05)
    return "end_turn"


def handle_prompt(msg):
    params = msg["params"]
    sid = params["sessionId"]
    cancelled.discard(sid)
    text = " ".join(b.get("text", "") for b in params.get("prompt", []) if b.get("type") == "text")
    low = text.lower()
    cwd = state.get("cwd", os.getcwd())
    stop = "end_turn"
    if state["sessions"] and not state.get("titled_" + sid):
        state["titled_" + sid] = True
        update(sid, {"sessionUpdate": "session_info_update", "title": text[:40]})
    update(sid, {"sessionUpdate": "usage_update", "used": 48213, "size": 200000, "cost": {"amount": 0.42, "currency": "USD"}})
    if "expire" in low and not state.get("expired"):
        state["expired"] = True
        send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32000, "message": "Authentication required"}})
        return
    if "carry out the plan" in low:
        turn_host_plan(sid, cwd)
    elif "i checked: readme.md" in low:
        turn_host_readme(sid, cwd)
    elif "markdown" in low:
        turn_markdown(sid)
    elif "long" in low:
        turn_long(sid)
    elif "tools" in low:
        turn_tools(sid, cwd)
    elif "permdiff" in low:
        turn_permdiff(sid, cwd)
    elif "perm" in low:
        turn_perm(sid)
    elif "newfile" in low:
        turn_newfile(sid, cwd)
    elif "edit" in low:
        turn_edit(sid, cwd)
    elif "term" in low:
        turn_term(sid, cwd)
    elif "read" in low:
        turn_read(sid, cwd)
    elif "slow" in low:
        stop = turn_slow(sid)
    elif "hang" in low:
        say(sid, "Starting something that never ends…")
        tool(sid, "h1", "sleep infinity", "execute")
        return  # never answers, ignores cancel
    elif "crash" in low:
        say(sid, "About to crash…")
        sys.stderr.write("thread 'main' panicked at src/agent.rs:42:7:\nindex out of bounds: the len is 3 but the index is 7\nnote: run with `RUST_BACKTRACE=1`\n")
        sys.stderr.flush()
        os._exit(101)
    elif "garbage" in low:
        raw("this is not JSON at all <<<>>>")
        raw('{"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": 7}}')
        raw('{"jsonrpc": "2.0", "method": "no/such/method", "params": {}}')
        say(sid, "I wrote three malformed messages before this.")
    elif "error" in low:
        say(sid, "Partial answer before the error. ")
        send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32603, "message": "Internal error", "data": {"details": "429 rate_limit_error: This request would exceed your organization's rate limit of 30,000 input tokens per minute."}}})
        return
    elif "refus" in low:
        stop = "refusal"
    elif "maxtok" in low:
        say(sid, "This answer is cut off in the mid")
        stop = "max_tokens"
    elif "image" in low:
        update(sid, {"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mimeType": "image/png",
                                                                          "data": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="}})
        say(sid, "\n\nThere should be an image above.")
    elif "mode" in low:
        update(sid, {"sessionUpdate": "current_mode_update", "currentModeId": "bypass"})
        say(sid, "I switched myself to bypass mode.")
    elif "unicode" in low:
        say(sid, "Wide: 日本語のテキスト 한국어 中文 — emoji 👩‍👧 👍🏽 🇺🇸 ❤️ — RTL: שלום עולם مرحبا — combining: é ñ ǘ — hidden: a\u202eb\u200bc — tab:\there — ctrl: \x1b[31mred\x1b[0m \x07bell")
    else:
        say(sid, f"You said: *{text}*. This is a short answer with a little `code`.")
    if sid in cancelled:
        stop = "cancelled"
    send({"jsonrpc": "2.0", "id": msg["id"], "result": {"stopReason": stop}})


MODES = {"currentModeId": "ask", "availableModes": [
    {"id": "ask", "name": "Ask", "description": "Ask before every change"},
    {"id": "accept", "name": "Accept edits", "description": "Apply edits without asking; still ask for commands"},
    {"id": "plan", "name": "Plan", "description": "Plan first, change nothing"},
    {"id": "bypass", "name": "Bypass permissions", "description": "Never ask. Dangerous."}]}


def new_session(msg, sid=None):
    if os.environ.get("SCRIPTED_AUTH") and not state["authed"]:
        send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32000, "message": "Authentication required"}})
        return
    state["sessions"] += 1
    state["cwd"] = msg["params"].get("cwd", os.getcwd())
    made = sid or f"sess_{state['sessions']:02d}_{int(time.time())}"
    result = {} if sid else {"sessionId": made}
    if not os.environ.get("SCRIPTED_NO_MODES"):
        result["modes"] = MODES
    if sid:
        update(sid, {"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "An earlier prompt, replayed"}})
        update(sid, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "An earlier **answer**, replayed by `session/load`."}})
    send({"jsonrpc": "2.0", "id": msg["id"], "result": result})
    update(made, {"sessionUpdate": "available_commands_update", "availableCommands": [
        {"name": "review", "description": "Review the current changes"},
        {"name": "init", "description": "Write an AGENTS.md"},
        {"name": "compact", "description": "Summarise the conversation", "input": {"hint": "what to keep"}}]})


def main():
    def worker():
        while True:
            msg = prompts.get()
            try:
                handle_prompt(msg)
            except Exception as error:  # report, do not die silently
                sys.stderr.write(f"agent error: {error!r}\n")
                send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32603, "message": str(error)}})

    for _ in range(4):
        threading.Thread(target=worker, daemon=True).start()
    sys.stderr.write("scripted-agent starting\n")
    sys.stderr.flush()
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        msg = json.loads(line)
        method = msg.get("method")
        if method is None:
            q = pending.pop(msg.get("id"), None)
            if q:
                q.put(msg)
        elif method == "initialize":
            time.sleep(float(os.environ.get("SCRIPTED_SLOW_START", "0")))
            result = {"protocolVersion": 1, "agentInfo": {"name": "scripted-agent", "title": "Scripted Agent", "version": "0.9.1"},
                      "agentCapabilities": {"loadSession": True, "promptCapabilities": {"image": True, "embeddedContext": True}}}
            if os.environ.get("SCRIPTED_AUTH"):
                result["authMethods"] = [
                    {"id": "browser", "name": "Log in with the browser", "description": "Opens a page to sign in with your account"},
                    {"id": "key", "name": "Use an API key", "description": "Reads SCRIPTED_API_KEY from the environment"}]
            send({"jsonrpc": "2.0", "id": msg["id"], "result": result})
        elif method == "authenticate":
            state["authed"] = True
            send({"jsonrpc": "2.0", "id": msg["id"], "result": {}})
        elif method == "session/new":
            new_session(msg)
        elif method == "session/load":
            new_session(msg, msg["params"]["sessionId"])
        elif method == "session/set_mode":
            send({"jsonrpc": "2.0", "id": msg["id"], "result": {}})
            update(msg["params"]["sessionId"], {"sessionUpdate": "current_mode_update", "currentModeId": msg["params"]["modeId"]})
        elif method == "session/prompt":
            prompts.put(msg)
        elif method == "session/cancel":
            cancelled.add(msg["params"]["sessionId"])
        elif "id" in msg:
            send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": "Method not found"}})


if __name__ == "__main__":
    main()
