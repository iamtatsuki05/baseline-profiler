"""Run the same periodic test with CPU pressure inside a private allocation."""

import argparse
import multiprocessing
import os
import subprocess
from pathlib import Path


def pressure(cpu, ready, stop):
    os.sched_setaffinity(0, {cpu})
    ready.set()
    while not stop.is_set():
        sum(range(8192))


def run(executable, directory):
    cpus = sorted(os.sched_getaffinity(0))
    if len(cpus) != 4:
        raise ValueError("use a four-logical-CPU allocation")
    directory.mkdir(mode=0o700, parents=True, exist_ok=False)
    for i in range(3):
        stop = multiprocessing.Event()
        workers = []
        try:
            for cpu in cpus[:-1]:
                ready = multiprocessing.Event()
                p = multiprocessing.Process(target=pressure, args=(cpu, ready, stop))
                p.start()
                workers.append(p)
                if not ready.wait(10):
                    raise RuntimeError(f"pressure worker failed for CPU {cpu}")
            with (directory / f"load-{i + 1}.csv").open("x") as out:
                subprocess.run(
                    [executable, "periodic"], stdout=out, check=True, timeout=180
                )
            if not all(p.is_alive() for p in workers):
                raise RuntimeError("worker exited early")
        finally:
            stop.set()
            for p in workers:
                p.join(5)
                if p.is_alive():
                    p.terminate()
                    p.join()
        if any(p.exitcode != 0 for p in workers):
            raise RuntimeError("pressure worker failed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    run(args.executable.resolve(), args.directory)
