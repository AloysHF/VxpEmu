# Game Compatibility

VxpEmu does not claim compatibility without a reproducible test. A title is
listed as **Playable** only when the criteria below are met against the
current build; everything else stays out of the table until verified.

## Verification criteria

1. The package loads: format detection and payload inflation succeed
2. The machine advances frames without hanging (deterministic headless run)
3. The title presents its intended graphics — not a blank or partial frame
4. Basic interaction works: the title reacts to scripted keypad input
5. The capture is reproducible from a clean build

Captures use the headless pipeline:

```bash
vxpemu path/to/app.vxp --screenshot shot.png --screenshot-frames 200 \
  --press 30:lsk
```

or `scripts/batch-screenshots.ps1 -GameDirectory <dir>` for a corpus. Guest
save files can be supplied with `--persist-dir DIR`; the RetroArch core uses
the frontend save directory automatically.

## Status legend

| Status | Meaning |
|---|---|
| Playable | All criteria above |
| Boots | Loads and advances frames, graphics incomplete |
| Loads | Format handling only; no execution yet |

## Compatibility list

Execution is real but compatibility is still limited. The table below is
filled from the deterministic capture pipeline as titles are verified; a
title stays at **Boots** until its intended graphics and interaction are
confirmed.

| # | Package | Screen | Capture | Status | Run notes | Notes |
|---|---------|--------|---------|--------|-----------|-------|
| 1 | 贪吃蛇 (`*1.0.5.vxp`, MRE) | 240×320 | frame 12 | Boots | `--screenshot-frames 12`: cyan fill background plus CJK text drawn through `vm_graphic_drawtext` (a diagnostic screen whose format template comes from the unimplemented resource API) | Reaches the PAINT event loop and renders real guest output; needs `vm_res_get`/`vm_res_getsizes` to advance past the diagnostic |
