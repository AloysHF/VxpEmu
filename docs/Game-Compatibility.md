# Game Compatibility

VxpEmu does not claim compatibility without a reproducible test. A title is
listed as **Playable** only when the criteria below are met against the
current build; everything else stays out of the Playable table until
verified.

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
| Fault | Execution halts on a fault or an unimplemented API |

## Verified titles

| # | Package | Screen | Capture | Status | Run notes | Notes |
|---|---------|--------|---------|--------|-----------|-------|
| 1 | 贪吃蛇 (`*1.0.5.vxp`, MRE) | 240×320 | frame 12 | Boots | `--screenshot-frames 12`: cyan fill background plus CJK text drawn through `vm_graphic_drawtext` (a diagnostic screen whose format template comes from the unimplemented resource API) | Reaches the PAINT event loop and renders real guest output; needs `vm_res_get_string` to advance past the diagnostic |

## Corpus bring-up survey

The following is a deterministic 30-frame headless probe of the local
corpus (MRE-era packages). It measures execution progress only — a "ran"
result does **not** mean the title renders correctly. Several titles run to
the frame budget while their framebuffer remains blank, so they stay at
**Boots/Loads** rather than Playable.

| Package family | Result after API bring-up |
|---|---|
| NesGo 1 MB / 2 MB (`②游戏`) | Runs 200+ frames with scripted input; framebuffer still blank (Boots) |
| 截屏2023 (`①软件`) | Runs 200 frames; draws into its guest canvas but the captured pixels depend on unavailable host screen data (Boots) |
| 测试栈内存大小 / 白跑分 (`①软件`) | Reach the frame budget; blank frame (Boots) |
| VRE-era OperaMini / QQ2011 / QQBrowser / 手机信息查看 | Halt on a memory fault: these packages set a 2 MiB stack pointer while their tag declares a smaller RAM size (Fault) |
| MTK魔法寿司 / Vxp资源提取器 | `ET_DYN` loader + Thumb bring-up: now execute 200+ guest instructions but halt on null pointers (Fault) |

The next compatibility work targets the VRE stack/RAM convention and the
null-pointer paths exposed by the two `ET_DYN` packages; see the project
status notes for the active investigation.
