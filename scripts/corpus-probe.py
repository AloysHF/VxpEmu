#!/usr/bin/env python3
"""Probe every corpus package with a short headless run; collect halt reasons.

Usage:
    python scripts/corpus-probe.py [--frames N] [--filter SUBSTR] [--jobs N]

Writes ``tmp/work/corpus-probe/results.json`` and prints a summary.
The probe classifies each package as:

    OK        ran the full frame budget without halting
    <Kind>    halted with that HaltReason variant (Fault, Unimplemented, ...)
    FAIL      the emulator binary refused the package (loader error)
    TIMEOUT   the run exceeded the per-package timeout
"""
import argparse
import json
import os
import re
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target/release" / ("vxpemu.exe" if os.name == "nt" else "vxpemu")
CORPUS = ROOT / "tmp/vxp_game"
OUT = ROOT / "tmp/work/corpus-probe/results.json"

RAN = re.compile(r"ran:\s*(\d+) frames,\s*(\d+) instructions(?:,\s*frame nonzero=(\d+) colors=(\d+))?")
HALT = re.compile(r"halt:\s*(\w+)")
DETAIL = re.compile(r"halt:\s*.*?\{([^}]*)\}")


def probe(pkg: Path, frames: int) -> dict:
    record = {"pkg": str(pkg.relative_to(CORPUS)), "size": pkg.stat().st_size}
    try:
        run = subprocess.run(
            [str(BIN), str(pkg), "--headless", "--frames", str(frames)],
            capture_output=True,
            encoding="utf-8",
            errors="replace",
            timeout=60,
        )
        out = run.stdout + run.stderr
    except subprocess.TimeoutExpired:
        record["status"] = "TIMEOUT"
        return record

    record["returncode"] = run.returncode
    m = RAN.search(out)
    if m:
        record["frames"] = int(m.group(1))
        record["instructions"] = int(m.group(2))
        record["nonzero"] = int(m.group(3)) if m.group(3) is not None else None
        record["colors"] = int(m.group(4)) if m.group(4) is not None else None

    m = HALT.search(out)
    if m:
        record["halt"] = m.group(1)
    d = DETAIL.search(out)
    if d:
        record["detail"] = " ".join(d.group(1).split())[:300]

    if "halt" in record:
        record["status"] = record["halt"]
    elif run.returncode != 0 or record.get("frames") != frames:
        record["status"] = "FAIL"
        record["error"] = " ".join(out.strip().splitlines()[-1:])[:300]
    else:
        record["status"] = "OK"
    return record


def describe(record: dict) -> str:
    bits = [record["status"].ljust(13)]
    if "detail" in record:
        bits.append(record["detail"][:110].ljust(110))
    bits.append(f"nz={record.get('nonzero')} c={record.get('colors')}")
    bits.append(record["pkg"])
    return " ".join(bits)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--frames", type=int, default=30)
    ap.add_argument("--filter", default=None, help="only probe packages whose path contains this")
    ap.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 4) // 2))
    args = ap.parse_args()

    if not BIN.exists():
        print(f"missing binary: {BIN} (run: cargo build --release -p vxpemu)", file=sys.stderr)
        return 2

    pkgs = []
    for dirpath, _dirnames, filenames in os.walk(CORPUS):
        for name in filenames:
            if name.lower().endswith((".vxp", ".axf")):
                pkg = Path(dirpath) / name
                if args.filter and args.filter not in str(pkg):
                    continue
                pkgs.append(pkg)
    pkgs.sort()
    print(f"probing {len(pkgs)} packages with {args.jobs} workers", file=sys.stderr)

    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        results = list(pool.map(lambda p: probe(p, args.frames), pkgs))

    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(results, ensure_ascii=False, indent=1), encoding="utf-8")

    print("status:", Counter(r["status"] for r in results))
    halts = Counter(r.get("detail", "") for r in results if r["status"] not in ("OK", "FAIL"))
    for detail, count in halts.most_common(25):
        print(f"  {count:4d}  {detail[:150]}")
    print("render:", Counter(
        "blank" if not r.get("nonzero") else f"{r.get('colors')} colors"
        for r in results if r["status"] == "OK"
    ))
    for r in results:
        print(describe(r))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
