"""Check a fixed pretrained model, gradients and NCCL collectives in two ranks."""

import json
import os
import socket
import sys
import time
from datetime import timedelta
from pathlib import Path

import torch
from torch import distributed as dist
from torch.nn.parallel import DistributedDataParallel as DDP
from transformers import GPT2LMHeadModel

out = Path(sys.argv[1])
kind = sys.argv[2]
nsteps = int(sys.argv[3])
rank, local = int(os.environ["RANK"]), int(os.environ["LOCAL_RANK"])
assert int(os.environ["WORLD_SIZE"]) == 2
assert kind in ("cpu", "cuda")
gpu = kind == "cuda"
device = torch.device(f"cuda:{local}" if gpu else "cpu")
if gpu:
    assert torch.cuda.is_available() and torch.cuda.device_count() == int(
        os.environ["LOCAL_WORLD_SIZE"]
    )
    torch.cuda.set_device(device)
    torch.backends.cuda.matmul.allow_tf32 = False
torch.set_num_threads(2)
torch.set_num_interop_threads(1)
torch.manual_seed(19)
torch.use_deterministic_algorithms(True)
dist.init_process_group("nccl" if gpu else "gloo", timeout=timedelta(minutes=4))
host = socket.gethostname()
evidence = dict(
    pid=os.getpid(),
    ppid=os.getppid(),
    host=host,
    rank=rank,
    local_rank=local,
    backend=dist.get_backend(),
    torch=torch.__version__,
    cuda=torch.version.cuda,
    device=torch.cuda.get_device_name(device) if gpu else "cpu",
)
assert dist.get_rank() == rank
if gpu:
    props = torch.cuda.get_device_properties(device)
    evidence["uuid"] = str(props.uuid)
    assert props.total_memory > 8 * 1024**3
witness = torch.tensor([rank + 1], device=device)
dist.all_reduce(witness)
assert witness.item() == 3
full = GPT2LMHeadModel.from_pretrained(
    os.environ["MODEL"], local_files_only=True, dtype=torch.float32, attn_implementation="eager"
).eval()
assert full.num_parameters() == 124439808
full.to(device)
model = DDP(
    full, device_ids=[local] if gpu else None, broadcast_buffers=False, gradient_as_bucket_view=True
)
ids = torch.tensor(json.loads(Path("ids.json").read_text()), dtype=torch.long, device=device).view(
    4, 128
)
batch = ids.chunk(2)[rank]
reference = json.loads(Path("reference.json").read_text())
opt = torch.optim.SGD(model.parameters(), lr=0.00001, foreach=False)
weight = full.transformer.h[0].mlp.c_fc.weight
before = weight.detach().clone()


def inference_step():
    with torch.inference_mode():
        return model(input_ids=batch, labels=batch, use_cache=False)


def train_step():
    opt.zero_grad(set_to_none=True)
    pred = model(input_ids=batch, labels=batch, use_cache=False)
    pred.loss.backward()
    opt.step()
    return pred.loss.detach()


def measure(training):
    dist.barrier()
    if gpu:
        torch.cuda.synchronize(device)
    start = time.perf_counter_ns()
    values = []
    for _ in range(nsteps):
        loss = train_step() if training else inference_step().loss
        values.append(loss)
    if gpu:
        torch.cuda.synchronize(device)
    wall = time.perf_counter_ns() - start
    vals = torch.stack(values).detach()
    assert torch.isfinite(vals).all().item()
    return dict(ns=wall, losses=vals.tolist())


try:
    result = inference_step()
    tokens = result.logits[:, -1, :].argmax(-1).tolist()
    assert tokens == reference["tokens"][rank * 2 : rank * 2 + 2], tokens
    evidence["tokens"] = tokens
    initial = result.loss.detach().clone()
    dist.all_reduce(initial)
    initial = initial.item() / 2
    assert abs(initial - reference["loss"]) < 0.001, initial
    evidence["loss"] = initial
    # The prediction check was the first of five warm-up passes.
    for _ in range(4):
        inference_step()
    evidence["inference"] = measure(False)
    checkpoint = {k: v.detach().clone() for k, v in full.state_dict().items()}
    for _ in range(5):
        train_step()
    # Plain SGD has no momentum buffers to restore after warm-up.
    full.load_state_dict(checkpoint)
    del checkpoint
    evidence["training"] = measure(True)
    delta = float((weight.detach() - before).abs().max().item())
    assert 0 < delta < 1
    evidence["delta"] = delta
    diff = weight.detach().clone()
    dist.broadcast(diff, src=0)
    assert torch.equal(diff, weight.detach()), "weights diverged"
    if gpu:
        evidence["peak_bytes"] = torch.cuda.max_memory_allocated(device)
    dest = out / f"rank-{rank}.json"
    with dest.open("x") as f:
        json.dump(evidence, f, allow_nan=False)
    dist.barrier()
    print(f"rank={rank} {kind} steps={nsteps} loss={initial} delta={delta}", flush=True)
finally:
    dist.destroy_process_group()
