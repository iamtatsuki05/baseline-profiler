"""CPU benchmarks for Python commands and subprocesses."""

import sys


def stage(i):
    return sum((j ^ i) % 127 for j in range(6000))


def process():
    import json
    import zlib
    from collections import Counter

    source = [{"date": i % 27, "name": f"item-{i % 137}", "count": i % 36} for i in range(3000)]
    payload = json.dumps(source, sort_keys=True, separators=(",", ":")).encode()
    total = 0
    for _ in range(240):
        decoded = json.loads(zlib.decompress(zlib.compress(payload, 3)))
        result = Counter(r["name"] for r in decoded)
        total += sum(result.values())
    return total


def worker():
    return sum(stage(i) for i in range(1200))


def main(kind):
    if kind == "batch":
        return process()
    if kind == "worker":
        return worker()
    if kind == "pipeline":
        from subprocess import PIPE, Popen

        procs = [Popen([sys.executable, "-m", "workload", "worker"], stdout=PIPE) for _ in range(2)]
        vals = [p.communicate(timeout=110) for p in procs]
        assert all(p.returncode == 0 for p in procs)
        return sum(int(x[0]) for x in vals)
    raise ValueError(kind)


if __name__ == "__main__":
    print(main(sys.argv[1]))
