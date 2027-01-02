"""The stages of the Kaggle notebook (built by build_notebook.py).

try      about half an hour: every part once on a few tasks, so a fault shows before the long runs
collect  the teacher does tasks
train    rows, LoRA, then the GGUF once training is finished
test     the original and the trained model on held-out tasks
Everything a later session needs is in /kaggle/working/oh; attach the earlier session's output as input.
"""
import glob, os, shutil, subprocess, sys, time, urllib.request

HERE, KEEP, TMP = os.path.dirname(os.path.abspath(__file__)), "/kaggle/working/oh", "/kaggle/tmp"
TEACHER, STUDENT, TUNED = "qwen3.6:35b", "qwen3.5:9b", "open-harness:9b"
GGUF = f"{KEEP}/open-harness-9b-Q4_K_M.gguf"
ENV = {**os.environ, "HF_HOME": f"{TMP}/hf", "OLLAMA_MODELS": f"{TMP}/ollama", "OLLAMA_NUM_PARALLEL": "2", "OLLAMA_KEEP_ALIVE": "-1", "OLLAMA_FLASH_ATTENTION": "1", "PYTHONUTF8": "1", "HF_HUB_DISABLE_TELEMETRY": "1"}
POWERSHELL = "https://github.com/PowerShell/PowerShell/releases/download/v7.4.6/powershell-7.4.6-linux-x64.tar.gz"


def sh(command, check=True):
    print("$", command, flush=True)
    code = subprocess.run(command, shell=True, env=ENV, cwd=HERE, executable="/bin/bash").returncode
    if check and code:
        raise SystemExit(f"This step failed ({code}): {command}")
    return code == 0


def python(line, check=True):
    return sh(f"{sys.executable} -u {line}", check)


def restore():
    """What earlier sessions left, from the attached outputs; files of this session win."""
    os.makedirs(KEEP, exist_ok=True)
    for found in sorted(glob.glob("/kaggle/input/**/oh", recursive=True), key=os.path.getmtime, reverse=True):
        print("from an earlier session:", found)
        for folder, _, files in os.walk(found):
            for name in files:
                source = os.path.join(folder, name)
                target = os.path.join(KEEP, os.path.relpath(source, found))
                if not os.path.exists(target):
                    os.makedirs(os.path.dirname(target), exist_ok=True)
                    shutil.copyfile(source, target)


def ollama(*models):
    if not shutil.which("ollama"):
        sh("(command -v zstd >/dev/null || (apt-get update -qq && apt-get install -y -qq zstd)) && curl -fsSL https://ollama.com/install.sh | sh")
    if not shutil.which("pwsh"):  # the app's run_command is PowerShell
        if sh(f"mkdir -p /opt/pwsh && curl -fsSL {POWERSHELL} | tar xz -C /opt/pwsh && chmod +x /opt/pwsh/pwsh && ln -sf /opt/pwsh/pwsh /usr/local/bin/pwsh && DOTNET_SYSTEM_GLOBALIZATION_INVARIANT=1 pwsh -NoProfile -Command 'Write-Output ready'", check=False) is False:
            raise SystemExit("PowerShell did not install; without it the commands in the data would not be the app's.")
    server = subprocess.Popen(["ollama", "serve"], env=ENV, stdout=open(f"{TMP}/ollama.log", "a"), stderr=subprocess.STDOUT)
    for _ in range(60):
        try:
            urllib.request.urlopen("http://127.0.0.1:11434/api/version", timeout=2)
            break
        except OSError:
            time.sleep(1)
    for model in models:
        sh(f"ollama pull {model} 2>&1 | tail -n 2")
    return server


def stop(server):
    """Frees both cards for the next part."""
    server.terminate()
    server.wait(60)
    time.sleep(5)


def unsloth():
    if subprocess.run([sys.executable, "-c", "import unsloth"], capture_output=True).returncode:
        sh(f"{sys.executable} -m pip install -q --upgrade --no-cache-dir unsloth unsloth_zoo")


def trial():
    server = ollama(TEACHER)
    python(f"collect.py --model {TEACHER} --out {TMP}/try.jsonl --hours 0.4 --count 8 --chat-passes 1")
    sh(f"ollama ps; ollama rm {TEACHER}")  # 23 GB the rest of this trial needs
    stop(server)
    unsloth()
    python(f"rows.py --runs {TMP}/try.jsonl --tokenizer unsloth/Qwen3.5-9B --out {TMP}/try-rows.jsonl")
    python(f"train.py --rows {TMP}/try-rows.jsonl --out {TMP}/try-lora --only-try")
    lora = glob.glob(f"{TMP}/try-lora/try-*/lora")[-1]
    python(f"export.py gguf --lora {lora} --out {TMP}/gguf --file {TMP}/try.gguf")
    server = ollama(STUDENT)
    python(f"export.py ollama --gguf {TMP}/try.gguf --like {STUDENT} --name {TUNED}")
    python(f"collect.py --model {TUNED} --out {TMP}/try-test.jsonl --held --count 3 --hours 0.1")
    stop(server)
    shutil.copyfile(f"{TMP}/try-lora/way.json", f"{KEEP}/try-way.json")
    sh("df -h / /kaggle/working; nvidia-smi; free -g")
    print(open(f"{TMP}/try-test.jsonl", encoding="utf-8").read()[:1500])
    print("\nEVERY PART WORKS. Next stage: collect")


def collect(hours):
    server = ollama(TEACHER)
    python(f"collect.py --model {TEACHER} --out {KEEP}/runs.jsonl --hours {hours}")
    sh("ollama ps")
    stop(server)
    print("\nDONE. Run collect again for more data, or go on to train.")


def train(hours):
    unsloth()
    # The rows stay the same once training has begun, or a checkpoint would go on with other data.
    if not os.path.exists(f"{KEEP}/rows.jsonl"):
        python(f"rows.py --runs {KEEP}/runs.jsonl --tokenizer unsloth/Qwen3.5-9B --out {KEEP}/rows.jsonl")
    python(f"train.py --rows {KEEP}/rows.jsonl --out {KEEP}/lora --hours {hours}")
    import json
    if not json.load(open(f"{KEEP}/lora/run/result.json"))["finished"]:
        print("\nNOT FINISHED. Run train again with this session's output attached.")
        return
    python(f"export.py gguf --lora {KEEP}/lora/run/lora --out {TMP}/gguf --file {GGUF}")
    shutil.rmtree(f"{KEEP}/lora/try-" + json.load(open(f"{KEEP}/lora/way.json"))["way"], ignore_errors=True)
    print("\nDONE. Next stage: test")


def test(hours):
    if not os.path.exists(GGUF):
        raise SystemExit("No trained model here: attach the output of the train session.")
    server = ollama(STUDENT)
    python(f"export.py ollama --gguf {GGUF} --like {STUDENT} --name {TUNED}")
    for model, name in ((STUDENT, "base"), (TUNED, "tuned")):
        python(f"collect.py --model {model} --out {KEEP}/{name}.jsonl --held --count 80 --hours {hours / 2}")
    stop(server)
    python(f"compare.py {KEEP}/base.jsonl {KEEP}/tuned.jsonl | tee {KEEP}/result.txt")


if __name__ == "__main__":
    stage, hours = sys.argv[1], float(sys.argv[2])
    stages = {"try": lambda: trial(), "collect": lambda: collect(hours), "train": lambda: train(hours), "test": lambda: test(hours)}
    if stage not in stages:
        raise SystemExit(f"STAGE must be one of {', '.join(stages)}")
    os.makedirs(TMP, exist_ok=True)
    cards = subprocess.run("nvidia-smi -L", shell=True, capture_output=True, text=True).stdout
    print(cards)
    if cards.count("GPU ") < 2:
        raise SystemExit("Two cards are needed: Settings → Accelerator → GPU T4 x2.")
    restore()
    stages[stage]()
