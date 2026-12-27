"""Private torchrun adapter embedded by the Rust CLI."""

import os
import sys
from pathlib import Path

from torch.distributed.run import parse_args, run


def main():
    separator = sys.argv.index("--")
    worker = sys.argv[1:separator]
    args = parse_args(sys.argv[separator + 1 :])
    if args.module or args.no_python or args.run_path:
        raise ValueError(
            "prof torchrun supports Python script paths only; "
            "-m, --no-python and --run-path are unsupported"
        )
    if not Path(args.training_script).is_file():
        raise ValueError("prof torchrun requires an existing Python script")
    script = args.training_script
    script_args = args.training_script_args
    interpreter = os.environ.get("PYTHON_EXEC", sys.executable)
    args.no_python = True
    args.training_script = worker[0]
    args.training_script_args = worker[1:] + ["--python", interpreter, "--", script] + script_args
    run(args)


if __name__ == "__main__":
    main()
