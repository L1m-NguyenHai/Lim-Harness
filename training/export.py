"""Merges the LoRA into the model as a 4-bit GGUF, and makes an Ollama model of it that keeps the
format, settings and image reading of the original.

python export.py gguf --lora out/run/lora --out /tmp/gguf
python export.py ollama --gguf /tmp/gguf/model.gguf --like qwen3.5:9b --name open-harness:9b
"""
import argparse, glob, os, re, shutil, subprocess


def gguf(args):
    import unsloth
    from unsloth import FastLanguageModel
    model, tokenizer = FastLanguageModel.from_pretrained(model_name=args.lora, max_seq_length=4096, load_in_4bit=False, load_in_16bit=True, device_map="balanced")
    model.save_pretrained_gguf(args.out, tokenizer, quantization_method="q4_k_m")
    # Unsloth has written next to the folder as well as in it.
    found = [f for f in glob.glob(args.out.rstrip("/") + "*/**/*.gguf", recursive=True) if "mmproj" not in f.lower() and "q4_k_m" in f.lower()]
    if len(found) != 1:
        raise SystemExit(f"Expected one Q4_K_M file, found {found}")
    shutil.move(found[0], args.file)
    for folder in glob.glob(args.out.rstrip("/") + "*/"):  # the merged 16-bit copies
        shutil.rmtree(folder, ignore_errors=True)
    print(f"{args.file}: {os.path.getsize(args.file) / 2**30:.1f} GB")


def modelfile(original, gguf_path):
    """The original's Modelfile with its language model replaced. The first FROM is the language
    model; a second one is the part that reads images, which training did not touch."""
    lines = [line for line in original.splitlines() if not line.startswith("#")]
    first = next(i for i, line in enumerate(lines) if line.upper().startswith("FROM "))
    lines[first] = f"FROM {gguf_path}"
    return "\n".join(lines).strip() + "\n"


def ollama(args):
    original = subprocess.run(["ollama", "show", "--modelfile", args.like], capture_output=True, text=True, encoding="utf-8", check=True).stdout
    path = os.path.join(os.path.dirname(os.path.abspath(args.gguf)), "Modelfile")
    with open(path, "w", encoding="utf-8") as file:
        file.write(modelfile(original, os.path.abspath(args.gguf)))
    subprocess.run(["ollama", "create", args.name, "-f", path], check=True)
    print(subprocess.run(["ollama", "show", args.name], capture_output=True, text=True, encoding="utf-8").stdout)


if __name__ == "__main__":
    args = argparse.ArgumentParser()
    args.add_argument("what", choices=["gguf", "ollama"])
    args.add_argument("--lora")
    args.add_argument("--out", default="/tmp/gguf")
    args.add_argument("--file", default="/kaggle/working/open-harness-9b-Q4_K_M.gguf")
    args.add_argument("--gguf")
    args.add_argument("--like", default="qwen3.5:9b")
    args.add_argument("--name", default="open-harness:9b")
    args = args.parse_args()
    (gguf if args.what == "gguf" else ollama)(args)
