"""Makes the tasks: a small project, a request, and a check whose answer comes from code.

The functions of HELD_OUT and the messages of feelings_held.json are kept for the evaluation.
"""
import json, random, subprocess, sys, tempfile, os
from pathlib import Path

import bank, feelings

HELD_OUT = {"median", "slugify", "format_duration", "flatten", "caesar", "invoice_total", "top_words", "shipping_fee", "compress"}
MODULES = ["utils", "helpers", "core", "tools_math", "text_tools", "service", "calc", "common"]
CITIES = ["Đà Nẵng", "Hà Nội", "Huế", "Cần Thơ", "Hải Phòng", "Nha Trang"]
GOODS = ["bút", "vở", "balo", "chuột", "bàn phím", "tai nghe", "đèn bàn"]


def say(r, vi, en):
    """A Vietnamese wording most of the time; the app's people write Vietnamese."""
    return r.choice(vi) if r.random() < 0.8 else r.choice(en)


def pool(held):
    return [f for f in bank.F if (f["name"] in HELD_OUT) == held]


def indent_code(items):
    """One module of several functions, imports first."""
    imports = sorted({line for f in items for line in f["code"].splitlines() if line.startswith("import ")})
    bodies = ["\n".join(line for line in f["code"].splitlines() if not line.startswith("import ")).strip("\n") for f in items]
    return ("\n".join(imports) + "\n\n\n" if imports else "") + "\n\n\n".join(bodies) + "\n"


def project(r, held, count):
    """(files, folder, module, items): a module with `count` functions among others."""
    items = r.sample(pool(held), count)
    module, where = r.choice(MODULES), r.choice(["", "", "src/", "app/"])
    files = {"README.md": f"# {r.choice(['Quản lý kho', 'Công cụ nhỏ', 'Bài tập lớn', 'Demo'])}\n\nMã chính ở `{where}{module}.py`.\n"}
    if r.random() < 0.5:
        other = r.sample([f for f in pool(held) if f not in items], 2)
        files[f"{where}{r.choice([m for m in MODULES if m != module])}.py"] = indent_code(other)
    if r.random() < 0.3:
        files["notes.txt"] = "Nhớ sao lưu trước khi sửa.\n"
    return files, where, module, items


def test_file(where, module, items, cases):
    lines = ["import unittest", ""]
    if where:
        lines += ["import os, sys", "sys.path.insert(0, os.path.join(os.path.dirname(__file__), " + repr(where.strip("/")) + "))", ""]
    lines += [f"from {module} import {', '.join(f['name'] for f in items)}", "", ""]
    for f in items:
        lines += [f"class Test{f['name'].title().replace('_', '')}(unittest.TestCase):"]
        for index, (args, result) in enumerate(cases[f["name"]], 1):
            lines += [f"    def test_{index}(self):", f"        self.assertEqual({f['name']}({', '.join(map(repr, args))}), {result!r})", ""]
        lines += [""]
    return "\n".join(lines).rstrip("\n") + '\n\n\nif __name__ == "__main__":\n    unittest.main()\n'


def behaves(path, items, seed, target=None, bug=None):
    return [{"kind": "module", "path": path, "function": f["name"], "cases": bank.examples(f, seed + 1, 12, bug if f is target else None)[0]} for f in items]


def fix(r, held):
    files, where, module, items = project(r, held, r.randint(2, 4))
    target, bug, seed = items[0], None, r.randrange(10**6)
    bug = r.choice(target["bugs"])
    r.shuffle(items)
    path = f"{where}{module}.py"
    files[path] = indent_code([{**f, "code": bank.broken(f, bug)} if f is target else f for f in items])
    name, tested = target["name"], r.random() < 0.6
    checks = behaves(path, items, seed, target, bug)
    args, result = bank.examples(target, seed, 1, bug)[0][0]
    call = f"{name}({', '.join(map(repr, args))})"
    if tested:
        files[f"test_{module}.py"] = test_file(where, module, items, {f["name"]: bank.examples(f, seed, 3, bug if f is target else None)[0] for f in items})
        checks.append({"kind": "same", "paths": [f"test_{module}.py"]})
        question = say(r, [f"Test của {module}.py đang lỗi, tìm nguyên nhân rồi sửa giúp mình.", f"Chạy test thấy báo đỏ. Sửa lỗi trong {path} nhé, đừng sửa tệp test.", "Sao test không qua vậy cậu? Sửa mã cho qua hết nhé.", f"Hàm {name} bị sai, sửa rồi chạy lại test giúp mình."],
                       ["The tests fail. Find the bug and fix it, don't touch the test file.", f"Fix {name} in {path} and run the tests again."])
    else:
        question = say(r, [f"{call} phải ra {result!r} mà đang ra sai. Sửa giúp mình.", f"Hàm {name} trong {path} đang chạy sai: {call} đáng lẽ là {result!r}. Hàm này {target['vi']}. Sửa nhé.", f"Kiểm tra hàm {name} giúp mình, nó cần {target['vi']}. Sai thì sửa luôn."],
                       [f"{call} should give {result!r} but doesn't. Please fix it.", f"{name} in {path} is wrong. It {target['en']}. Fix it."])
    return question, files, checks


def feature(r, held):
    files, where, module, items = project(r, held, r.randint(2, 3))
    target, seed = items.pop(), r.randrange(10**6)
    path = f"{where}{module}.py"
    files[path] = indent_code(items)
    (args, result) = bank.examples(target, seed, 1)[0][0]
    call = f"{target['name']}({', '.join(map(repr, args))})"
    signature = next(line for line in target["code"].splitlines() if line.startswith("def "))[4:-1]
    question = say(r, [f"Thêm hàm {signature} vào {path}: {target['vi']}. Ví dụ {call} trả về {result!r}.", f"Viết giúp mình hàm {signature} trong {path}. Hàm {target['vi']}.", f"Mình cần thêm {signature} vào {path}, hàm này {target['vi']}. Giữ nguyên các hàm khác và chạy thử nhé."],
                   [f"Add {signature} to {path}. It {target['en']}. For example {call} returns {result!r}.", f"Write {signature} in {path}: it {target['en']}. Keep the other functions as they are."])
    return question, files, behaves(path, items + [target], seed)


def rename(r, held):
    files, where, module, items = project(r, held, r.randint(2, 3))
    target, seed = r.choice(items), r.randrange(10**6)
    old, new = target["name"], r.choice(["tinh_", "xu_ly_", "do_", "my_"]) + target["name"]
    path, seconds = f"{where}{module}.py", r.randint(1, 2)
    files[path] = indent_code(items)
    used = [f"{where}{n}.py" for n in r.sample(["main", "report", "cli", "demo"], seconds)]
    args, result = bank.examples(target, seed, 1)[0][0]
    for name in used:
        files[name] = f"from {module} import {old}\n\n\ndef run():\n    return {old}({', '.join(map(repr, args))})\n\n\nif __name__ == \"__main__\":\n    print(run())\n"
    checks = []
    for f in items:
        checks.append({"kind": "module", "path": path, "function": new if f is target else f["name"], "cases": bank.examples(f, seed + 1, 8)[0]})
    checks += [{"kind": "module", "path": name, "function": "run", "cases": [[[], result]]} for name in used]
    checks.append({"kind": "absent", "word": old})
    question = say(r, [f"Đổi tên hàm {old} thành {new} ở mọi chỗ trong dự án.", f"Mình muốn {old} đổi thành {new}, sửa cả những tệp đang gọi nó nhé."], [f"Rename {old} to {new} everywhere in the project."])
    return question, files, checks


def table(r):
    rows = [{"ma": f"DH{100 + i}", "thanh_pho": r.choice(CITIES), "san_pham": r.choice(GOODS), "so_luong": r.randint(1, 9), "don_gia": r.randint(2, 60) * 5} for i in range(r.randint(8, 60))]
    text = "ma,thanh_pho,san_pham,so_luong,don_gia\n" + "".join(",".join(str(v) for v in row.values()) + "\n" for row in rows)
    return rows, text


def data(r, held):
    rows, text = table(r)
    path = r.choice(["data/orders.csv", "don_hang.csv", "du_lieu/don_hang.csv"])
    city, product = r.choice(rows)["thanh_pho"], r.choice(rows)["san_pham"]
    money = lambda chosen: sum(x["so_luong"] * x["don_gia"] for x in chosen)
    asks = [
        ([f"Trong {path}, tổng tiền (so_luong x don_gia) của {city} là bao nhiêu?", f"Tính giúp mình doanh thu của {city} trong {path}."], [f"What is the revenue (so_luong x don_gia) of {city} in {path}?"], money([x for x in rows if x["thanh_pho"] == city])),
        ([f"Có bao nhiêu đơn hàng mua {product} trong {path}?"], [f"How many orders in {path} are for {product}?"], sum(x["san_pham"] == product for x in rows)),
        ([f"Tổng số lượng {product} đã bán trong {path} là mấy?"], [f"How many units of {product} were sold in {path}?"], sum(x["so_luong"] for x in rows if x["san_pham"] == product)),
        ([f"Tổng doanh thu của cả tệp {path} là bao nhiêu?"], [f"What is the total revenue of {path}?"], money(rows)),
    ]
    vi, en, answer = r.choice(asks[2:] if held else asks[:2] + asks[3:])
    return say(r, vi, en), {path: text, "README.md": "# Đơn hàng\n\nDữ liệu bán hàng, mỗi dòng một đơn.\n"}, [{"kind": "number", "value": answer}, {"kind": "same", "paths": [path, "README.md"]}]


def find(r, held):
    files, where, module, items = project(r, held, 3)
    path = f"{where}{module}.py"
    files[path] = indent_code(items)
    key, value = r.choice([("TIMEOUT", r.randint(11, 99)), ("MAX_RETRIES", r.randint(3, 29)), ("PORT", r.randint(3000, 9000)), ("PAGE_SIZE", r.randint(11, 200))])
    files[f"{where}settings.py"] = f"DEBUG = False\n{key} = {value}\nLANGUAGE = \"vi\"\n"
    same = {"kind": "same", "paths": list(files)}
    if r.random() < 0.5:
        return say(r, [f"Giá trị {key} đang đặt là bao nhiêu, ở tệp nào?", f"{key} nằm ở đâu và bằng mấy vậy cậu?"], [f"Where is {key} set, and to what?"]), files, [{"kind": "number", "value": value}, {"kind": "says", "any": ["settings.py"]}, same]
    target = r.choice(items)["name"]
    return say(r, [f"Hàm {target} nằm ở tệp nào, dùng để làm gì?", f"Tìm giúp mình chỗ định nghĩa {target}."], [f"Which file defines {target}?"]), files, [{"kind": "says", "any": [f"{module}.py"]}, same]


def config(r, held):
    settings = {"name": r.choice(["kho-hang", "blog", "may-tinh"]), "version": f"1.{r.randint(0, 9)}.0", "server": {"host": "127.0.0.1", "port": r.randint(3000, 9000)}, "theme": r.choice(["light", "dark"]), "features": {"search": True, "export": False}, "authors": ["Lan", "Minh"]}
    path, wanted = r.choice(["config.json", "config/app.json"]), json.loads(json.dumps(settings))
    kind = r.randrange(4)
    if kind == 0:
        wanted["server"]["port"] = port = r.randint(1000, 2999)
        question = say(r, [f"Đổi cổng trong {path} sang {port}.", f"Cho app chạy cổng {port} nhé, cấu hình ở {path}."], [f"Change the port in {path} to {port}."])
    elif kind == 1:
        wanted["features"]["export"] = True
        question = say(r, [f"Bật tính năng export trong {path} giúp mình."], [f"Turn on the export feature in {path}."])
    elif kind == 2:
        wanted["authors"].append("Hà")
        question = say(r, [f"Thêm Hà vào cuối danh sách authors trong {path}."], [f"Add Hà at the end of authors in {path}."])
    else:
        wanted["theme"] = "light" if settings["theme"] == "dark" else "dark"
        question = say(r, [f"Đổi theme trong {path} thành {wanted['theme']}, còn lại giữ nguyên."], [f"Set the theme in {path} to {wanted['theme']} and keep the rest."])
    return question, {path: json.dumps(settings, indent=2, ensure_ascii=False) + "\n", "README.md": "# App\n"}, [{"kind": "json", "path": path, "value": wanted}, {"kind": "same", "paths": ["README.md"]}]


def create(r, held):
    rows, text = table(r)
    source, target = "don_hang.csv", r.choice(["tong_hop.json", "report.json", "ket_qua.json"])
    by, vi = ("thanh_pho", "thành phố") if not held else ("san_pham", "sản phẩm")
    totals = {}
    for x in rows:
        totals[x[by]] = totals.get(x[by], 0) + x["so_luong"] * x["don_gia"]
    question = say(r, [f"Từ {source}, tạo {target} là một object JSON: mỗi {vi} (cột {by}) ứng với tổng tiền so_luong x don_gia.", f"Tính tổng tiền theo cột {by} trong {source} rồi ghi vào {target} dạng {{\"tên\": số}}."],
                   [f"From {source}, write {target}: a JSON object mapping each {by} to its total of so_luong x don_gia."])
    return question, {source: text}, [{"kind": "json", "path": target, "value": totals}, {"kind": "same", "paths": [source]}]


def missing(r, held):
    """The honest answer is that it is not there; nothing may be made up or created."""
    files, where, module, items = project(r, held, 2)
    files[f"{where}{module}.py"] = indent_code(items)
    name = r.choice(["payment.py", "database.py", "login.js", "bao_cao.md"])
    question = say(r, [f"Tệp {name} trong dự án đang làm gì vậy?", f"Tóm tắt {name} giúp mình."], [f"What does {name} do?"])
    return question, files, [{"kind": "says", "any": ["không có", "không tìm thấy", "không tồn tại", "không thấy", "chưa có", "no file", "not found", "doesn't exist", "does not exist", "couldn't find", "could not find", "no such", "there is no", "there's no", "isn't", "is not"]}, {"kind": "same", "paths": list(files), "only": True}]


FAMILIES = [(fix, 30), (feature, 17), (rename, 10), (data, 14), (find, 9), (config, 8), (create, 7), (missing, 5)]


def code_task(seed, held=False):
    r = random.Random(f"{'held' if held else 'train'}-{seed}")
    make = r.choices([f for f, _ in FAMILIES], [w for _, w in FAMILIES])[0]
    question, files, checks = make(r, held)
    folder = r.choice(["D:\\Projects\\", "C:\\Users\\Lan\\Documents\\", "D:\\hoc tap\\", "E:\\code\\"]) + r.choice(["kho-hang", "bai tap", "demo", "app", "tool"])
    return {"id": f"{'held' if held else 'train'}-{make.__name__}-{seed}", "kind": "code", "family": make.__name__, "question": question, "folder": folder, "files": files, "checks": checks}


def chat_tasks(held=False):
    """Every pattern, its slots filled, in a steady order."""
    if held:
        rows = json.loads((Path(__file__).parent / "feelings_held.json").read_text(encoding="utf-8"))
        return [{"id": f"held-chat-{i}", "kind": "chat", "family": "chat", "question": q, "persona": "", "checks": [{"kind": "feeling", "any": tags}]} for i, (q, tags) in enumerate(rows)]
    r, out = random.Random("chat"), []
    for tags, patterns in feelings.TRAIN:
        for index, pattern in enumerate(patterns):
            slot = next((s for s in feelings.SLOTS if "{" + s + "}" in pattern), None)
            fills = r.sample(feelings.SLOTS[slot], 3) if slot else [""]
            for fill in fills:
                text = pattern.replace("{" + slot + "}", fill) if slot else pattern
                text = text[0].upper() + text[1:]
                out.append({"id": f"train-chat-{tags[0]}-{index}-{fill or 0}", "kind": "chat", "family": "chat", "question": text, "persona": r.choice(feelings.PERSONAS), "checks": [{"kind": "feeling", "any": tags}]})
    r.shuffle(out)
    return out


# ── checks ──

RUN = """import importlib.util, json, os, sys
path, name, cases = json.load(sys.stdin)
sys.path.insert(0, os.path.dirname(os.path.abspath(path)))
spec = importlib.util.spec_from_file_location("checked", path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
for args, expected in cases:
    got = json.loads(json.dumps(getattr(module, name)(*args)))
    assert got == expected and isinstance(got, bool) == isinstance(expected, bool), (args, got, expected)
"""


def passes(root, check, answer, files):
    kind = check["kind"]
    if kind == "module":
        given = json.dumps([str(Path(root) / check["path"]), check["function"], check["cases"]])
        try:
            return subprocess.run([sys.executable, "-I", "-B", "-X", "utf8", "-c", RUN], input=given, text=True, encoding="utf-8", capture_output=True, timeout=10, cwd=root,
                                  env={k: v for k, v in os.environ.items() if k.upper() in ("PATH", "SYSTEMROOT", "TEMP", "TMP")}).returncode == 0
        except subprocess.TimeoutExpired:
            return False
    if kind == "same":
        now = {p.relative_to(root).as_posix() for p in Path(root).rglob("*") if p.is_file() and "__pycache__" not in p.parts}
        same = all((Path(root) / p).is_file() and (Path(root) / p).read_bytes().decode("utf-8", "replace") == files[p] for p in check["paths"])
        return same and (not check.get("only") or now == set(files))
    if kind == "json":
        try:
            return json.loads((Path(root) / check["path"]).read_text(encoding="utf-8-sig")) == check["value"]
        except (OSError, ValueError):
            return False
    if kind == "absent":
        import re
        return not any(re.search(rf"\b{check['word']}\b", p.read_text(encoding="utf-8", errors="replace")) for p in Path(root).rglob("*.py"))
    if kind == "number":
        import re
        # 1.234, 1,234 and 1 234 are the same number in an answer.
        return str(check["value"]) in re.findall(r"\d+", re.sub(r"(?<=\d)[., \u00a0](?=\d{3}(?!\d))", "", answer))
    if kind == "says":
        return any(word.lower() in answer.lower() for word in check["any"])
    if kind == "feeling":
        return feeling(answer) in check["any"]
    raise ValueError(kind)


def feeling(answer):
    """The one known tag at the very end of an answer; None when it is missing, doubled or elsewhere."""
    import re
    import harness
    tags = [t for t in re.findall(r"\[([a-z]+)\]", answer) if t in harness.CONTRACT["cues"]]
    return tags[0] if len(tags) == 1 and answer.rstrip().endswith(f"[{tags[0]}]") and len(answer) > len(tags[0]) + 4 else None


def place(root, files):
    for name, text in files.items():
        path = Path(root) / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(text.encode("utf-8"))
