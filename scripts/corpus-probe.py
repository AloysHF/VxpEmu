#!/usr/bin/env python3
"""Probe every corpus package with a short headless run; collect halt reasons."""
import subprocess, re, json, os, sys
from pathlib import Path
from collections import Counter

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target/release/vxpemu"
CORPUS = ROOT / "tmp/vxp_game"
OUT = Path("corpus-probe-results.json")
results = []
pkgs = []
for dirpath, dirnames, filenames in os.walk(CORPUS):
    for name in filenames:
        if name.lower().endswith((".vxp", ".axf")):
            pkgs.append(Path(dirpath) / name)
pkgs.sort()
print(f"probing {len(pkgs)} packages", file=sys.stderr)
for pkg in pkgs:
    try:
        r = subprocess.run(
            [str(BIN), str(pkg), "--headless", "--frames", "30"],
            capture_output=True, text=True, timeout=20,
        )
        out = r.stdout + r.stderr
    except subprocess.TimeoutExpired:
        results.append({"pkg": str(pkg.relative_to(CORPUS)), "status": "TIMEOUT"})
        continue
    halt = None
    m = re.search(r"halt:\s*(\S+)", out)
    if m: halt = m.group(1)
    api = None
    m = re.search(r'halt: ApiNotImplemented \{ name: "([^"]+)"', out)
    if m: api = m.group(1)
    thumb = "thumb state not implemented" in out
    res = re.search(r"frame nonzero=(\d+) colors=(\d+)", out)
    results.append({
        "pkg": str(pkg.relative_to(CORPUS)),
        "status": "FAIL" if r.returncode != 0 else ("OK" if halt is None else halt),
        "api": api, "thumb": thumb,
        "nonzero": int(res.group(1)) if res else None,
        "colors": int(res.group(2)) if res else None,
    })
OUT.write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
print("status:", Counter(x["status"] for x in results))
print("apis:", Counter(x["api"] for x in results if x["api"]))
print("thumb:", sum(1 for x in results if x["thumb"]))
for x in results:
    print(x["status"], x.get("api") or "", x["pkg"])
