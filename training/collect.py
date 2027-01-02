"""Lets a model do tasks in harness.py and writes every run, with its checks, to a JSONL file.

python collect.py --model qwen3.6:35b --out runs.jsonl --hours 10            the teacher, training tasks
python collect.py --model qwen3.5:9b --out base.jsonl --held --count 60      an evaluation
A run already in the file is not done again, so an interrupted session goes on where it stopped.
"""
import argparse, json, os, tempfile, threading, time
from concurrent.futures import ThreadPoolExecutor

import harness, tasks


def attempt(model, task, seed, deadline):
    started = time.time()
    with tempfile.TemporaryDirectory() as root:
        if task["kind"] == "chat":
            turn = harness.chat_turn(model, task["question"], task["persona"], seed=seed)
        else:
            tasks.place(root, task["files"])
            turn = harness.code_turn(model, root, task["question"], task["folder"], seed=seed, temperature=0.3, deadline=deadline)
        if turn.get("stopped") == "time":
            return None
        win = not turn.get("stopped") and bool(turn["answer"]) and all(tasks.passes(root, c, turn["answer"], task.get("files", {})) for c in task["checks"])
    return {"id": task["id"], "family": task["family"], "seed": seed, "question": task["question"], "win": win, "answer": turn["answer"], "stopped": turn.get("stopped", ""),
            "calls": turn.get("calls", 0), "errors": turn.get("errors", 0), "tokens": sum(r["reply"]["eval_count"] for r in turn["rounds"]), "seconds": round(time.time() - started, 1), "rounds": turn["rounds"]}


def plan(held, count, chat_passes):
    """Code and chat tasks mixed, so a run that stops early still has both."""
    chat = [(t, s) for s in range(1 if held else chat_passes) for t in tasks.chat_tasks(held)]
    code = ((tasks.code_task(seed, held), 0) for seed in range(count))
    chat = iter(chat)
    for index, item in enumerate(code):
        yield item
        if held or index % 3 == 0:
            extra = next(chat, None)
            if extra:
                yield extra
    yield from chat


def load(path):
    rows = []
    if os.path.exists(path):
        with open(path, encoding="utf-8") as file:
            for line in file:
                try:
                    rows.append(json.loads(line))
                except ValueError:
                    pass  # the line being written when the session ended
    return rows


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--model", required=True)
    args.add_argument("--out", required=True)
    args.add_argument("--base", default="http://127.0.0.1:11434")
    args.add_argument("--hours", type=float, default=10)
    args.add_argument("--count", type=int, default=100000)
    args.add_argument("--chat-passes", type=int, default=3)
    args.add_argument("--workers", type=int, default=2)
    args.add_argument("--tries", type=int, default=2)
    args.add_argument("--held", action="store_true")
    args = args.parse_args()
    model, deadline = harness.Ollama(args.model, args.base), time.time() + args.hours * 3600
    done = load(args.out)
    known, lock, trouble = {(r["id"], r["seed"]) for r in done}, threading.Lock(), []
    wins, total = sum(r["win"] for r in done), len(done)
    print(f"{args.model}: {total} runs already there", flush=True)
    if total and not open(args.out, "rb").read().endswith(b"\n"):
        open(args.out, "a").write("\n")

    def work(item):
        nonlocal wins, total
        task, first = item
        for extra in range(1 if args.held or task["kind"] == "chat" else args.tries):
            seed = 1000 * (first + extra) + 7
            with lock:
                if time.time() > deadline or len(trouble) >= 8 or (extra == 0 and (task["id"], seed) in known):
                    return
                if (task["id"], seed) in known:
                    continue
            try:
                run = attempt(model, task, seed, deadline)
            except Exception as error:
                with lock:
                    trouble.append(str(error))
                    print("error", task["id"], str(error)[:200], flush=True)
                time.sleep(5)
                return
            if run is None:
                return
            with lock:
                trouble.clear()
                with open(args.out, "a", encoding="utf-8") as file:
                    file.write(json.dumps(run, ensure_ascii=False) + "\n")
                wins, total = wins + run["win"], total + 1
                print(f"{total:5} {'ok  ' if run['win'] else 'miss'} {run['id']:34} {run['calls']:2} calls {run['tokens']:5} tokens {run['seconds']:6} s   won {wins}/{total}", flush=True)
            if run["win"]:
                return
    # Tasks are made as they are needed; the pool never holds more than a few.
    gate = threading.Semaphore(args.workers * 2)
    with ThreadPoolExecutor(args.workers) as pool:
        for item in plan(args.held, args.count, args.chat_passes):
            if time.time() > deadline or len(trouble) >= 8:
                break
            gate.acquire()
            pool.submit(work, item).add_done_callback(lambda _: gate.release())
    if len(trouble) >= 8:
        raise SystemExit("Stopped after 8 errors in a row: " + trouble[-1][:300])


if __name__ == "__main__":
    main()
