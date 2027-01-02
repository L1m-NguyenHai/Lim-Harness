"""Runs collect.py and rows.py against a stand-in for Ollama that solves tasks by code: no GPU, no
downloads. Checks that real solutions win, lazy answers do not, and rows learn only the reply."""
import json, subprocess, sys, tempfile, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import check_tasks, harness, rows, tasks
from collect import load

COUNT = 40


def tree_of(task):
    """Two tasks may ask the same thing of different projects."""
    with tempfile.TemporaryDirectory() as root:
        tasks.place(root, task.get("files", {}))
        return harness.tree(Path(root)) if task["kind"] == "code" else ""


BY_QUESTION = {(t["question"], tree_of(t)): t for t in [tasks.code_task(s) for s in range(COUNT)] + tasks.chat_tasks()}
LAZY = {t["id"] for i, t in enumerate(BY_QUESTION.values()) if i % 5 == 4}
seen = []


def reply(request):
    question = next(m["content"] for m in request["messages"] if m["role"] == "user")
    first = next((m["content"] for m in request["messages"] if m["role"] == "tool"), "")
    task, done = BY_QUESTION[question, first], sum(m["role"] == "assistant" for m in request["messages"])
    say = lambda text, *calls: {"message": {"thinking": f"Bước {done}.", "content": text, "tool_calls": [{"function": {"name": n, "arguments": a}} for n, a in calls]}, "done_reason": "stop", "eval_count": 50}
    if task["kind"] == "chat":
        return say("Ừ nhé, mình nghe đây. " + ("" if task["id"] in LAZY else f"[{task['checks'][0]['any'][0]}]"))
    if task["id"] in LAZY:
        return say("Xong rồi.")
    with tempfile.TemporaryDirectory() as root:
        tasks.place(root, task["files"])
        answer = check_tasks.solve(root, task)
        changed = {p.relative_to(root).as_posix(): p.read_text(encoding="utf-8") for p in Path(root).rglob("*") if p.is_file()}
    changed = {k: v for k, v in changed.items() if task["files"].get(k) != v}
    if done == 1:
        return say("", *[("read_file", {"path": p}) for p in task["files"]])
    if done == 2 and changed:
        return say("", *[("write_file", {"path": p, "content": t}) for p, t in changed.items()])
    if done == 3 and changed:
        return say("Đã ghi, chạy thử.", ("run_command", {"command": "python -m unittest"}))
    return say("Xong: " + answer)


class Server(BaseHTTPRequestHandler):
    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        seen.append(request)
        body = json.dumps(reply(request)).encode()
        self.send_response(200)
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


class Tokenizer:
    """The shape of Qwen 3.5's chat template, one token per character."""
    def apply_chat_template(self, messages, tools=None, tokenize=False, add_generation_prompt=False, enable_thinking=True):
        last = max(i for i, m in enumerate(messages) if m["role"] == "user")
        out = "<|im_start|>system\n" + (json.dumps(tools, ensure_ascii=False) if tools else "") + messages[0]["content"] + "<|im_end|>\n"
        for i, m in enumerate(messages[1:], 1):
            think = f"<think>\n{m.get('reasoning_content', '')}\n</think>\n\n" if m["role"] == "assistant" and i > last else ""
            out += f"<|im_start|>{m['role']}\n{think}{m['content']}" + "".join(f"\n<tool_call>{json.dumps(c['function'], ensure_ascii=False)}</tool_call>" for c in m.get("tool_calls", [])) + "<|im_end|>\n"
        return out + ("<|im_start|>assistant\n<think>\n" if add_generation_prompt else "")


if __name__ == "__main__":
    server = ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory() as folder:
        out = Path(folder) / "runs.jsonl"
        command = [sys.executable, "-X", "utf8", "collect.py", "--model", "fake", "--base", f"http://127.0.0.1:{server.server_port}", "--out", str(out), "--hours", "0.05", "--count", str(COUNT), "--chat-passes", "1", "--workers", "6"]
        first = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", cwd=Path(__file__).parent)
        runs = load(out)
        again = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", cwd=Path(__file__).parent)
        repeated = len(load(out)) - len(runs)
    assert first.returncode == 0 and again.returncode == 0, first.stdout[-1500:] + first.stderr[-1500:] + again.stderr[-1500:]
    wrong = [(r["id"], r["answer"], r["rounds"][-1]["messages"][-1]["content"][:300]) for r in runs if r["win"] == (r["id"] in LAZY)]
    assert not wrong, (len(wrong), wrong[:3])
    assert {r["id"] for r in runs} == {t["id"] for t in BY_QUESTION.values()}, "some tasks never ran"
    assert not repeated, f"{repeated} finished runs were done again"
    made = [(run, row) for run in runs for row in rows.rows_of(run)]
    for run, row in made:
        prompt, learned = rows.render(Tokenizer(), row)
        assert learned.startswith(row["reply"]["thinking"]) and learned.endswith("<|im_end|>") and learned.count("<|im_start|>") == 0
    text = json.dumps(seen, ensure_ascii=False)
    for private in (str(Path.home()), tempfile.gettempdir()):
        assert json.dumps(private)[1:-1] not in text, f"{private} reached the model"
    print(f"{len(runs)} runs, {sum(r['win'] for r in runs)} won, {len(made)} rows, {len(seen)} requests: as expected")
