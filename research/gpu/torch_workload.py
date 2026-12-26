"""Reference GPT-2 forward pass on the exact batch used by the Rust benchmark."""

import argparse
import json
import os
from pathlib import Path

os.environ["HF_HUB_OFFLINE"] = "1"
os.environ["TOKENIZERS_PARALLELISM"] = "false"

import torch
import transformers
from transformers import AutoTokenizer, GPT2LMHeadModel


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--model", required=True, type=Path)
    parser.add_argument("--text", required=True, type=Path)
    parser.add_argument("--ids", type=Path, required=True)
    args = parser.parse_args()
    if not torch.cuda.is_available() or torch.cuda.device_count() != 1:
        raise RuntimeError("one allocated CUDA GPU is required")
    torch.set_num_threads(4)
    torch.use_deterministic_algorithms(True)
    torch.backends.cuda.matmul.allow_tf32 = False
    tokenizer = AutoTokenizer.from_pretrained(args.model, local_files_only=True)
    tokens = tokenizer.encode(
        args.text.read_text(encoding="utf-8"),
        add_special_tokens=False,
        truncation=True,
        max_length=512,
    )
    if len(tokens) != 512:
        raise ValueError("need at least 512 GPT-2 tokens")
    args.ids.write_text(json.dumps(tokens))
    model = (
        GPT2LMHeadModel.from_pretrained(
            args.model,
            local_files_only=True,
            dtype=torch.float32,
            attn_implementation="eager",
        )
        .eval()
        .cuda()
    )
    ids = torch.tensor(tokens, dtype=torch.long, device="cuda").view(4, 128)
    with torch.inference_mode():
        output = model(input_ids=ids, labels=ids, use_cache=False)
        print(
            json.dumps(
                {
                    "gpu": torch.cuda.get_device_name(),
                    "torch": torch.__version__,
                    "cuda": torch.version.cuda,
                    "transformers": transformers.__version__,
                    "parameters": model.num_parameters(),
                    "loss": output.loss.item(),
                    "tokens": output.logits[:, -1, :].argmax(dim=-1).tolist(),
                    "reference_logits": output.logits[0, -1, :16].tolist(),
                },
                allow_nan=False,
            )
        )


if __name__ == "__main__":
    main()
