# SPDX-License-Identifier: Apache-2.0
"""Summarize projection and draw times from the instrumented PTY runs."""
import math
from pathlib import Path
import statistics
import sys


for filename in sys.argv[1:]:
    path = Path(filename)
    by_view = {}
    for line in path.read_text().splitlines():
        if not line.startswith("render,"):
            continue
        _, view, main, ns = line.split(",")
        if main == "true":
            by_view.setdefault(view, []).append(int(ns) / 1_000_000)
    for view, times in by_view.items():
        ordered = sorted(times)
        p95 = ordered[math.ceil(.95 * len(ordered)) - 1]
        print(f"{path.stem:18} {view:5} n={len(times):3} "
              f"min={ordered[0]:.3f} p50={statistics.median(times):.3f} "
              f"p95={p95:.3f} max={ordered[-1]:.3f}")
