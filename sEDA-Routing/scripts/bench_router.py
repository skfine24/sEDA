#!/usr/bin/env python3
"""Repeatable router wall-clock benchmark for `seda-routing plan --stage route`.

Runs the router on an unmodified board (plans go to --out-dir) and reports the
external wall time plus the per-stage timings recorded in route JSON.
"""

import argparse
import json
import subprocess
import sys
import time
from pathlib import Path


def main() -> int:
    root = Path(__file__).resolve().parent.parent
    exe_name = "seda-routing.exe" if sys.platform == "win32" else "seda-routing"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("board", type=Path)
    parser.add_argument("--exe", type=Path, default=root / "target" / "release" / exe_name)
    parser.add_argument("--out-dir", type=Path, default=Path("seda-routing-bench"))
    parser.add_argument("--grid", type=float, default=0.2)
    parser.add_argument("--passes", type=int, default=12)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--attempts", type=int, default=1)
    parser.add_argument("--neck-down-width", type=float)
    parser.add_argument("--neck-down-all", action="store_true")
    parser.add_argument("--repeat", type=int, default=1)
    args = parser.parse_args()

    board = args.board.resolve()
    stem = board.stem
    for run in range(1, args.repeat + 1):
        out_dir = args.out_dir / f"run{run}"
        out_dir.mkdir(parents=True, exist_ok=True)
        cmd = [
            str(args.exe),
            "plan",
            str(board),
            "--stage",
            "route",
            "--out-dir",
            str(out_dir),
            "--grid",
            str(args.grid),
            "--route-passes",
            str(args.passes),
            "--seed",
            str(args.seed),
            "--attempts",
            str(args.attempts),
        ]
        if args.neck_down_width is not None:
            cmd += ["--neck-down-width", str(args.neck_down_width)]
        if args.neck_down_all:
            cmd.append("--neck-down-all")
        start = time.perf_counter()
        proc = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        wall = time.perf_counter() - start
        route_path = out_dir / f"{stem}.route.json"
        if not route_path.exists():
            sys.stderr.write(proc.stderr)
            return 1
        route = json.loads(route_path.read_text(encoding="utf-8-sig"))
        valid_path = out_dir / f"{stem}.validation.json"
        valid_ok = None
        if valid_path.exists():
            valid_ok = json.loads(valid_path.read_text(encoding="utf-8-sig")).get("ok")
        stats = route["stats"]
        timings = stats.get("timings", {})
        row = {
            "run": run,
            "wall_s": round(wall, 2),
            "exit_code": proc.returncode,
            "grid_mm": route["grid_mm"],
            "layers": len(route["signal_layers"]),
            "routed": f"{stats['nets_routed']}/{stats['nets_total']}",
            "unrouted": len(route["unrouted"]),
            "tracks": stats["tracks"],
            "vias": stats["vias"],
            "length_mm": round(stats["routed_length_mm"], 1),
            "passes": stats["passes"],
            "validation_ok": valid_ok,
            "attempt_s": round(timings.get("attempt_ms", 0.0) / 1000.0, 2),
            "total_ms_s": round(timings.get("total_ms", 0.0) / 1000.0, 2),
            "congestion_s": round(timings.get("congestion_ms", 0.0) / 1000.0, 2),
            "legalization_s": round(timings.get("legalization_ms", 0.0) / 1000.0, 2),
            "repair_s": round(timings.get("repair_ms", 0.0) / 1000.0, 2),
            "cleanup_s": round(timings.get("cleanup_ms", 0.0) / 1000.0, 2),
        }
        print(json.dumps(row, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
