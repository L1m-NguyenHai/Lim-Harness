"""Writes open-harness-9b.ipynb: the files of this folder and one cell that runs a stage.

python -X utf8 training/build_notebook.py
"""
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
FILES = ["contract.json", "harness.py", "bank.py", "feelings.py", "feelings_held.json", "tasks.py", "collect.py", "rows.py", "train.py", "export.py", "compare.py", "kaggle_run.py"]
INTRO = """# Open Harness 9B
Train Qwen 3.5 9B dùng công cụ của Open Harness, trên 2 card T4 miễn phí của Kaggle.

**Cài đặt một lần** (cột bên phải): Accelerator **GPU T4 x2**, Internet **On**.

**Mỗi chặng**: sửa `STAGE` ở ô dưới, rồi bấm **Save Version → Save & Run All (Commit)**. Tắt trình duyệt được, Kaggle vẫn chạy.

| STAGE | Việc | HOURS |
| --- | --- | --- |
| `try` | Chạy thử mọi khâu với vài bài | không dùng |
| `collect` | Model thầy giải bài, giữ bài đúng | 10 |
| `train` | Train rồi xuất GGUF | 9 |
| `test` | So model gốc với model đã train trên bài chưa từng thấy | 6 |

Từ chặng `train` trở đi (hoặc khi chạy tiếp chặng dang dở): **Add Input → Your Work**, chọn kết quả của phiên trước."""


def cell(kind, text):
    return {"cell_type": kind, "metadata": {}, "source": text.splitlines(keepends=True), **({"outputs": [], "execution_count": None} if kind == "code" else {})}


def build():
    files = {name: (HERE / name).read_text(encoding="utf-8") for name in FILES}
    write = "# Các tệp của bộ train, không cần sửa.\nimport json, os\nos.makedirs('/kaggle/tmp/training', exist_ok=True)\nFILES = json.loads(" + repr(json.dumps(files, ensure_ascii=False)) + ")\nfor name, text in FILES.items():\n    open('/kaggle/tmp/training/' + name, 'w', encoding='utf-8').write(text)\nprint(len(FILES), 'files')"
    return {"cells": [cell("markdown", INTRO), cell("code", 'STAGE = "try"\nHOURS = 9'), cell("code", write),
                      cell("code", "import subprocess, sys\ncode = subprocess.run([sys.executable, '-u', '/kaggle/tmp/training/kaggle_run.py', STAGE, str(HOURS)]).returncode\nprint('OK' if code == 0 else f'STOPPED ({code}): see the last lines above')")],
            "metadata": {"kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"}, "language_info": {"name": "python"},
                         "kaggle": {"accelerator": "nvidiaTeslaT4", "isGpuEnabled": True, "isInternetEnabled": True, "language": "python", "sourceType": "notebook"}},
            "nbformat": 4, "nbformat_minor": 4}


if __name__ == "__main__":
    out = HERE / "open-harness-9b.ipynb"
    out.write_text(json.dumps(build(), ensure_ascii=False, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(out, out.stat().st_size, "bytes")
