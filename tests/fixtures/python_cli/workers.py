import json
import multiprocessing
import os
import subprocess
import sys


def observed_work():
    value = sum(range(200))
    print(json.dumps({"pid": os.getpid(), "ppid": os.getppid(), "value": value}), flush=True)


def main():
    observed_work()
    mode = sys.argv[1]
    if mode == "nested":
        depth = int(sys.argv[2])
        if depth:
            subprocess.run(
                [sys.executable, __file__, "nested", str(depth - 1)], check=True, timeout=15
            )
    elif mode == "multiprocessing":
        for method in multiprocessing.get_all_start_methods():
            process = multiprocessing.get_context(method).Process(target=observed_work)
            process.start()
            process.join(15)
            if process.is_alive():
                process.terminate()
                process.join(5)
                raise RuntimeError(f"{method} worker timed out")
            assert process.exitcode == 0, (method, process.exitcode)
        print(json.dumps({"methods": multiprocessing.get_all_start_methods()}), flush=True)


if __name__ == "__main__":
    main()
