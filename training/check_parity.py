"""Runs the same tool calls through the app (Rust) and harness.py and compares what the model reads.

python -X utf8 training/check_parity.py      (Windows, from the repository folder)
"""
import json, os, re, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import harness

FILES = {
    "src/a.py": "def add(a, b):\n    return a - b\n\n\ndef twice(x):\n    return add(x, x)\n",
    "src/b.py": "from a import add\n\nprint(add(1, 2))\n",
    "src/deep/deeper/c.py": "x = 1\n",
    "node_modules/x.py": "add(\n",
    "Dữ liệu/điểm thi.csv": "tên,điểm\nAn,8\nBình,7.5\n" + "".join(f"hs{i},{i % 11}\n" for i in range(900)),
    "crlf.txt": "một\r\nhai\r\n  ba\r\nhai\r\n", "empty.txt": "", "README.md": "# Dự án\n\nChạy `python src/b.py`.",
}
E1, E2, R = "edit", "write_file", "read_file"
CALLS = [
    ("list_dir", {}), ("list_dir", {"path": "src"}), ("list_dir", {"path": "./src/"}), ("list_dir", {"path": "nope"}), ("list_dir", {"path": "README.md"}), ("list_dir", {"path": ".."}),
    (R, {"path": "src/a.py"}), (R, {"path": "src\\a.py", "offset": 2, "limit": 2}), (R, {"path": "src/a.py", "offset": "5"}), (R, {"path": "src/a.py", "offset": 90}),
    (R, {"path": "Dữ liệu/điểm thi.csv"}), (R, {"path": "empty.txt"}), (R, {"path": "crlf.txt"}), (R, {"path": "missing.py"}), (R, {"path": "../x"}), (R, {"path": "src"}), (R, {"path": ""}),
    (R, {"file_path": {"type": "string", "value": "README.md"}}), (R, {"path": "C:/Windows/win.ini"}), (R, {"path": "a."}),
    ("grep", {"pattern": "add"}), ("grep", {"pattern": "ADD"}), ("grep", {"pattern": "add("}), ("grep", {"pattern": r"def \w+\(", "include": "*.py"}), ("grep", {"pattern": "hs1", "path": "Dữ liệu"}),
    ("grep", {"pattern": "return", "path": "src/a.py"}), ("grep", {"pattern": "zzz"}), ("grep", {"pattern": ""}), ("grep", {"pattern": "x", "path": "../"}), ("grep", {"pattern": "add", "include": "src/*.py"}),
    ("glob", {"pattern": "src/a.*"}), ("glob", {"pattern": "**/c.py"}), ("glob", {"pattern": "./README.*"}), ("glob", {"pattern": "*.zip"}), ("glob", {"pattern": "a.py", "path": "src"}), ("glob", {"pattern": "[ab].py", "path": "src/a.py"}),
    (E1, {"path": "src/a.py", "old_string": "    return a - b", "new_string": "    return a + b"}),
    (E1, {"path": "src/a.py", "old_string": "return", "new_string": "yield"}), (E1, {"path": "src/a.py", "old_string": "return a * b", "new_string": "x"}), (E1, {"path": "src/a.py", "old_string": "qqq", "new_string": "x"}),
    (E1, {"path": "src/a.py", "old_string": "1│ def add(a, b):\n2│     return a + b", "new_string": "1│ def add(a, b):\n2│     return b + a"}),
    (E1, {"path": "src/a.py", "old_string": "        def twice(x):\n            return add(x, x)", "new_string": "        def twice(x):\n            y = x\n            return add(y, y)"}),
    (E1, {"path": "src/a.py", "old_string": "return", "new_string": "return  ", "replace_all": True}),
    (E1, {"path": "src/a.py", "old_text": "def add", "new_text": "def plus"}), (E1, {"path": "src/a.py", "old_string": "", "new_string": "x"}), (E1, {"path": "src/a.py", "old_string": "def"}),
    (E1, {"path": "src/new.py", "old_string": "", "new_string": "y = 2\n"}), (E1, {"path": "nofolder/new.py", "old_string": "", "new_string": "y"}),
    (E1, {"path": "crlf.txt", "old_string": "một\nhai", "new_string": "one\ntwo"}), (E1, {"path": "crlf.txt", "old_string": "ba\n", "new_string": ""}), (R, {"path": "crlf.txt"}),
    (E2, {"path": "ghi chú.md", "content": "# Xin chào\n- một\n"}), (E2, {"path": "src/a.py", "content": ""}), (E2, {"path": "x.txt"}), (E2, {"path": "a:b.txt", "content": "x"}), (E2, {"path": "src", "content": "x"}),
    ("list_dir", {"path": "."}), (R, {"path": "ghi chú.md"}), ("delete_file", {"path": "ghi chú.md"}), ("delete_file", {"path": "ghi chú.md"}), ("delete_file", {"path": "src"}),
    ("run_command", {"command": "python -c \"print('xin chào'); raise SystemExit(3)\""}), ("run_command", {"command": "python src/b.py"}), ("run_command", {"command": "README.md"}),
    ("run_command", {"command": "python -m http.server"}), ("run_command", {"command": ""}), ("run_command", {"cmd": "python -c \"import time; print(1, flush=True); time.sleep(20)\"", "timeout": 3}),
]
ANSWERS = ["```\na\nb\n```", "```py\n" + "x\n" * 30, "chữ thường", "```\na\n```\n```\na\nb\nc\n```"]


def python_side(cap):
    with tempfile.TemporaryDirectory() as base:
        root = Path(os.path.realpath(base))
        for name, text in FILES.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(text.encode())
        return [harness.tree(root)] + [harness.run_tool(root, tool, args, cap) for tool, args in CALLS]


def main():
    cases = [{"files": FILES, "cap": cap, "calls": [{"tool": t, "args": a} for t, a in CALLS], "answers": ANSWERS} for cap in (6000, 1500)]
    with tempfile.TemporaryDirectory() as base:
        given, results = Path(base) / "cases.json", Path(base) / "results.json"
        given.write_text(json.dumps(cases), encoding="utf-8")
        run = subprocess.run(["cargo", "test", "--lib", "replay_tools", "--", "--ignored"], cwd=HERE.parent / "src-tauri", capture_output=True, text=True, encoding="utf-8", errors="replace",
                             env={**os.environ, "LIM_TRAINING_CASES": str(given), "LIM_TRAINING_RESULTS": str(results)})
        if not results.exists():
            sys.exit(run.stdout[-3000:] + run.stderr[-3000:])
        app = json.loads(results.read_text(encoding="utf-8"))
    wrong = 0
    for case, rust in zip(cases, app):
        for index, (a, b) in enumerate(zip(rust["outputs"], python_side(case["cap"]), strict=True)):
            a = re.sub(r"[A-Z]:\\[^\s\"']*?\\lim-training-[0-9a-f-]{36}", lambda _: harness.SHOWN_ROOT, a)
            same = a == b
            if not same:
                wrong += 1
                print(f"--- cap {case['cap']} {CALLS[index - 1] if index else 'tree'}\napp:    {a[:500]!r}\npython: {b[:500]!r}")
        if rust["blocks"] != [harness.longest_block(a) for a in ANSWERS]:
            wrong += 1
            print("longest_block", rust["blocks"])
    total = len(cases) * (len(CALLS) + 2)
    print(f"{total - wrong} / {total} the same")
    sys.exit(bool(wrong))


if __name__ == "__main__":
    main()
