"""LoRA on Qwen 3.5 9B over Kaggle's two T4 cards, 16-bit, one row at a time.

python train.py --rows rows.jsonl --out lora --hours 9        picks the way of splitting the model that
works on this machine (a few steps each), then trains; run again to go on from the last checkpoint.
"""
import argparse, glob, json, os, subprocess, sys, time

# Unsloth's ways to split one model over two cards, the one measured on two T4s first. Four-bit
# comes last: Unsloth advises against it for Qwen 3.5.
WAYS = [
    ("tp", {"UNSLOTH_PARALLEL": "tp=2"}, 2, False),
    ("fsdp", {"UNSLOTH_PARALLEL": "dp=2,fsdp=1", "UNSLOTH_FSDP2_SHARDED_LOAD": "1"}, 2, False),
    ("balanced", {}, 1, False),
    ("pp-4bit", {"UNSLOTH_PARALLEL": "pp=2"}, 2, True),
]


def worker(args):
    import unsloth  # before transformers and trl
    from unsloth import FastLanguageModel
    import torch
    from datasets import Dataset
    from transformers import TrainerCallback
    from trl import SFTConfig, SFTTrainer
    with open(args.rows, encoding="utf-8") as file:
        rows = [json.loads(line) for line in file]
    probe = args.steps > 0
    if probe:  # the longest rows: what fits them fits everything
        rows = sorted(rows, key=lambda r: -len(r["input_ids"]))[:max(args.steps * 4, 8)]
    longest = max(len(r["input_ids"]) for r in rows)
    extra = {"device_map": "balanced"} if args.way == "balanced" else {}
    model, tokenizer = FastLanguageModel.from_pretrained(model_name=args.base, max_seq_length=longest, load_in_4bit=args.four_bit, load_in_16bit=not args.four_bit, **extra)
    model = FastLanguageModel.get_peft_model(
        model, r=args.rank, lora_alpha=args.rank, lora_dropout=0, bias="none", use_gradient_checkpointing="unsloth", random_state=3407, max_seq_length=longest,
        # Most layers of Qwen 3.5 are linear attention, with the last three names.
        target_modules=["q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj", "in_proj_qkv", "in_proj_z", "out_proj"])

    def collate(batch):
        size = max(len(r["input_ids"]) for r in batch)
        pad = getattr(tokenizer, "tokenizer", tokenizer).pad_token_id or 0
        fill = lambda key, value: torch.tensor([list(r[key]) + [value] * (size - len(r[key])) for r in batch])
        return {"input_ids": fill("input_ids", pad), "labels": fill("labels", -100), "attention_mask": torch.tensor([[1] * len(r["input_ids"]) + [0] * (size - len(r["input_ids"])) for r in batch])}

    class Clock(TrainerCallback):
        """Ends a session in time to save; the next one goes on from the checkpoint."""
        def on_step_end(self, _, state, control, **__):
            if args.deadline and time.time() > args.deadline:
                control.should_save = control.should_training_stop = True
            return control

    bf16 = torch.cuda.is_bf16_supported(including_emulation=False)
    trainer = SFTTrainer(
        model=model, processing_class=tokenizer, train_dataset=Dataset.from_list(rows), data_collator=collate, callbacks=[Clock()],
        args=SFTConfig(
            output_dir=args.out, max_length=longest, dataset_kwargs={"skip_prepare_dataset": True}, remove_unused_columns=False,
            per_device_train_batch_size=1, gradient_accumulation_steps=1 if probe else 8, num_train_epochs=args.epochs, max_steps=args.steps if probe else -1,
            learning_rate=args.rate, warmup_steps=0 if probe else 10, lr_scheduler_type="cosine", max_grad_norm=1.0, optim="adamw_8bit", bf16=bf16, fp16=not bf16,
            logging_steps=1 if probe else 5, save_strategy="no" if probe else "steps", save_steps=25, save_total_limit=2, report_to="none", seed=3407))
    resume = bool(glob.glob(os.path.join(args.out, "checkpoint-*")))
    result = trainer.train(resume_from_checkpoint=resume or None)
    losses = [h["loss"] for h in trainer.state.log_history if "loss" in h]
    if not losses or not all(0 < loss < 50 for loss in losses):
        raise SystemExit(f"The loss is not usable: {losses[-5:]}")
    trainer.save_model(os.path.join(args.out, "lora"))
    if int(os.environ.get("RANK", 0)) == 0:
        finished = probe or trainer.state.global_step >= trainer.state.max_steps
        with open(os.path.join(args.out, "result.json"), "w") as file:
            json.dump({"way": args.way, "steps": trainer.state.global_step, "of": trainer.state.max_steps, "finished": finished, "loss": losses, "seconds": result.metrics["train_runtime"],
                       "memory_gb": [round(torch.cuda.max_memory_allocated(i) / 2**30, 1) for i in range(torch.cuda.device_count())]}, file)


def launch(args, way, env, count, four_bit, out, steps, deadline):
    command = (["torchrun", "--standalone", f"--nproc-per-node={count}"] if count > 1 else [sys.executable]) + [
        os.path.abspath(__file__), "--worker", "--way", way, "--rows", args.rows, "--out", out, "--base", args.base, "--steps", str(steps), "--epochs", str(args.epochs),
        "--rank", str(args.rank), "--rate", str(args.rate), "--deadline", str(deadline)] + (["--four-bit"] if four_bit else [])
    log = os.path.join(out, "log.txt")
    os.makedirs(out, exist_ok=True)
    limit = time.time() + 2400 if steps else None
    with open(log, "a", encoding="utf-8") as file:
        child = subprocess.Popen(command, env={**os.environ, **env}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
        for line in child.stdout:
            file.write(line)
            if "loss" in line or "Error" in line:
                print("  " + line.strip()[:200], flush=True)
            if limit and time.time() > limit:
                child.kill()
        return child.wait() == 0 and os.path.exists(os.path.join(out, "result.json"))


def choose(args):
    """The first way that trains a few steps on the longest rows; remembered for the next session."""
    saved = os.path.join(args.out, "way.json")
    if os.path.exists(saved):
        name = json.load(open(saved))["way"]
        return next(w for w in WAYS if w[0] == name)
    for way, env, count, four_bit in WAYS:
        out = os.path.join(args.out, "try-" + way)
        print(f"trying {way} …", flush=True)
        if launch(args, way, env, count, four_bit, out, 3, 0):
            result = json.load(open(os.path.join(out, "result.json")))
            print(f"{way} works: {result['seconds'] / 3:.0f} s a step, {result['memory_gb']} GB", flush=True)
            json.dump({"way": way, **result}, open(saved, "w"))
            return way, env, count, four_bit
        print(f"{way} does not work here; its log: {out}/log.txt", flush=True)
        os.system(f"tail -n 15 {out}/log.txt")
    raise SystemExit("No way of splitting the model works on this machine; the logs say why.")


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--rows", required=True)
    args.add_argument("--out", required=True)
    args.add_argument("--base", default="unsloth/Qwen3.5-9B")
    args.add_argument("--hours", type=float, default=9)
    args.add_argument("--epochs", type=float, default=2)
    args.add_argument("--rank", type=int, default=32)
    args.add_argument("--rate", type=float, default=5e-5)
    args.add_argument("--only-try", action="store_true")
    for hidden in ("--worker", "--four-bit"):
        args.add_argument(hidden, action="store_true")
    args.add_argument("--way", default="")
    args.add_argument("--steps", type=int, default=0)
    args.add_argument("--deadline", type=float, default=0)
    args = args.parse_args()
    if args.worker:
        return worker(args)
    deadline = time.time() + args.hours * 3600
    os.makedirs(args.out, exist_ok=True)
    way = choose(args)
    if args.only_try:
        return
    out = os.path.join(args.out, "run")
    if os.path.exists(os.path.join(out, "result.json")):
        os.remove(os.path.join(out, "result.json"))
    if not launch(args, *way, out, 0, deadline):
        raise SystemExit(f"Training stopped; see {out}/log.txt")
    result = json.load(open(os.path.join(out, "result.json")))
    print(f"{result['steps']} of {result['of']} steps, loss {result['loss'][0]:.3f} → {result['loss'][-1]:.3f}" + ("" if result["finished"] else ". NOT finished: run this stage again to go on."))


if __name__ == "__main__":
    main()
