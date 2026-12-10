"""Windows Open Harness CPU NER worker. Stdout carries JSON lines only.

The model is chosen by LIM_NER_MODEL / LIM_NER_REVISION (default: NlpHUST, a placeholder).
Labels PER/LOC/ORG are read as PERSON/LOCATION/ORGANIZATION; others are ignored."""
import json
import os
from pathlib import Path
import subprocess
import sys
import venv

MODEL = os.environ.get("LIM_NER_MODEL") or "NlpHUST/ner-vietnamese-electra-base"
REVISION = os.environ.get("LIM_NER_REVISION") or "0292941f879af923edf4acf5b082b41f7492b352"
FILES = ["config.json", "model.safetensors", "special_tokens_map.json",
         "tokenizer.json", "tokenizer_config.json", "vocab.txt"]
LABELS = {"PERSON", "LOCATION", "ORGANIZATION"}
ALIASES = {"PER": "PERSON", "LOC": "LOCATION", "ORG": "ORGANIZATION"}
MAX_TEXT_BYTES = 12_000


def output(value):
    print(json.dumps(value, ensure_ascii=True), flush=True)


def setup(root):
    if sys.version_info[:2] != (3, 11):
        raise RuntimeError("Python 3.11 là bắt buộc")
    marker = root / "ready"
    marker.unlink(missing_ok=True)
    venv.EnvBuilder(with_pip=True).create(root / "venv")
    python = root / "venv" / "Scripts" / "python.exe"
    pip = [str(python), "-I", "-m", "pip", "--isolated", "install", "--no-input", "--no-cache-dir"]
    subprocess.run([*pip, "--index-url", "https://download.pytorch.org/whl/cpu", "torch==2.10.0+cpu"],
                   check=True, stdout=sys.stderr)
    subprocess.run([*pip, "--index-url", "https://pypi.org/simple", "transformers==4.57.6",
                    "huggingface_hub==0.36.2", "safetensors==0.7.0"],
                   check=True, stdout=sys.stderr)
    subprocess.run([str(python), "-I", "-c", WORKER_SOURCE,
                    "prepare", str(root)], check=True, stdout=sys.stderr)
    marker.write_text(f"{MODEL}@{REVISION}", encoding="ascii")


def load(root):
    import torch
    from transformers import AutoModelForTokenClassification, AutoTokenizer

    model_dir = root / "model"
    torch.set_num_threads(min(4, os.cpu_count() or 1))
    tokenizer = AutoTokenizer.from_pretrained(str(model_dir), use_fast=True,
                                              local_files_only=True, trust_remote_code=False)
    if not tokenizer.is_fast:
        raise RuntimeError("Token offsets unavailable")
    model = AutoModelForTokenClassification.from_pretrained(
        str(model_dir), use_safetensors=True, local_files_only=True, trust_remote_code=False)
    model.eval()
    return torch, tokenizer, model


def prepare(root):
    from huggingface_hub import snapshot_download

    snapshot_download(repo_id=MODEL, revision=REVISION, local_dir=root / "model",
                      allow_patterns=FILES, token=False, max_workers=2)
    detect(load(root), "Nguyễn Văn An làm việc tại Hà Nội.")


def detect(runtime, text):
    if not isinstance(text, str) or len(text.encode("utf-8")) > MAX_TEXT_BYTES:
        raise ValueError("Invalid text")
    torch, tokenizer, model = runtime
    enc = tokenizer(text, return_offsets_mapping=True, return_overflowing_tokens=True,
                    truncation=True, max_length=512, stride=64, padding=True, return_tensors="pt")
    offsets = enc.pop("offset_mapping").tolist()
    enc.pop("overflow_to_sample_mapping")
    with torch.inference_mode():
        probs = model(**enc).logits.softmax(dim=-1)
        best = probs.max(dim=-1)
        tags = best.indices.tolist()
        scores = best.values.tolist()

    # Prefer the window where that token has the most context on both sides.
    predictions = {}
    for window, window_tags, window_scores in zip(offsets, tags, scores):
        tokens = [(start, end, tag, score) for (start, end), tag, score in zip(window, window_tags, window_scores) if start < end]
        for index, (start, end, tag, score) in enumerate(tokens):
            near_edge = min(index, len(tokens) - index - 1)
            key = (start, end)
            if key not in predictions or near_edge > predictions[key][0]:
                predictions[key] = (near_edge, model.config.id2label[tag], score)

    spans = []
    current = None
    for (start, end), (_, tag, score) in sorted(predictions.items()):
        prefix, _, kind = tag.partition("-")
        kind = ALIASES.get(kind, kind)
        if kind not in LABELS:
            current = None
            continue
        if current and current["label"] == kind and (prefix == "I" or start == current["end"]):
            current["end"] = max(current["end"], end)
            current["score"] = min(current["score"], score)
        else:
            current = {"label": kind, "start": start, "end": end, "score": score}
            spans.append(current)
    return spans


def benchmark(runtime):
    cases = [
        ("Nguyễn Văn An làm việc tại Hà Nội.", [("PERSON", "Nguyễn Văn An"), ("LOCATION", "Hà Nội")]),
        ("Công ty FPT mở văn phòng tại Đà Nẵng.", [("ORGANIZATION", "Công ty FPT"), ("LOCATION", "Đà Nẵng")]),
        ("Tran Thi Mai song tai Hai Phong.", [("PERSON", "Tran Thi Mai"), ("LOCATION", "Hai Phong")]),
        ("📝 Trường Đại học Bách khoa Hà Nội mời Lê Minh Anh tham dự.",
         [("ORGANIZATION", "Trường Đại học Bách khoa Hà Nội"), ("PERSON", "Lê Minh Anh")]),
        ("Bản nháp sẽ được cập nhật sau cuộc họp tuần tới.", []),
        ("Gửi email tới an@example.test để nhận phản hồi.", []),
        ("Nguyễn Thị Lan và Phạm Minh Đức cùng xem báo cáo ở Huế.",
         [("PERSON", "Nguyễn Thị Lan"), ("PERSON", "Phạm Minh Đức"), ("LOCATION", "Huế")]),
    ]
    counts = {label: [0, 0, 0] for label in sorted(LABELS)}
    for text, annotations in cases:
        expected = {(label, text.index(value), text.index(value) + len(value)) for label, value in annotations}
        actual = {(item["label"], item["start"], item["end"]) for item in detect(runtime, text)}
        for label in counts:
            counts[label][0] += sum(item[0] == label for item in actual & expected)
            counts[label][1] += sum(item[0] == label for item in actual - expected)
            counts[label][2] += sum(item[0] == label for item in expected - actual)
    results = {}
    for label, (tp, fp, fn) in counts.items():
        results[label] = {"precision": tp / max(1, tp + fp), "recall": tp / max(1, tp + fn),
                          "f1": 2 * tp / max(1, 2 * tp + fp + fn), "support": tp + fn}
    return results


def main(mode, root):
    if mode == "setup":
        setup(root)
        output({"ready": True})
        return
    if mode == "prepare":
        prepare(root)
        return
    runtime = load(root)
    if mode == "benchmark":
        output(benchmark(runtime))
        return
    if mode != "serve":
        raise ValueError("Invalid worker mode")
    output({"ready": True})
    for line in sys.stdin.buffer:
        try:
            text = json.loads(line)["text"]
            output({"spans": detect(runtime, text)})
        except Exception:
            output({"error": "NER could not analyze the input."})


if __name__ == "__main__":
    try:
        # Bootstrap comes from Rust over stdin so subprocesses can be attached to a Job first.
        if sys.argv[1] == "setup":
            WORKER_SOURCE = json.loads(sys.stdin.buffer.readline())["runner"]
        main(sys.argv[1], Path(sys.argv[2]))
    except Exception:
        output({"error": "Check Python 3.11, network access, and local NER installation."})
        sys.exit(1)

