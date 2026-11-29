"""Private AirLLM worker. stdin carries one request; stdout carries NDJSON events."""
import contextlib
import importlib.metadata
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
import venv

PROTOCOL = sys.stdout
os.environ["HF_HUB_DISABLE_TELEMETRY"] = "1"
os.environ["HF_HUB_DISABLE_IMPLICIT_TOKEN"] = "1"
os.environ["HF_HUB_DISABLE_SYMLINKS_WARNING"] = "1"
os.environ["HF_HUB_DISABLE_PROGRESS_BARS"] = "1"
MODELS = {
    "qwen-05b": ("Qwen/Qwen2.5-0.5B-Instruct", "7ae557604adf67be50417f59c2c2f167def9a775"),
    "qwen-7b": ("Qwen/Qwen2.5-7B-Instruct", "a09a35458c702b33eeacc393d103063234e8bc28"),
}
PATTERNS = ["config.json", "generation_config.json", "tokenizer*.json", "merges.txt",
            "vocab.json", "model.safetensors", "model-*.safetensors", "model.safetensors.index.json"]
LAYER_NAMES = {"embed": "model.embed_tokens", "layer_prefix": "model.layers",
               "norm": "model.norm", "lm_head": "lm_head"}


def emit(kind, **fields):
    print(json.dumps({"type": kind, **fields}, ensure_ascii=True), file=PROTOCOL, flush=True)


def setup(root):
    if sys.version_info[:2] != (3, 11):
        raise RuntimeError("Cần Python 3.11 x64 để cài AirLLM.")
    environment = root / "venv"
    emit("progress", text="Đang tạo môi trường Python 3.11 riêng…")
    venv.EnvBuilder(with_pip=True).create(environment)
    python = environment / "Scripts/python.exe"
    pip = [str(python), "-I", "-m", "pip", "--isolated", "install", "--no-input", "--no-cache-dir"]
    emit("progress", text="Đang cài PyTorch 2.10 và CUDA 12.8…")
    subprocess.run([*pip, "--index-url", "https://download.pytorch.org/whl/cu128",
                    "torch==2.10.0+cu128"], stdin=subprocess.DEVNULL,
                   stdout=sys.stderr, check=True)
    emit("progress", text="Đang cài AirLLM 4.0.1…")
    subprocess.run([*pip, "--index-url", "https://pypi.org/simple",
                    "airllm==4.0.1", "transformers==4.57.6"], stdin=subprocess.DEVNULL,
                   stdout=sys.stderr, check=True)


def cuda():
    import torch

    if importlib.metadata.version("airllm") != "4.0.1" or torch.__version__ != "2.10.0+cu128":
        raise RuntimeError("Phiên bản AirLLM hoặc PyTorch không đúng. Hãy cài lại runtime.")
    if not torch.cuda.is_available():
        raise RuntimeError("PyTorch không nhận GPU NVIDIA qua CUDA. Kiểm tra driver và thử lại.")
    try:
        test = torch.ones((16, 16), device="cuda:0")
        if (test @ test)[0, 0].item() != 16:
            raise RuntimeError("Kết quả phép tính CUDA không đúng.")
        torch.cuda.synchronize()
    except Exception as exc:
        raise RuntimeError(f"GPU không chạy được phép tính CUDA: {exc}") from exc
    del test
    return torch


def check_runtime():
    torch = cuda()
    from airllm import AutoModel  # Check the installed runtime and its imports too.

    emit("device", gpu=torch.cuda.get_device_name(0))


def checkpoint_files(source):
    config = json.loads((source / "config.json").read_text(encoding="utf-8"))
    if config.get("model_type") != "qwen2" or config.get("auto_map"):
        raise RuntimeError("Checkpoint không phải Qwen2 chuẩn cho AirLLM.")
    index = source / "model.safetensors.index.json"
    files = set(json.loads(index.read_text(encoding="utf-8"))["weight_map"].values()) if index.is_file() else {"model.safetensors"}
    for name in files:
        if Path(name).name != name or not name.endswith(".safetensors") or not (source / name).is_file():
            raise RuntimeError("Thiếu tệp SafeTensors. Hãy chuẩn bị lại model.")
    return files


def prepare(root, model, revision, estimate):
    from huggingface_hub import snapshot_download
    from airllm.utils import find_or_create_local_splitted_path

    source = root / "weights"
    layers = root / "layers"
    cached = sum(item.stat().st_size for item in source.glob("*.safetensors"))
    if shutil.disk_usage(root).free < max(0, estimate - cached) + estimate + 2 * 1024**3:
        raise RuntimeError("Ổ đĩa thiếu chỗ cho trọng số gốc và các tệp tách lớp.")
    emit("progress", text="Đang tải SafeTensors từ Hugging Face…")
    snapshot_download(model, revision=revision, local_dir=source, allow_patterns=PATTERNS, token=False, max_workers=2)
    weights = checkpoint_files(source)
    emit("progress", text="Đang tách trọng số theo lớp…")
    layers.mkdir(exist_ok=True)
    _, split = find_or_create_local_splitted_path(str(source), str(layers),
                                                 layer_names=LAYER_NAMES, delete_original=False)
    files = sorted(Path(split).glob("*.safetensors"))
    if not files:
        raise RuntimeError("AirLLM chưa tạo được trọng số theo lớp.")
    files.extend(source / name for name in weights)
    manifest = {item.relative_to(root).as_posix(): item.stat().st_size for item in files}
    staging = root / "ready.tmp"
    staging.write_text(json.dumps(manifest), encoding="utf-8")
    staging.replace(root / "ready.json")


def generate(root, prompt, start, torch):
    from airllm import AutoModel
    from transformers import TextStreamer

    class Stream(TextStreamer):
        first = None

        def on_finalized_text(self, text, stream_end=False):
            if text:
                if self.first is None:
                    self.first = time.perf_counter() - start
                emit("delta", text=text)

    source = root / "weights"
    checkpoint_files(source)
    emit("progress", text="Đang mở các lớp model từ cache…")
    torch.cuda.reset_peak_memory_stats()
    model = AutoModel.from_pretrained(str(source), device="cuda:0", max_seq_len=512,
                                      layer_shards_saving_path=str(root / "layers"),
                                      delete_original=False, clean_memory_per_layer=False)
    inputs = model.tokenizer.apply_chat_template(
        [{"role": "user", "content": prompt}], tokenize=True, add_generation_prompt=True,
        return_dict=True, return_tensors="pt")
    if inputs.input_ids.shape[-1] > 448:
        raise RuntimeError("Prompt quá dài. Bài thử hỗ trợ tối đa 448 token đầu vào.")
    inputs = inputs.to(model.device)
    streamer = Stream(model.tokenizer, skip_prompt=True, skip_special_tokens=True)
    emit("progress", text="Đang sinh câu trả lời…")
    decoding = time.perf_counter()
    with torch.inference_mode():
        result = model.generate(**inputs, do_sample=False, max_new_tokens=64, use_cache=True,
                                streamer=streamer, pad_token_id=model.tokenizer.eos_token_id)
    torch.cuda.synchronize()
    count = result.shape[-1] - inputs.input_ids.shape[-1]
    emit("metrics", firstTextMs=None if streamer.first is None else round(streamer.first * 1000),
         tokens=count, tokensPerSecond=round(count / max(time.perf_counter() - decoding, 0.001), 2),
         peakVramBytes=torch.cuda.max_memory_reserved())


def main():
    start = time.perf_counter()
    request = json.loads(sys.stdin.buffer.readline())
    root = Path(request["root"])
    os.environ["HF_HOME"] = str(root / "hf")
    os.environ["HF_HUB_CACHE"] = str(root / "hf/hub")
    action = request["action"]
    if action == "install":
        setup(root)
    elif action == "check":
        check_runtime()
    else:
        model, revision = MODELS[request["model"]]
        directory = root / request["model"]
        directory.mkdir(parents=True, exist_ok=True)
        if action == "prepare":
            torch = cuda()
            emit("device", gpu=torch.cuda.get_device_name(0))
            prepare(directory, model, revision, request["downloadBytes"])
        elif action == "run":
            torch = cuda()
            emit("device", gpu=torch.cuda.get_device_name(0))
            generate(directory, request["prompt"], start, torch)
        else:
            raise RuntimeError("Tác vụ AirLLM không hợp lệ.")


if __name__ == "__main__":
    try:
        with contextlib.redirect_stdout(sys.stderr):
            main()
    except Exception as error:
        emit("error", text=str(error)[:1200])
        raise SystemExit(1)
