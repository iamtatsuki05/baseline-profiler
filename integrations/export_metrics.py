#!/usr/bin/env python3
"""Run the packaged metrics exporter from a source checkout."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "python"))

from baseline_profiler.export import main

if __name__ == "__main__":
    main()
