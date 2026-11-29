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

or `scripts/batch-screenshots.ps1 -GameDirectory <dir>` for a corpus.

## Status legend

| Status | Meaning |
|---|---|
| Playable | All criteria above |
| Boots | Loads and advances frames, graphics incomplete |
| Loads | Format handling only; no execution yet |

## Compatibility list

No titles verified yet — the ARM interpreter and `vm_` API bridge are
under development. The table below will be filled by the verification
pipeline as execution work lands.

| # | Package | Screen | Capture | Status | Run notes | Notes |
|---|---------|--------|---------|--------|-----------|-------|
