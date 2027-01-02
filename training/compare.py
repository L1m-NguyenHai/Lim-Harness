"""Two evaluations of the same held-out tasks side by side.

python compare.py base.jsonl tuned.jsonl
"""
import math, sys
from collections import defaultdict

from collect import load


def sign_test(better, worse):
    """Two-sided exact test over the tasks where only one of the two won."""
    n = better + worse
    return 1.0 if not n else min(1.0, 2 * sum(math.comb(n, k) for k in range(min(better, worse) + 1)) / 2 ** n)


def compare(before, after):
    a, b = ({(r["id"], r["seed"]): r for r in rows} for rows in (before, after))
    both = sorted(a.keys() & b.keys())
    groups = defaultdict(list)
    for key in both:
        groups["chat (feeling)" if a[key]["family"] == "chat" else "code"].append(key)
        if a[key]["family"] != "chat":
            groups["  " + a[key]["family"]].append(key)
    lines = [f"{len(both)} tasks done by both", f"{'':16}{'tasks':>6}{'before':>12}{'after':>12}{'gained':>8}{'lost':>6}{'p':>8}"]
    for name in sorted(groups, key=lambda n: (n.startswith("  "), n)):
        keys = groups[name]
        won = [(a[k]["win"], b[k]["win"]) for k in keys]
        gained, lost = sum(y and not x for x, y in won), sum(x and not y for x, y in won)
        before, after = sum(x for x, _ in won), sum(y for _, y in won)
        lines.append(f"{name:16}{len(keys):6}{before:5} {before / len(keys):6.1%}{after:5} {after / len(keys):6.1%}{gained:8}{lost:6}{sign_test(gained, lost):8.3f}")
    for label, rows in (("before", a), ("after", b)):
        code = [rows[k] for k in both if rows[k]["family"] != "chat"]
        if code:
            lines.append(f"{label}: {sum(r['tokens'] for r in code) / len(code):.0f} tokens, {sum(r['calls'] for r in code) / len(code):.1f} calls and {sum(r['errors'] for r in code) / len(code):.2f} failed calls a code task")
    return "\n".join(lines)


if __name__ == "__main__":
    print(compare(load(sys.argv[1]), load(sys.argv[2])))
