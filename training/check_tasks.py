"""Every task must fail when nothing is done and pass when it is solved (solved here by code)."""
import collections, json, re, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import bank, tasks


def solve(root, task):
    """Does the task without a model; returns the answer."""
    answer = []
    for path in Path(root).rglob("*.py"):
        text = path.read_text(encoding="utf-8")
        for f in bank.F:
            for bug in f["bugs"]:
                wrong, good = tasks.indent_code([{**f, "code": bank.broken(f, bug)}]), tasks.indent_code([f])
                body = lambda t: t[t.index("def "):].strip("\n")
                if body(wrong) in text and body(good) not in text:
                    text = text.replace(body(wrong), body(good))
        path.write_bytes(text.encode())
    for check in task["checks"]:
        if check["kind"] == "json":
            (Path(root) / check["path"]).write_text(json.dumps(check["value"]), encoding="utf-8")
        elif check["kind"] in ("number", "says"):
            answer.append(str(check.get("value") or check["any"][0]))
        elif check["kind"] == "module" and task["family"] == "feature":
            item = next(f for f in bank.F if f["name"] == check["function"])
            path = Path(root) / check["path"]
            text = path.read_text(encoding="utf-8")
            if f"def {item['name']}(" not in text:
                path.write_bytes((text + "\n\n" + item["code"]).encode())
        elif check["kind"] == "absent":
            new = next(c["function"] for c in task["checks"] if c.get("function", "").endswith("_" + check["word"]))
            for path in Path(root).rglob("*.py"):
                path.write_bytes(re.sub(rf"\b{check['word']}\b", new, path.read_text(encoding="utf-8")).encode())
    return ", ".join(answer)


def one(task):
    with tempfile.TemporaryDirectory() as root:
        tasks.place(root, task["files"])
        idle = all(tasks.passes(root, c, "", task["files"]) for c in task["checks"])
        answer = solve(root, task)
        return task, idle, all(tasks.passes(root, c, answer, task["files"]) for c in task["checks"])


if __name__ == "__main__":
    wanted = [tasks.code_task(seed, held) for held in (False, True) for seed in range(int(sys.argv[1]) if len(sys.argv) > 1 else 150)]
    bad = 0
    with ThreadPoolExecutor(6) as pool:
        for task, idle, solved in pool.map(one, wanted):
            if idle or not solved:
                bad += 1
                print("passes with nothing done" if idle else "cannot be solved", task["id"], task["question"])
    print(collections.Counter(t["family"] for t in wanted))
    train, held = {t["question"] for t in tasks.chat_tasks()}, {t["question"] for t in tasks.chat_tasks(True)}
    names = {f["name"] for f in bank.F}
    leaks = [t["id"] for t in wanted if t["id"].startswith("train") and any(re.search(rf"\b{n}\b", t["question"] + json.dumps(t["files"])) for n in tasks.HELD_OUT)]
    print(f"{len(wanted) - bad} / {len(wanted)} tasks sound; chat {len(train)} to train, {len(held)} held out, {len(train & held)} shared; {len(leaks)} leaks; {len(names)} functions")
    sys.exit(bool(bad or leaks or train & held))
