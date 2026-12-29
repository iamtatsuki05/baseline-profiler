"""Short deterministic JAX workload. Use one fresh process per measurement."""

import hashlib
import json
import sys
import time

import jax
import jax.numpy as jnp
import numpy as np

if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in ("small", "large", "sustained"):
        raise SystemExit("usage: python tpu.py {small|large|sustained}")
    case = sys.argv[1]
    devices = jax.local_devices(backend="tpu")
    assert len(devices) == 1 and devices[0].platform == "tpu"

    def predict(weights, x):
        w1, w2 = weights
        return jax.nn.relu(x @ w1) @ w2

    def loss_fn(weights, x, y):
        return jnp.mean((predict(weights, x) - y) ** 2)

    @jax.jit
    def update(weights, x, y):
        loss, grads = jax.value_and_grad(loss_fn)(weights, x, y)
        return tuple(w - 0.02 * g for w, g in zip(weights, grads)), loss

    compiled_predict = jax.jit(predict)

    def infer_one(weights, x):
        logits = compiled_predict(weights, x)
        return logits.block_until_ready()

    def train_one(weights, x, y):
        next_weights, loss = update(weights, x, y)
        return jax.block_until_ready((next_weights, loss))

    def digest(x):
        arr = np.asarray(x)
        assert np.isfinite(arr).all()
        return hashlib.sha256(arr.tobytes()).hexdigest()

    rng = np.random.default_rng(431)

    def tensor(m, n, scale):
        arr = rng.standard_normal((m, n), dtype=np.float32) * np.float32(scale)
        return jax.device_put(arr, devices[0])

    if case == "small":
        weights = (tensor(512, 1024, 0.045), tensor(1024, 128, 0.03))
        x = tensor(1024, 512, 1.0)
        y = tensor(1024, 128, 1.0)
    else:
        weights = (tensor(2048, 4096, 0.0225), tensor(4096, 512, 0.015))
        x = tensor(4096, 2048, 1.0)
        y = tensor(4096, 512, 1.0)
    warm = 5
    steps = 8192 if case == "sustained" else 256
    for _ in range(warm):
        infer_one(weights, x)
        _, original = train_one(weights, x, y)

    start = time.perf_counter_ns()
    for _ in range(steps):
        out = infer_one(weights, x)
    infer_ns = time.perf_counter_ns() - start
    after = weights
    start = time.perf_counter_ns()
    for _ in range(steps):
        after, last = train_one(after, x, y)
    train_ns = time.perf_counter_ns() - start

    assert all(v.devices() == {devices[0]} for v in (x, y, out, original, last, *after))
    assert 0 <= float(last) < float(original)
    assert digest(after[0]) != digest(weights[0])
    from libtpu.sdk import tpumonitoring

    print(
        json.dumps(
            dict(
                warm=warm,
                steps=steps,
                kind=devices[0].device_kind,
                platform=devices[0].platform,
                first=float(original),
                last=float(last),
                prediction=digest(out),
                w1=digest(after[0]),
                w2=digest(after[1]),
                infer_ns=infer_ns,
                train_ns=train_ns,
                tensorcore_points=len(tpumonitoring.get_metric("tensorcore_util").data()),
            )
        )
    )
