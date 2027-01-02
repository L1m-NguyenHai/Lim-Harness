"""Turns winning runs into training rows: what the app sends, then the reply to learn.

The app sends earlier rounds without their thinking, so a row is one round: its request is the
prompt (not learned) and its reply, thinking included, is what is learned.

python rows.py --runs runs.jsonl --tokenizer Qwen/Qwen3.5-9B --out rows.jsonl --longest 6144
"""
import argparse, collections, json, random

import harness
from collect import load

MAX_CALLS, MAX_ROWS_PER_RUN, MAX_REPLY = 12, 6, 2000


def ordered_tools(which):
    """Ollama rewrites tools in the field order of its own types before the model reads them."""
    tools = harness.CONTRACT["chat_tools" if which == "chat" else "code_tools"] if which else None
    return tools and [{"type": "function", "function": {"name": t["function"]["name"], "description": t["function"]["description"], "parameters": {
        "type": "object", "required": t["function"]["parameters"].get("required", []),
        "properties": {k: {f: p[f] for f in ("type", "description") if f in p} for k, p in t["function"]["parameters"]["properties"].items()}}}} for t in tools]


def rows_of(run):
    """Rounds worth learning: none the app dropped and none whose call failed."""
    if not run["win"] or run["calls"] > MAX_CALLS:
        return []
    good = [r for r in run["rounds"] if not r.get("dropped") and not r.get("errors") and r["reply"]["done_reason"] != "length"
            and r["reply"]["eval_count"] <= MAX_REPLY and r["reply"]["thinking"].strip() and (r["reply"]["content"].strip() or r["reply"]["tool_calls"])]
    if len(good) > MAX_ROWS_PER_RUN:  # the answer always stays
        last = len(good) - 1
        good = [good[i] for i in sorted(random.Random(run["id"]).sample(range(last), MAX_ROWS_PER_RUN - 1)) + [last]]
    return good


def arguments(call):
    given = call["function"]["arguments"]
    return given if isinstance(given, dict) else harness.lenient(given)


def message(m):
    out = {"role": m["role"], "content": (m.get("content") or "").strip()}
    if m.get("tool_calls"):
        out["tool_calls"] = [{"type": "function", "function": {"name": c["function"]["name"], "arguments": arguments(c)}} for c in m["tool_calls"]]
    if m.get("tool_name"):
        out["name"] = m["tool_name"]
    return out


def render(tokenizer, row):
    """(prompt, reply) as text. The prompt must be the start of the whole conversation, or the model
    would learn something other than what it is asked at run time."""
    messages, tools, reply = [message(m) for m in row["messages"]], ordered_tools(row["tools"]), row["reply"]
    prompt = tokenizer.apply_chat_template(messages, tools=tools, tokenize=False, add_generation_prompt=True, enable_thinking=True)
    whole = tokenizer.apply_chat_template(messages + [{**message({"role": "assistant", **reply}), "reasoning_content": reply["thinking"].strip()}], tools=tools, tokenize=False, enable_thinking=True)
    if not whole.startswith(prompt) or not prompt.endswith("<think>\n"):
        raise ValueError("the chat template does not keep the prompt as it is:\n" + prompt[-200:] + "\n---\n" + whole[max(len(prompt) - 200, 0):len(prompt) + 200])
    return prompt, whole[len(prompt):].rstrip("\n")


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--runs", nargs="+", required=True)
    args.add_argument("--tokenizer", required=True)
    args.add_argument("--out", required=True)
    args.add_argument("--longest", type=int, default=6144)
    args = args.parse_args()
    from transformers import AutoTokenizer
    tokenizer = AutoTokenizer.from_pretrained(args.tokenizer)
    runs = {(r["id"], r["seed"]): r for path in args.runs for r in load(path)}
    if any(key[0].startswith("held") for key in runs):
        raise SystemExit("These runs hold evaluation tasks; they must not be trained on.")
    rows, dropped, families, shown = [], collections.Counter(), collections.Counter(), False
    for run in runs.values():
        kept = rows_of(run)
        dropped["rounds"] += len(run["rounds"]) - len(kept)
        for row in kept:
            prompt, reply = render(tokenizer, row)
            if not shown:
                shown = True
                print("── a row ──\n" + prompt[-600:] + "\n── learned ──\n" + reply[:600] + "\n──")
            head, tail = tokenizer(prompt, add_special_tokens=False)["input_ids"], tokenizer(reply, add_special_tokens=False)["input_ids"]
            if len(head) + len(tail) > args.longest:
                dropped["too long"] += 1
                continue
            families[run["family"]] += 1
            rows.append({"input_ids": head + tail, "labels": [-100] * len(head) + tail})
    random.Random(7).shuffle(rows)
    with open(args.out, "w", encoding="utf-8") as file:
        file.writelines(json.dumps(r) + "\n" for r in rows)
    lengths = sorted(len(r["input_ids"]) for r in rows) or [0]
    print(f"{len(rows)} rows from {sum(r['win'] for r in runs.values())} wins of {len(runs)} runs; {sum(lengths)} tokens, median {lengths[len(lengths) // 2]}, longest {lengths[-1]}; {dict(families)}; dropped {dict(dropped)}")


if __name__ == "__main__":
    main()
