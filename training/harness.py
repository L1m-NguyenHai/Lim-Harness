"""The app's Code agent and chat turn in Python, for machines where the app does not run (Kaggle).

Prompts and tool schemas come from contract.json, written by the app itself
(src-tauri/src/agent/training.rs). The tools and the loop follow src-tauri/src/agent: files.rs,
code.rs, edit.rs, shell.rs, session.rs and the guards of the Code agent. check_parity.py runs the
same calls through both and compares what the model reads.
"""
import atexit, base64, datetime, json, os, re, shutil, signal, subprocess, tempfile, urllib.error, urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
CONTRACT = json.loads((HERE / "contract.json").read_text(encoding="utf-8"))
SKIPPED = {".git", "node_modules", "target", "dist", "build", ".venv", "__pycache__"}
CONTEXT = 16384


class ToolError(Exception):
    pass


def size(text):
    return len(text.encode("utf-8"))


def truncate(text, cap):
    data = text.encode("utf-8")
    if len(data) <= cap:
        return text
    head = data[:cap].decode("utf-8", "ignore")
    return f"{head}\n…[đã cắt bớt {len(data) - size(head)} byte]"


def rust_lines(text):
    """str::lines: split on \\n, drop one trailing \\r and the last empty piece."""
    lines = text.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    return [line[:-1] if line.endswith("\r") else line for line in lines]


def resolve(root, tool, value):
    """harness_core::workspace::workspace_path; also refuses what Windows would."""
    value = (value or "").strip()
    bad = ToolError("Đường dẫn tệp không hợp lệ trong thư mục làm việc.")
    if re.match(r"^([A-Za-z]:[\\/]|\\\\)", value):
        raise ToolError("Đường dẫn nằm ngoài thư mục làm việc.")
    if re.match(r"^([A-Za-z]:|[\\/])", value):
        raise bad
    parts = [p for p in re.split(r"[\\/]+", value) if p not in ("", ".")]
    if ".." in parts:
        raise bad
    target = root
    for index, part in enumerate(parts):
        if ":" in part or part.endswith((".", " ")):
            raise ToolError("Tên tệp không hợp lệ trong thư mục làm việc.")
        last = index == len(parts) - 1
        target = target / part
        if target.is_symlink():
            raise ToolError("Tệp hoặc thư mục không khả dụng trong thư mục làm việc.")
        if not target.exists():
            if last and tool in ("write_file", "edit"):
                continue
            raise ToolError("Tệp hoặc thư mục không khả dụng trong thư mục làm việc.")
        if (target.is_dir() if (not last or tool == "list_dir") else target.is_file()) is False:
            raise ToolError("Tệp hoặc thư mục không khả dụng trong thư mục làm việc.")
    if tool != "list_dir" and target == root:
        raise ToolError("Chọn một tệp trong thư mục làm việc.")
    return target


def shown(root, path):
    """relative_display: "/" up to the first space of the path, "\\" after it, as on Windows."""
    head, space, rest = re.match(r"(\S*)(\s?)(.*)", path.relative_to(root).as_posix(), re.S).groups()
    return head + space + rest.replace("/", "\\")


def walk(folder, depth=1):
    """(depth, path) in name order, without skipped folders and links; a file is itself."""
    if folder.is_file():
        yield 0, folder
        return
    for entry in sorted(folder.iterdir(), key=lambda p: p.name):
        if entry.is_symlink() or (entry.is_dir() and entry.name in SKIPPED):
            continue
        yield depth, entry
        if entry.is_dir():
            yield from walk(entry, depth + 1)


def tree(root, depth=2, most=100):
    entries = ["  " * (d - 1) + p.name + ("/" if p.is_dir() else "") for d, p in walk(root) if d <= depth]
    text = "Các tệp trong thư mục dự án:\n" + "\n".join(entries[:most])
    return text + (f"\n… còn {len(entries) - most} mục" if len(entries) > most else "")


def read_text(path):
    data = path.read_bytes()
    if len(data) > 1_000_000:
        raise ToolError("Tệp lớn hơn 1 MB")
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        raise ToolError("Tệp không phải văn bản UTF-8. read_file đọc được tệp chữ (.txt, .md, .csv, mã nguồn…), .pdf và .docx.")


def write_text(path, text):
    path.write_bytes(text.encode("utf-8"))


def list_dir(root, path):
    entries = []
    for entry in path.iterdir():
        if entry.is_symlink():
            continue
        entries.append(f"[thư mục] {entry.name}" if entry.is_dir() else f"{entry.name} ({entry.stat().st_size} byte)")
    entries.sort(key=lambda e: e.encode("utf-8"))
    return f"{shown(root, path)} ({len(entries)} mục):\n" + "\n".join(entries)


def read_lines(root, path, offset, limit, cap):
    lines = rust_lines(read_text(path))
    total = len(lines)
    if total == 0:
        return f"{shown(root, path)} (tệp trống)"
    start = max(offset, 1)
    if start > total:
        raise ToolError(f"Tệp chỉ có {total} dòng.")
    out, used = [], 0
    for index in range(start - 1, min(total, start - 1 + max(limit, 1))):
        line = f"{index + 1}│ {lines[index]}"
        if used + size(line) > max(cap - 300, 0) and out:
            break
        used += size(line) + 1
        out.append(line)
    end = start + len(out) - 1
    text = f"{shown(root, path)} (dòng {start}–{end} / {total})\n" + "\n".join(out)
    return text + (f"\n… còn {total - end} dòng, đọc tiếp với offset={end + 1}" if end < total else "")


def glob_regex(pattern):
    out, i = "", 0
    while i < len(pattern):
        if pattern.startswith("**/", i):
            out, i = out + "(?:.*/)?", i + 3
        elif pattern.startswith("**", i):
            out, i = out + ".*", i + 2
        elif pattern[i] == "*":
            out, i = out + "[^/]*", i + 1
        elif pattern[i] == "?":
            out, i = out + "[^/]", i + 1
        elif pattern[i] == "[" and "]" in pattern[i + 2:]:
            end = pattern.index("]", i + 2)
            body = pattern[i + 1:end]
            out, i = out + "[" + ("^" + body[1:] if body.startswith("!") else body).replace("\\", "\\\\") + "]", end + 1
        else:
            out, i = out + re.escape(pattern[i]), i + 1
    return re.compile(out + r"\Z", re.I | re.S)


def fits(pattern, path):
    return glob_regex(pattern).match(path if "/" in pattern else path.rsplit("/", 1)[-1]) is not None


def folder(root, args):
    value = str(args.get("path") or "")
    try:
        return resolve(root, "list_dir", value)
    except ToolError:
        return resolve(root, "read_file", value)


def below(base, path):
    return path.name if base == path else path.relative_to(base).as_posix()


def glob_files(root, base, pattern):
    if not pattern:
        raise ToolError("Thiếu pattern, ví dụ *.py")
    clean = pattern
    while clean.startswith("./"):
        clean = clean[2:]
    found = [p for _, p in walk(base) if p.is_file() and fits(clean, below(base, p))]
    if not found:
        return f"Không có tệp nào khớp {pattern}."
    found.sort(key=lambda p: -p.stat().st_mtime_ns)
    text = "\n".join(below(root, p) for p in found[:200])
    return text + (f"\n… còn {len(found) - 200} tệp" if len(found) > 200 else "")


def grep_files(root, base, pattern, include):
    if not pattern:
        raise ToolError("Thiếu pattern cần tìm.")
    flags = 0 if any(c.isupper() for c in pattern) else re.I
    try:
        regex = re.compile(pattern, flags)
    except re.error:
        regex = re.compile(re.escape(pattern), flags)
    lines, more = [], 0
    for _, path in walk(base):
        if not path.is_file() or path.stat().st_size > 1_000_000 or (include and not fits(include, below(base, path))):
            continue
        data = path.read_bytes()
        if b"\0" in data[:8192]:
            continue
        try:
            text = data.decode("utf-8")
        except UnicodeDecodeError:
            continue
        for number, line in enumerate(rust_lines(text), 1):
            if regex.search(line):
                if len(lines) < 100:
                    lines.append(f"{below(root, path)}:{number}: {line.strip()[:200]}")
                else:
                    more += 1
    if not lines:
        return f"Không có dòng nào khớp {pattern}."
    return "\n".join(lines) + (f"\n… còn {more} dòng khớp" if more else "")


# ── edit ──

def unmarked(text):
    lines = text.split("\n")
    if not all(re.match(r"\d*│ ?", line) for line in lines if line.strip()):
        return None
    out = "\n".join(re.sub(r"^\d*│ ?", "", line) for line in lines)
    return out if out.strip() else None


def indent(line):
    return len(line) - len(line.lstrip(" \t"))


def dedent(lines):
    least = min((indent(line) for line in lines if line.strip()), default=0)
    return least, [line[least:].rstrip() if line.strip() else "" for line in lines]


def many(count):
    return ToolError(f"Đoạn cần sửa xuất hiện {count} chỗ; thêm vài dòng xung quanh cho khác nhau hoặc đặt replace_all=true.")


def shifted(text, old, new):
    crlf = "\r\n" in text
    lines = text.replace("\r\n", "\n").split("\n")
    old_lines = old.replace("\r\n", "\n").rstrip("\n").split("\n")
    old_least, wanted = dedent(old_lines)
    if not any(wanted) or len(old_lines) > len(lines):
        return None
    count = len(old_lines)
    found = [i for i in range(len(lines) - count + 1) if dedent(lines[i:i + count])[1] == wanted]
    if not found:
        return None
    if len(found) > 1:
        raise many(len(found))
    start = found[0]
    block = lines[start:start + count]
    first = next((line for line in block if line.strip()), "")
    pad = "\t" if first.startswith("\t") else " "
    shift = dedent(block)[0] - old_least
    moved = [pad * max(indent(line) + shift, 0) + line.lstrip(" \t") if line.strip() else ""
             for line in new.replace("\r\n", "\n").rstrip("\n").split("\n")]
    joined = "\n".join(lines[:start] + moved + lines[start + count:])
    return joined.replace("\n", "\r\n") if crlf else joined


def nearby(text, old):
    lines = rust_lines(text)
    first = next((line.strip() for line in rust_lines(old) if line.strip()), "")
    words = old.split()
    picked = [i for i, line in enumerate(lines) if first and first in line][:5]
    if not picked:
        scored = [(sum(w in words for w in line.split()), i) for i, line in enumerate(lines)]
        picked = sorted(i for _, i in sorted((s for s in scored if s[0]), key=lambda s: (-s[0], s[1]))[:5])
    if not picked:
        return "(không có dòng nào gần giống; hãy read_file trước)"
    return "\n".join(f"{i + 1}│ {lines[i]}" for i in picked)


def apply_edit(text, old, new, everywhere):
    def fit(part):
        part = part.replace("\r\n", "\n")
        return part.replace("\n", "\r\n") if "\r\n" in text else part
    old, new = fit(old), fit(new)
    if not old:
        raise ToolError("old_string trống; chép nguyên văn đoạn cần thay.")
    count = text.count(old)
    if count == 0:
        stripped = unmarked(old)
        if stripped is not None:
            return apply_edit(text, stripped, unmarked(new) or new, everywhere)
        result = shifted(text, old, new)
        if result is None:
            raise ToolError("Không tìm thấy đoạn cần sửa (old_string phải chép nguyên văn, kể cả khoảng trắng đầu dòng). "
                            f"Các dòng gần giống:\n{nearby(text, old)}")
        return result
    if count > 1 and not everywhere:
        raise many(count)
    return text.replace(old, new)


def line_diff(before, after):
    a, b = rust_lines(before), rust_lines(after)
    head = 0
    while head < min(len(a), len(b)) and a[head] == b[head]:
        head += 1
    tail = 0
    while tail < min(len(a), len(b)) - head and a[-1 - tail] == b[-1 - tail]:
        tail += 1
    return "\n".join([f"@@ dòng {head + 1}"] + [f"- {line}" for line in a[head:len(a) - tail]] + [f"+ {line}" for line in b[head:len(b) - tail]])


def edit(root, path, args):
    old, new = args.get("old_string"), args.get("new_string")
    old = old if isinstance(old, str) else ""
    if not isinstance(new, str):
        raise ToolError("Thiếu new_string.")
    if not old:
        if path.exists():
            raise ToolError(f"Tệp {shown(root, path)} đã có; đặt old_string là đoạn cần thay (đọc tệp trước).")
        before, after = "", new
    else:
        if not path.exists():
            raise ToolError(f"Không đọc được {shown(root, path)}: The system cannot find the file specified. (os error 2)")
        before = read_text(path)
        after = apply_edit(before, old, new, args.get("replace_all") is True)
    write_text(path, after)
    return f"{'Đã sửa' if before else 'Đã tạo'} {shown(root, path)}\n{truncate(line_diff(before, after), 1500)}"


# ── run_command ──

SERVER = re.compile(r"\bhttp\.server\b|SimpleHTTPServer|\b(npm|yarn|pnpm)\s+(run\s+)?(dev|start|serve|preview)\b|\bnpx\s+(serve|http-server|live-server)\b"
                    r"|\bnpx\s+vite(\s+(dev|serve|preview)\b|\s*$)|(^|[\s;&|])(live-server|http-server)\b|\bphp\s+-S\b|\bflask\s+run\b|\buvicorn\b|manage\.py\s+runserver", re.I)
# PowerShell keeps a cache in the home folder; it must not land in the project.
HOME = tempfile.mkdtemp(prefix="open-harness-home-")
atexit.register(shutil.rmtree, HOME, ignore_errors=True)
POWERSHELL = shutil.which("powershell.exe") or shutil.which("pwsh")
# What the model is told its folder is, so nothing it reads names the machine the data comes from.
SHOWN_ROOT = "D:\\Projects\\app"


def run_command(root, args, cap, shown_root=SHOWN_ROOT):
    command = str(args.get("command") or "").strip()
    if not command:
        raise ToolError("Thiếu lệnh cần chạy.")
    if not re.search(r"\s", command) and Path(command).suffix.lower() not in (".ps1", ".bat", ".cmd", ".exe"):
        try:
            resolve(root, "read_file", command)
        except ToolError:
            pass
        else:
            raise ToolError(f"{command} là tệp, không phải lệnh. Muốn xem nội dung thì dùng read_file với path=\"{command}\"; muốn chạy script Python thì dùng lệnh python {command}.")
    if SERVER.search(command):
        raise ToolError(f"{command} mở một máy chủ chạy liên tục nên Lim không chạy lệnh này (nó chỉ treo tới hết giờ). Trang tĩnh HTML/CSS/JS không cần máy chủ: người dùng mở thẳng index.html trong trình duyệt. Nếu thật sự cần máy chủ, hãy dừng và nói người dùng tự chạy lệnh này.")
    # Windows PowerShell 5.1, which the app uses, has no && or ||; PowerShell 7 on Linux does.
    chain = re.search(r"&&|\|\|", re.sub(r"'[^']*'|\"[^\"]*\"", "", command))
    if chain and os.name != "nt":
        return f"Mã thoát: 1\n--- stderr ---\nThe token '{chain[0]}' is not a valid statement separator in this version."
    timeout = args.get("timeout")
    timeout = min(max(timeout, 1), 300) if isinstance(timeout, int) else 60
    if os.name != "nt":
        timeout = min(timeout, 60)
    if POWERSHELL:
        script = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $OutputEncoding=[Text.Encoding]::UTF8; $ProgressPreference='SilentlyContinue'\n" + command
        line = [POWERSHELL, "-NoProfile", "-NonInteractive", "-EncodedCommand", base64.b64encode(script.encode("utf-16-le")).decode()]
    else:
        line = ["bash", "-c", command]
    # The commands come from a model: they get a bare environment, no keys of this machine.
    env = {k: v for k, v in os.environ.items() if k.upper() in ("PATH", "PATHEXT", "SYSTEMROOT", "TEMP", "TMP", "LANG", "COMSPEC", "PSMODULEPATH")}
    env.update(PYTHONIOENCODING="utf-8", PYTHONUTF8="1", PYTHONDONTWRITEBYTECODE="1", NO_COLOR="1", HOME=HOME, USERPROFILE=HOME, POWERSHELL_TELEMETRY_OPTOUT="1", DOTNET_SYSTEM_GLOBALIZATION_INVARIANT="1")
    child = subprocess.Popen(line, cwd=root, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=os.name != "nt")
    late = False
    try:
        out, err = child.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        late = True
        if os.name == "nt":
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(child.pid)], capture_output=True)
        else:
            os.killpg(child.pid, signal.SIGKILL)
        out, err = child.communicate()

    def text(data):
        cut = len(data) > cap
        body = data[-cap:].decode("utf-8", "replace").lstrip("\ufffd").rstrip()
        body = re.sub(r"\r?\n", "\r\n", body)  # what programs print on Windows
        body = re.sub(r"\x1b\[[0-9;]*m", "", body)
        for real in {str(root), os.path.realpath(root)}:
            body = re.sub(re.escape(real) + r"([^\s\"':,)]*)", lambda m: shown_root + m[1].replace("/", "\\"), body)
        return f"(đã bỏ phần đầu)\n{body}" if cut else body
    out, err = text(out), text(err)
    body = ("\n" + out if out else "") + ("\n--- stderr ---\n" + err if err else "")
    if late:
        raise ToolError(f"Lệnh bị dừng sau {timeout} giây. Lệnh chạy liên tục (máy chủ, chế độ theo dõi) thì đừng chạy lại; nói người dùng tự chạy.{body}")
    return f"Mã thoát: {child.returncode}{body}"


def whole(value, default):
    return value if isinstance(value, int) and not isinstance(value, bool) and value >= 0 else default


def run_tool(root, name, args, cap, shown_root=SHOWN_ROOT):
    """One call as agent/session.rs runs it for the Code agent; errors come back as text."""
    args = lenient(args)
    try:
        if name == "current_time":
            text = datetime.datetime.now().strftime("Bây giờ là %H:%M:%S ngày %d/%m/%Y (múi giờ UTC+07:00) trên máy người dùng.")
        elif name == "run_command":
            return run_command(root, args, cap, shown_root)
        elif name in ("glob", "grep"):
            base, pattern = folder(root, args), str(args.get("pattern") or "").strip()
            text = glob_files(root, base, pattern) if name == "glob" else grep_files(root, base, pattern, str(args.get("include") or "").strip())
        else:
            path = resolve(root, name, str(args.get("path") or ""))
            if name == "list_dir":
                text = list_dir(root, path)
            elif name == "read_file":
                text = read_lines(root, path, whole(args.get("offset"), 1), whole(args.get("limit"), 400), cap)
            elif name == "edit":
                text = edit(root, path, args)
            elif name == "write_file":
                if not isinstance(args.get("content"), str):
                    raise ToolError("Thiếu nội dung tệp.")
                if path.suffix.lower() in (".docx", ".pdf"):
                    raise ToolError("Lim chưa tạo được tệp PDF. Hãy tạo tệp .docx (viết nội dung bằng Markdown) hoặc .md thay thế.")
                write_text(path, args["content"])
                text = f"Đã ghi {size(args['content'])} byte vào {shown(root, path)}"
            elif name == "delete_file":
                path.unlink()
                text = f"Đã xoá {shown(root, path)}"
            else:
                return "Công cụ này không khả dụng cho lượt hiện tại."
        return truncate(text, cap)
    except ToolError as error:
        return f"Lỗi: {error}"


def lenient(args):
    """agent/repair.rs lenient_args."""
    if isinstance(args, str):
        try:
            args = json.loads(args)
        except ValueError:
            args = {}
    args = dict(args) if isinstance(args, dict) else {}
    for key, value in args.items():
        if isinstance(value, dict) and "value" in value and set(value) <= {"value", "type"}:
            args[key] = value["value"]
    for name, others in (("path", ("file_path", "filepath", "file", "filename")), ("old_string", ("old_text", "oldText", "old", "search")),
                         ("new_string", ("new_text", "newText", "new", "replace")), ("command", ("cmd",))):
        if name not in args:
            other = next((o for o in others if o in args), None)
            if other:
                args[name] = args.pop(other)
    for key in ("offset", "limit", "timeout"):
        if isinstance(args.get(key), str) and args[key].strip().isdigit():
            args[key] = int(args[key])
    return args


def longest_block(text):
    longest, current = 0, None
    for line in rust_lines(text):
        if line.lstrip().startswith("```"):
            if current is None:
                current = 0
            else:
                longest, current = max(longest, current), None
        elif current is not None:
            current += 1
    return max(longest, current or 0)


# ── the model ──

class Ollama:
    def __init__(self, model, base="http://127.0.0.1:11434", timeout=900):
        self.model, self.base, self.timeout = model, base, timeout

    def __call__(self, request):
        """{"thinking", "content", "tool_calls", "done_reason", "eval_count"}"""
        body = json.dumps({"model": self.model, "stream": False, **request}).encode()
        call = urllib.request.Request(self.base + "/api/chat", body, {"Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(call, timeout=self.timeout) as reply:
                data = json.load(reply)
        except urllib.error.HTTPError as error:
            raise RuntimeError(f"{error.code}: {error.read().decode('utf-8', 'replace')[:300]}")
        message = data.get("message") or {}
        return {"thinking": message.get("thinking") or "", "content": message.get("content") or "", "tool_calls": message.get("tool_calls") or [],
                "done_reason": data.get("done_reason"), "eval_count": data.get("eval_count") or 0}


def tokens(text):
    return (size(text) + 2) // 3 + 4


def code_system(folder):
    return CONTRACT["system_prompt"] + "\n\n" + CONTRACT["code_instructions"].replace('"WORKSPACE"', json.dumps(folder, ensure_ascii=False))


def chat_system(persona=""):
    return "\n\n".join([CONTRACT["system_prompt"], "\n".join(p for p in (persona, CONTRACT["feeling_prompt"]) if p)])


def calls_of(reply):
    return [{"function": {"name": c["function"]["name"], "arguments": c["function"].get("arguments") or {}}} for c in reply["tool_calls"] if c.get("function", {}).get("name")]


def code_turn(model, root, question, shown_root=SHOWN_ROOT, context=CONTEXT, max_rounds=None, seed=None, temperature=0.3, deadline=None):
    """A Code turn with every edit and command allowed. Returns the answer and every request to the
    model with its reply: one round is one training row."""
    root = Path(os.path.realpath(root))
    most = max_rounds or CONTRACT["max_rounds"]
    system, tools = code_system(shown_root), CONTRACT["code_tools"]
    messages = [{"role": "system", "content": system}, {"role": "user", "content": question},
                {"role": "assistant", "content": "", "tool_calls": [{"function": {"name": "project_tree", "arguments": {}}}]},
                {"role": "tool", "tool_name": "project_tree", "content": tree(root)}]
    # fit(): Code keeps at least half the window for writing. The budget is taken from the system
    # prompt of the settings, as input_budget does.
    budget = max(context - (max(2048, context // 2) + tokens(CONTRACT["system_prompt"]) + 256), 0) * 3
    cap = min(max(budget // 3, 1500), 6000)
    rounds, read, retries, calls_made, failed = [], set(), 0, 0, 0
    names = {t["function"]["name"] for t in tools}
    for number in range(most + 1):
        if deadline and datetime.datetime.now().timestamp() > deadline:
            return {"answer": "", "rounds": rounds, "stopped": "time", "calls": calls_made, "errors": failed}
        last = number == most
        request = {"messages": [dict(m) for m in messages], "options": {"num_ctx": context, "temperature": min(temperature, 0.3) if seed is None else temperature}}
        if seed is not None:
            request["options"]["seed"] = seed + number
        if not last:
            request["tools"] = tools
        used = sum(tokens(m.get("content") or "") + (tokens(json.dumps(m["tool_calls"], ensure_ascii=False)) if m.get("tool_calls") else 0) for m in messages)
        request["options"]["num_predict"] = max(context - used - (0 if last else tokens(json.dumps(tools, ensure_ascii=False))) - 256, 512)
        reply = model(request)
        calls = [] if last else calls_of(reply)
        done = reply["done_reason"] != "length"
        rounds.append({"messages": request["messages"], "tools": not last, "reply": {**reply, "tool_calls": calls}})
        if not calls and not last and retries < 2 and (not done or longest_block(reply["content"]) >= 20):
            retries += 1
            rounds[-1]["dropped"] = True
            messages.append({"role": "user", "content": CONTRACT["files_reminder"]})
            continue
        if not calls or not done:
            return {"answer": reply["content"].strip(), "rounds": rounds, "stopped": "" if done else "length", "calls": calls_made, "errors": failed}
        messages.append({"role": "assistant", "content": reply["content"], "tool_calls": calls})
        for call in calls:
            name, args = call["function"]["name"], lenient(call["function"]["arguments"])
            calls_made += 1
            if name not in names:
                result = "Công cụ này không khả dụng cho lượt hiện tại."
            else:
                target = None
                if name in ("edit", "write_file", "read_file"):
                    try:
                        target = resolve(root, "read_file", str(args.get("path") or ""))
                    except ToolError:
                        pass
                if name in ("edit", "write_file") and target and target not in read:
                    result = f"Lỗi: Đọc tệp {str(args['path']).strip()} bằng read_file trước khi sửa, rồi chép nguyên văn đoạn cần thay vào old_string."
                else:
                    result = run_tool(root, name, args, cap, shown_root)
                    if name == "read_file" and target and not result.startswith("Lỗi: "):
                        read.add(target)
            failed += result.startswith("Lỗi: ")
            rounds[-1]["errors"] = rounds[-1].get("errors", 0) + result.startswith(("Lỗi: ", "Công cụ này không"))
            messages.append({"role": "tool", "tool_name": name, "content": result})
        total = sum(size(m["content"]) for m in messages if m["role"] == "tool")
        for message in messages:
            if message["role"] == "tool":
                if total * 10 <= budget * 6:
                    break
                total -= size(message["content"])
                message["content"] = "[Kết quả cũ đã được rút gọn để tiết kiệm context]"
    raise AssertionError("the last round always returns")


def chat_turn(model, question, persona="", context=8192, seed=None, temperature=0.7, history=()):
    messages = [{"role": "system", "content": chat_system(persona)}, *history, {"role": "user", "content": question}]
    request = {"messages": messages, "tools": CONTRACT["chat_tools"],
               "options": {"num_ctx": context, "temperature": temperature, "top_p": 0.9, "top_k": 40, "repeat_penalty": 1.1, "num_predict": 2048}}
    if seed is not None:
        request["options"]["seed"] = seed
    reply = model(request)
    return {"answer": reply["content"].strip(), "rounds": [{"messages": messages, "tools": "chat", "reply": {**reply, "tool_calls": calls_of(reply)}}]}
