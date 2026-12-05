# Game Compatibility

## Verification criteria

A game qualifies as **Playable** when the package loads, intended gameplay
graphics appear, scripted controls change the game state, and a clean
release build can reproduce the result. **Boots** indicates the title runs
with limited graphics or interaction. **Fault** indicates a CPU, memory,
or API halt.

## Verified titles

| # | Package | Screen | Capture | Status | Run notes | Notes |
|---|---------|--------|---------|--------|-----------|-------|
| 1 | 美少女炫彩方块 (`Blocks1231qv.axf`, VRE) | 240×320 | <img src="images/Blocks1231qv.png" width="120" alt="Blocks1231qv"> Frame 220 | Playable | Entered the board and moved the active piece left and right | Verified with desktop scripted input and libretro RetroPad |
| 2 | 直升机 (`MTK直升机_176220.vxp`, MRE) | 240×320 | <img src="images/MTK%E7%9B%B4%E5%8D%87%E6%9C%BA_176220.png" width="120" alt="MTK直升机_176220"> Frame 241 | Playable | The course scrolls, the score advances, and the helicopter responds to the confirm key | The 176×220 play area is centered in the guest screen. Verified with desktop scripted input and libretro RetroPad |
| 3 | 贪吃蛇 v1.0.5 (`贪吃蛇 v1.0.5.vxp`, MRE) | 240×320 | <img src="images/%E8%B4%AA%E5%90%83%E8%9B%87%20v1.0.5.png" width="120" alt="贪吃蛇 v1.0.5"> Frame 120 | Boots | Reaches the Chinese game menu | Gameplay remains unverified |

### Reproducing the gameplay checks

Build with `cargo build --workspace --release`, then give the standalone
binary your own copy of the indicated package.

```bash
vxpemu Blocks1231qv.axf --screenshot blocks.png --screenshot-frames 220 \
  --press 20:lsk,40:ok,100:ok,176:right,180:right,184:right,188:right,192:right,196:right

vxpemu MTK直升机_176220.vxp --screenshot helicopter.png --screenshot-frames 241 \
  --press 75:ok,100:ok,135:ok
```

For the blocks control run, keep `20:lsk,40:ok,100:ok` and omit the
right presses. For the helicopter control run, omit `--press`. Use
`--headless --frames N` with the same schedule to check the guest halt
status. In libretro, use A or B to send OK, Y for the left soft key, and
the D-pad for the directions.

## Reproduced game screens

| Package | Frame | Input | Visible screen |
|---|---:|---|---|
| `扑鱼达人_240x320_SC.vxp` | 300 | Keys and taps | Underwater playfield with fish, cannon, and HUD |
| `极品飞车 Need For Speed 240x320.vxp` | 200 | Keys and taps | Race in progress with course, car, and lap HUD |
| `黄金矿工_240x320_CHEN.vxp` | 200 | Idle | Game title and main menu |
| `愤怒的小鸟_240x320_SC.vxp` | 200 | Idle | Game title and start button |
| `水果忍者_240x320_SC.vxp` | 200 | Keys and taps | Mode-selection screen |
| `N.O.V.A.3 240x320.vxp` | 300 | Idle | Language-selection screen |
| `iacNES_超级玛丽_1500k.vxp` | 200 | Idle | Touch controls and a partial game image |

The fishing and racing recipes enter playfields while their idle runs
show title screens. Run the following to reproduce the fishing capture.

```bash
vxpemu "扑鱼达人_240x320_SC.vxp" --screenshot fishing.png --screenshot-frames 300 \
  --press 30:lsk,60:lsk,90:ok,120:ok,150:lsk,180:ok \
  --tap 40:120:160,75:24:304,110:228:304,145:120:160,175:120:160
```

### Screens recovered from black output

| Package | Frame | Input | Visible screen |
|---|---:|---|---|
| `life1022qv【环岛浮生记】.axf` | 200 | Idle | Illustrated title and menu |
| `Russian.axf` | 200 | Idle | Title and menu |
| `劲舞坛之五月天.vxp` | 200 | Six keys | Dancer and directional prompts |
| `拳皇2010.vxp` | 200 | Six keys | Arena, status bars, and on-screen controls |
| `三国关羽传_v1.01.vxp` | 200 | Six keys | Illustrated title and start prompt |
| `贪吃蛇.vxp` | 400 | Six keys | Game-over screen with the game HUD |
| `QCS反恐特警_v100.vxp` | 200 | Six keys | Mission information panel |
| `pgy_240X320.vxp` | 200 | Idle | Sky, grass, and lock control |
| `三国争霸_v106.vxp` | 600 | Extended keys and taps | In-game movement tutorial with both fighters and the HUD |
| `超人 Superman 240x320.vxp` | 600 | Extended keys and taps | Superman and the scrolling scene |
| `复仇者 Avengers 240x320.vxp` | 400 | Six keys | Illustrated game logo |
| `泡泡疯狂街机 Bubble Frenzy Arcrade Nokia 220 225 215 222.vxp` | 200 | Keys and taps | Illustrated loading screen |
| `神奇蜘蛛侠(1) The Amazing Spider-Man (1).vxp` | 900 | Title recipe | Demo character and street scene with background tile artifacts |
| `小大城市移动免费增值 Little Big City Mobile Freemium.vxp` | 600 | Extended keys and taps | In-game map with a building and the HUD |
| `真实足球 Real Football 2012 240x320.vxp` | 200 | Idle | Language-selection screen |
| `Gameloft商店直播 Gameloft store live (works in nokia 220,225,222).vxp` | 200 | Idle | Startup dialog reporting that the SIM card is missing |
| `NesGo_1MB_21.5.2508.vxp` and `NesGo_2MB_21.5.2508.vxp` | 200 | Idle | File picker awaiting an external NES ROM |
| `复仇者 TheAvengers 320x480.vxp` | 4500 | Idle | Connection timeout dialog |
| `脑力挑战 Brain Challenge 3 320x480.vxp` | 1560 | Title recipe | First Daily Test challenge with the number-order controls |
| `武林OL2.0.vxp` | 200 | Idle | Illustrated title screen |

Both NesGo builds opened a local test cartridge after an OK press in the
file picker. Changing its palette changed the displayed cartridge pixels.
The landscape panel shows more of the cartridge display. The default
240×320 panel still shows only its upper strip. The gallery uses the
file picker as its capture because the user supplies the ROM. See
[Standalone Emulator](Standalone-Emulator.md#persistence) for the setup.

## Corpus screenshot survey

The standalone batch script ran all original AXF and VXP packages,
including packages with LZMA1-compressed images. The third pass adds
taps in guest coordinates suited to the default 240×320 panel. The
script uses fixed recipes for selected titles, including the 900-frame
Spider-Man demo. The packages previously captured in black were also run
with a 400-frame key pass and a 600-frame extended key-and-tap pass.

```powershell
./scripts/batch-screenshots.ps1 -GameDirectory <package-directory> `
  -OutputDirectory <idle-output> -ReportPath <idle-report.json>
./scripts/batch-screenshots.ps1 -GameDirectory <package-directory> `
  -OutputDirectory <key-output> -ReportPath <key-report.json> `
  -Press 30:lsk,60:lsk,90:ok,120:ok,150:lsk,180:ok
./scripts/batch-screenshots.ps1 -GameDirectory <package-directory> `
  -OutputDirectory <tap-output> -ReportPath <tap-report.json> `
  -Press 30:lsk,60:lsk,90:ok,120:ok,150:lsk,180:ok `
  -Tap 40:120:160,75:24:304,110:228:304,145:120:160,175:120:160
```

For the 400-frame pass, add `-Frames 400` to the six-key command. The
extended pass uses the following schedule.

```powershell
./scripts/batch-screenshots.ps1 -GameDirectory <package-directory> `
  -Frames 600 -OutputDirectory <extended-output> -ReportPath <extended-report.json> `
  -Press 30:lsk,60:lsk,90:ok,120:ok,150:lsk,180:ok,260:ok,340:lsk,420:ok,500:ok,540:right `
  -Tap 210:120:160,300:120:208,380:120:160,460:22:301,560:120:160
```

Each row shows one capture. The recovery examples use the inputs listed
above. For other rows, selection favors multicolor frames, then
runs without a guest halt, then more colors and more nonzero pixels.
Idle wins an exact tie. Multicolor frames include splash screens, menus,
and diagnostics. The gameplay and screen checks above describe visually
verified results.

| Format | Files | PNGs | Multicolor | Uniform | Guest halts | No PNG |
|---|---:|---:|---:|---:|---:|---:|
| `.axf` | 29 | 29 | 29 | 0 | 0 | 0 |
| `.vxp` | 303 | 302 | 302 | 0 | 9 | 1 |
| Total | 332 | 331 | 331 | 0 | 9 | 1 |

Guest halts include faults, unsupported instructions or APIs, and
requested exits. Both NesGo builds open the file picker. The 24 iacNES
packages render touch controls and the top strip of the game area.
The Doraemon package ends inside its declared resource data and lacks
the compressed-image descriptor. A complete copy is needed to run its
rendering check.

### AXF captures

| # | Package | Screenshot | Result | Capture | Details |
|---:|---|---|---|---|---|
| 1 | <code>aike826qv【百科搜索】.axf</code> | <img src="images/aike826qv%E3%80%90%E7%99%BE%E7%A7%91%E6%90%9C%E7%B4%A2%E3%80%91.png" width="120" alt="aike826qv【百科搜索】"> | Captured | 200 frames, idle | 240×320, 169 colors, 59296 nonzero pixels |
| 2 | <code>aqgs-qvga1【爱情故事1】.axf</code> | <img src="images/aqgs-qvga1%E3%80%90%E7%88%B1%E6%83%85%E6%95%85%E4%BA%8B1%E3%80%91.png" width="120" alt="aqgs-qvga1【爱情故事1】"> | Captured | 200 frames, keys and taps | 240×320, 52 colors, 12512 nonzero pixels |
| 3 | <code>aqgs-qvga2【爱情故事2】.axf</code> | <img src="images/aqgs-qvga2%E3%80%90%E7%88%B1%E6%83%85%E6%95%85%E4%BA%8B2%E3%80%91.png" width="120" alt="aqgs-qvga2【爱情故事2】"> | Captured | 200 frames, keys and taps | 240×320, 52 colors, 12329 nonzero pixels |
| 4 | <code>Blocks1231qv.axf</code> | <img src="images/Blocks1231qv.png" width="120" alt="Blocks1231qv"> | Captured | 220 frames, title recipe | 240×320, 83 colors, 74452 nonzero pixels |
| 5 | <code>ddz0905qv24【美女斗地主】.axf</code> | <img src="images/ddz0905qv24%E3%80%90%E7%BE%8E%E5%A5%B3%E6%96%97%E5%9C%B0%E4%B8%BB%E3%80%91.png" width="120" alt="ddz0905qv24【美女斗地主】"> | Captured | 200 frames, idle | 240×320, 89 colors, 72667 nonzero pixels |
| 6 | <code>differ0116qv.axf</code> | <img src="images/differ0116qv.png" width="120" alt="differ0116qv"> | Captured | 200 frames, idle | 240×320, 124 colors, 76800 nonzero pixels |
| 7 | <code>ebook1217qv【精品小说】.axf</code> | <img src="images/ebook1217qv%E3%80%90%E7%B2%BE%E5%93%81%E5%B0%8F%E8%AF%B4%E3%80%91.png" width="120" alt="ebook1217qv【精品小说】"> | Captured | 200 frames, idle | 240×320, 89 colors, 76800 nonzero pixels |
| 8 | <code>EMap1203.axf</code> | <img src="images/EMap1203.png" width="120" alt="EMap1203"> | Captured | 200 frames, six keys | 240×320, 95 colors, 28442 nonzero pixels |
| 9 | <code>fanfanleQVGA【翻翻乐】.axf</code> | <img src="images/fanfanleQVGA%E3%80%90%E7%BF%BB%E7%BF%BB%E4%B9%90%E3%80%91.png" width="120" alt="fanfanleQVGA【翻翻乐】"> | Captured | 200 frames, idle | 240×320, 323 colors, 76800 nonzero pixels |
| 10 | <code>fksf1【疯狂少妇1】.axf</code> | <img src="images/fksf1%E3%80%90%E7%96%AF%E7%8B%82%E5%B0%91%E5%A6%871%E3%80%91.png" width="120" alt="fksf1【疯狂少妇1】"> | Captured | 200 frames, keys and taps | 240×320, 52 colors, 12279 nonzero pixels |
| 11 | <code>fksf2【疯狂少妇2】.axf</code> | <img src="images/fksf2%E3%80%90%E7%96%AF%E7%8B%82%E5%B0%91%E5%A6%872%E3%80%91.png" width="120" alt="fksf2【疯狂少妇2】"> | Captured | 200 frames, keys and taps | 240×320, 52 colors, 11991 nonzero pixels |
| 12 | <code>fksf3【疯狂少妇3】.axf</code> | <img src="images/fksf3%E3%80%90%E7%96%AF%E7%8B%82%E5%B0%91%E5%A6%873%E3%80%91.png" width="120" alt="fksf3【疯狂少妇3】"> | Captured | 200 frames, keys and taps | 240×320, 52 colors, 12743 nonzero pixels |
| 13 | <code>fksf4【疯狂少妇4】.axf</code> | <img src="images/fksf4%E3%80%90%E7%96%AF%E7%8B%82%E5%B0%91%E5%A6%874%E3%80%91.png" width="120" alt="fksf4【疯狂少妇4】"> | Captured | 200 frames, keys and taps | 240×320, 52 colors, 14155 nonzero pixels |
| 14 | <code>joke081120qv【快乐驿站】.axf</code> | <img src="images/joke081120qv%E3%80%90%E5%BF%AB%E4%B9%90%E9%A9%BF%E7%AB%99%E3%80%91.png" width="120" alt="joke081120qv【快乐驿站】"> | Captured | 200 frames, idle | 240×320, 157 colors, 76800 nonzero pixels |
| 15 | <code>life1022qv【环岛浮生记】.axf</code> | <img src="images/life1022qv%E3%80%90%E7%8E%AF%E5%B2%9B%E6%B5%AE%E7%94%9F%E8%AE%B0%E3%80%91.png" width="120" alt="life1022qv【环岛浮生记】"> | Captured | 200 frames, idle | 240×320, 68 colors, 76800 nonzero pixels |
| 16 | <code>mhbsV15qv-d.axf</code> | <img src="images/mhbsV15qv-d.png" width="120" alt="mhbsV15qv-d"> | Captured | 200 frames, idle | 240×320, 281 colors, 76800 nonzero pixels |
| 17 | <code>pushBox0819【推箱子】.axf</code> | <img src="images/pushBox0819%E3%80%90%E6%8E%A8%E7%AE%B1%E5%AD%90%E3%80%91.png" width="120" alt="pushBox0819【推箱子】"> | Captured | 200 frames, idle | 240×320, 258 colors, 75167 nonzero pixels |
| 18 | <code>qqball0910qv【变色QQ球】.axf</code> | <img src="images/qqball0910qv%E3%80%90%E5%8F%98%E8%89%B2QQ%E7%90%83%E3%80%91.png" width="120" alt="qqball0910qv【变色QQ球】"> | Captured | 200 frames, idle | 240×320, 135 colors, 76800 nonzero pixels |
| 19 | <code>qzgz1219qv【墙中公主】.axf</code> | <img src="images/qzgz1219qv%E3%80%90%E5%A2%99%E4%B8%AD%E5%85%AC%E4%B8%BB%E3%80%91.png" width="120" alt="qzgz1219qv【墙中公主】"> | Captured | 200 frames, six keys | 240×320, 351 colors, 75969 nonzero pixels |
| 20 | <code>Russian.axf</code> | <img src="images/Russian.png" width="120" alt="Russian"> | Captured | 200 frames, idle | 240×320, 257 colors, 76800 nonzero pixels |
| 21 | <code>stock1_8【天赐股通】.axf</code> | <img src="images/stock1_8%E3%80%90%E5%A4%A9%E8%B5%90%E8%82%A1%E9%80%9A%E3%80%91.png" width="120" alt="stock1_8【天赐股通】"> | Captured | 200 frames, six keys | 240×320, 19 colors, 30179 nonzero pixels |
| 22 | <code>sudu0801qv【开心数独】.axf</code> | <img src="images/sudu0801qv%E3%80%90%E5%BC%80%E5%BF%83%E6%95%B0%E7%8B%AC%E3%80%91.png" width="120" alt="sudu0801qv【开心数独】"> | Captured | 200 frames, six keys | 240×320, 130 colors, 73461 nonzero pixels |
| 23 | <code>supermary-qv.axf</code> | <img src="images/supermary-qv.png" width="120" alt="supermary-qv"> | Captured | 200 frames, idle | 240×320, 191 colors, 76800 nonzero pixels |
| 24 | <code>Tank0210qv.axf</code> | <img src="images/Tank0210qv.png" width="120" alt="Tank0210qv"> | Captured | 200 frames, idle | 240×320, 264 colors, 74829 nonzero pixels |
| 25 | <code>tqyb0225qv.axf</code> | <img src="images/tqyb0225qv.png" width="120" alt="tqyb0225qv"> | Captured | 200 frames, idle | 240×320, 203 colors, 76800 nonzero pixels |
| 26 | <code>train1204qv【列车时刻查询】.axf</code> | <img src="images/train1204qv%E3%80%90%E5%88%97%E8%BD%A6%E6%97%B6%E5%88%BB%E6%9F%A5%E8%AF%A2%E3%80%91.png" width="120" alt="train1204qv【列车时刻查询】"> | Captured | 200 frames, idle | 240×320, 275 colors, 61262 nonzero pixels |
| 27 | <code>trave103qv.axf</code> | <img src="images/trave103qv.png" width="120" alt="trave103qv"> | Captured | 200 frames, idle | 240×320, 1150 colors, 29919 nonzero pixels |
| 28 | <code>wpzj0224qv800.axf</code> | <img src="images/wpzj0224qv800.png" width="120" alt="wpzj0224qv800"> | Captured | 200 frames, idle | 240×320, 83 colors, 75350 nonzero pixels |
| 29 | <code>xgmj1008qv【性感麻将】.axf</code> | <img src="images/xgmj1008qv%E3%80%90%E6%80%A7%E6%84%9F%E9%BA%BB%E5%B0%86%E3%80%91.png" width="120" alt="xgmj1008qv【性感麻将】"> | Captured | 200 frames, idle | 240×320, 269 colors, 75830 nonzero pixels |

### VXP captures

| # | Package | Screenshot | Result | Capture | Details |
|---:|---|---|---|---|---|
| 30 | <code>贪吃蛇 v1.0.5.vxp</code> | <img src="images/%E8%B4%AA%E5%90%83%E8%9B%87%20v1.0.5.png" width="120" alt="贪吃蛇 v1.0.5"> | Captured | 120 frames, idle | 240×320, 3 colors, 67868 nonzero pixels |
| 31 | <code>iacNES_1944_1280k.vxp</code> | <img src="images/iacNES_1944_1280k.png" width="120" alt="iacNES_1944_1280k"> | Partial game image | 200 frames, idle | 240×320, 8 colors, 61769 nonzero pixels |
| 32 | <code>iacNES_炸弹人2(无敌版)_1280k.vxp</code> | <img src="images/iacNES_%E7%82%B8%E5%BC%B9%E4%BA%BA2%28%E6%97%A0%E6%95%8C%E7%89%88%29_1280k.png" width="120" alt="iacNES_炸弹人2(无敌版)_1280k"> | Partial game image | 200 frames, idle | 240×320, 10 colors, 67580 nonzero pixels |
| 33 | <code>iacNES_1944_2048k.vxp</code> | <img src="images/iacNES_1944_2048k.png" width="120" alt="iacNES_1944_2048k"> | Partial game image | 200 frames, idle | 240×320, 8 colors, 61769 nonzero pixels |
| 34 | <code>iacNES_超级马里奥兄弟3_2800k.vxp</code> | <img src="images/iacNES_%E8%B6%85%E7%BA%A7%E9%A9%AC%E9%87%8C%E5%A5%A5%E5%85%84%E5%BC%9F3_2800k.png" width="120" alt="iacNES_超级马里奥兄弟3_2800k"> | Partial game image | 200 frames, idle | 240×320, 5 colors, 61419 nonzero pixels |
| 35 | <code>iacNES_超级玛丽_1500k.vxp</code> | <img src="images/iacNES_%E8%B6%85%E7%BA%A7%E7%8E%9B%E4%B8%BD_1500k.png" width="120" alt="iacNES_超级玛丽_1500k"> | Partial game image | 200 frames, idle | 240×320, 9 colors, 67662 nonzero pixels |
| 36 | <code>iacNES_弹射球_1500k.vxp</code> | <img src="images/iacNES_%E5%BC%B9%E5%B0%84%E7%90%83_1500k.png" width="120" alt="iacNES_弹射球_1500k"> | Partial game image | 200 frames, idle | 240×320, 6 colors, 61503 nonzero pixels |
| 37 | <code>iacNES_俄罗斯方块_1500k.vxp</code> | <img src="images/iacNES_%E4%BF%84%E7%BD%97%E6%96%AF%E6%96%B9%E5%9D%97_1500k.png" width="120" alt="iacNES_俄罗斯方块_1500k"> | Partial game image | 200 frames, idle | 240×320, 15 colors, 64391 nonzero pixels |
| 38 | <code>iacNES_古墓丽影_2800k.vxp</code> | <img src="images/iacNES_%E5%8F%A4%E5%A2%93%E4%B8%BD%E5%BD%B1_2800k.png" width="120" alt="iacNES_古墓丽影_2800k"> | Partial game image | 200 frames, idle | 240×320, 10 colors, 62979 nonzero pixels |
| 39 | <code>iacNES_魂斗罗S枪30条命_1280k.vxp</code> | <img src="images/iacNES_%E9%AD%82%E6%96%97%E7%BD%97S%E6%9E%AA30%E6%9D%A1%E5%91%BD_1280k.png" width="120" alt="iacNES_魂斗罗S枪30条命_1280k"> | Partial game image | 200 frames, idle | 240×320, 5 colors, 61419 nonzero pixels |
| 40 | <code>iacNES_魂斗罗S枪30条命_2048k.vxp</code> | <img src="images/iacNES_%E9%AD%82%E6%96%97%E7%BD%97S%E6%9E%AA30%E6%9D%A1%E5%91%BD_2048k.png" width="120" alt="iacNES_魂斗罗S枪30条命_2048k"> | Partial game image | 200 frames, idle | 240×320, 5 colors, 61419 nonzero pixels |
| 41 | <code>iacNES_洛克人x_2800k.vxp</code> | <img src="images/iacNES_%E6%B4%9B%E5%85%8B%E4%BA%BAx_2800k.png" width="120" alt="iacNES_洛克人x_2800k"> | Partial game image | 200 frames, idle | 240×320, 6 colors, 67709 nonzero pixels |
| 42 | <code>iacNES_冒险岛_1500k.vxp</code> | <img src="images/iacNES_%E5%86%92%E9%99%A9%E5%B2%9B_1500k.png" width="120" alt="iacNES_冒险岛_1500k"> | Partial game image | 200 frames, idle | 240×320, 6 colors, 67117 nonzero pixels |
| 43 | <code>iacNES_冒险岛3_2800k.vxp</code> | <img src="images/iacNES_%E5%86%92%E9%99%A9%E5%B2%9B3_2800k.png" width="120" alt="iacNES_冒险岛3_2800k"> | Partial game image | 200 frames, idle | 240×320, 6 colors, 67709 nonzero pixels |
| 44 | <code>iacNES_坦克大战_1500k.vxp</code> | <img src="images/iacNES_%E5%9D%A6%E5%85%8B%E5%A4%A7%E6%88%98_1500k.png" width="120" alt="iacNES_坦克大战_1500k"> | Partial game image | 200 frames, idle | 240×320, 5 colors, 61419 nonzero pixels |
| 45 | <code>iacNES_天使之翼2_3072k.vxp</code> | <img src="images/iacNES_%E5%A4%A9%E4%BD%BF%E4%B9%8B%E7%BF%BC2_3072k.png" width="120" alt="iacNES_天使之翼2_3072k"> | Partial game image | 200 frames, idle | 240×320, 10 colors, 61555 nonzero pixels |
| 46 | <code>iacNES_围棋大战_1500k.vxp</code> | <img src="images/iacNES_%E5%9B%B4%E6%A3%8B%E5%A4%A7%E6%88%98_1500k.png" width="120" alt="iacNES_围棋大战_1500k"> | Partial game image | 200 frames, idle | 240×320, 9 colors, 62084 nonzero pixels |
| 47 | <code>iacNES_星际战机_1500k.vxp</code> | <img src="images/iacNES_%E6%98%9F%E9%99%85%E6%88%98%E6%9C%BA_1500k.png" width="120" alt="iacNES_星际战机_1500k"> | Partial game image | 200 frames, idle | 240×320, 8 colors, 61550 nonzero pixels |
| 48 | <code>iacNES_雪人兄弟_2800k.vxp</code> | <img src="images/iacNES_%E9%9B%AA%E4%BA%BA%E5%85%84%E5%BC%9F_2800k.png" width="120" alt="iacNES_雪人兄弟_2800k"> | Partial game image | 200 frames, idle | 240×320, 7 colors, 61714 nonzero pixels |
| 49 | <code>iacNES_月宫桌球_1500k.vxp</code> | <img src="images/iacNES_%E6%9C%88%E5%AE%AB%E6%A1%8C%E7%90%83_1500k.png" width="120" alt="iacNES_月宫桌球_1500k"> | Partial game image | 200 frames, idle | 240×320, 8 colors, 61972 nonzero pixels |
| 50 | <code>iacNES_炸弹人2(无敌版)_2048k.vxp</code> | <img src="images/iacNES_%E7%82%B8%E5%BC%B9%E4%BA%BA2%28%E6%97%A0%E6%95%8C%E7%89%88%29_2048k.png" width="120" alt="iacNES_炸弹人2(无敌版)_2048k"> | Partial game image | 200 frames, idle | 240×320, 10 colors, 67580 nonzero pixels |
| 51 | <code>iacNES_炸弹人无敌版_1500k.vxp</code> | <img src="images/iacNES_%E7%82%B8%E5%BC%B9%E4%BA%BA%E6%97%A0%E6%95%8C%E7%89%88_1500k.png" width="120" alt="iacNES_炸弹人无敌版_1500k"> | Partial game image | 200 frames, idle | 240×320, 8 colors, 64137 nonzero pixels |
| 52 | <code>iacNES_智慧方块_1500k.vxp</code> | <img src="images/iacNES_%E6%99%BA%E6%85%A7%E6%96%B9%E5%9D%97_1500k.png" width="120" alt="iacNES_智慧方块_1500k"> | Partial game image | 200 frames, idle | 240×320, 9 colors, 64375 nonzero pixels |
| 53 | <code>iacNES_中国象棋_1500k.vxp</code> | <img src="images/iacNES_%E4%B8%AD%E5%9B%BD%E8%B1%A1%E6%A3%8B_1500k.png" width="120" alt="iacNES_中国象棋_1500k"> | Partial game image | 200 frames, idle | 240×320, 9 colors, 67709 nonzero pixels |
| 54 | <code>iacNES_最终幻想3_3584k.vxp</code> | <img src="images/iacNES_%E6%9C%80%E7%BB%88%E5%B9%BB%E6%83%B33_3584k.png" width="120" alt="iacNES_最终幻想3_3584k"> | Partial game image | 200 frames, idle | 240×320, 6 colors, 64989 nonzero pixels |
| 55 | <code>MTK直升机_176220.vxp</code> | <img src="images/MTK%E7%9B%B4%E5%8D%87%E6%9C%BA_176220.png" width="120" alt="MTK直升机_176220"> | Captured | 241 frames, title recipe | 240×320, 201 colors, 32561 nonzero pixels |
| 56 | <code>MTK直升机_176220(后台退出版).vxp</code> | <img src="images/MTK%E7%9B%B4%E5%8D%87%E6%9C%BA_176220%28%E5%90%8E%E5%8F%B0%E9%80%80%E5%87%BA%E7%89%88%29.png" width="120" alt="MTK直升机_176220(后台退出版)"> | Captured | 200 frames, idle | 240×320, 232 colors, 76667 nonzero pixels |
| 57 | <code>MTK智能拼图_128x128.vxp</code> | <img src="images/MTK%E6%99%BA%E8%83%BD%E6%8B%BC%E5%9B%BE_128x128.png" width="120" alt="MTK智能拼图_128x128"> | Captured | 200 frames, idle | 128×128, 2 colors, 16384 nonzero pixels |
| 58 | <code>MTK智能拼图_128x160.vxp</code> | <img src="images/MTK%E6%99%BA%E8%83%BD%E6%8B%BC%E5%9B%BE_128x160.png" width="120" alt="MTK智能拼图_128x160"> | Captured | 200 frames, idle | 128×160, 4 colors, 20480 nonzero pixels |
| 59 | <code>MTK智能拼图_176x220.vxp</code> | <img src="images/MTK%E6%99%BA%E8%83%BD%E6%8B%BC%E5%9B%BE_176x220.png" width="120" alt="MTK智能拼图_176x220"> | Captured | 200 frames, idle | 176×220, 4 colors, 38720 nonzero pixels |
| 60 | <code>MTK智能拼图_240x320.vxp</code> | <img src="images/MTK%E6%99%BA%E8%83%BD%E6%8B%BC%E5%9B%BE_240x320.png" width="120" alt="MTK智能拼图_240x320"> | Captured | 200 frames, idle | 240×320, 4 colors, 76800 nonzero pixels |
| 61 | <code>MTK智能拼图_240x400.vxp</code> | <img src="images/MTK%E6%99%BA%E8%83%BD%E6%8B%BC%E5%9B%BE_240x400.png" width="120" alt="MTK智能拼图_240x400"> | Captured | 200 frames, idle | 240×400, 2 colors, 96000 nonzero pixels |
| 62 | <code>MTK智能拼图_320x240.vxp</code> | <img src="images/MTK%E6%99%BA%E8%83%BD%E6%8B%BC%E5%9B%BE_320x240.png" width="120" alt="MTK智能拼图_320x240"> | Captured | 200 frames, idle | 320×240, 2 colors, 76800 nonzero pixels |
| 63 | <code>MTK智能拼图_320x480.vxp</code> | <img src="images/MTK%E6%99%BA%E8%83%BD%E6%8B%BC%E5%9B%BE_320x480.png" width="120" alt="MTK智能拼图_320x480"> | Captured | 200 frames, idle | 320×480, 2 colors, 153600 nonzero pixels |
| 64 | <code>MTK机器人下楼.vxp</code> | <img src="images/MTK%E6%9C%BA%E5%99%A8%E4%BA%BA%E4%B8%8B%E6%A5%BC.png" width="120" alt="MTK机器人下楼"> | Captured | 200 frames, idle | 240×320, 104 colors, 37257 nonzero pixels |
| 65 | <code>MTK魔法寿司_240320.vxp</code> | <img src="images/MTK%E9%AD%94%E6%B3%95%E5%AF%BF%E5%8F%B8_240320.png" width="120" alt="MTK魔法寿司_240320"> | Memory fault | 200 frames, idle | 0x40000000. 240×320, 2 colors, 537 nonzero pixels |
| 66 | <code>MTK魔法寿司_240400.vxp</code> | <img src="images/MTK%E9%AD%94%E6%B3%95%E5%AF%BF%E5%8F%B8_240400.png" width="120" alt="MTK魔法寿司_240400"> | Memory fault | 200 frames, idle | 0x40000000. 240×320, 2 colors, 537 nonzero pixels |
| 67 | <code>MTK魔法寿司_320240.vxp</code> | <img src="images/MTK%E9%AD%94%E6%B3%95%E5%AF%BF%E5%8F%B8_320240.png" width="120" alt="MTK魔法寿司_320240"> | Memory fault | 200 frames, idle | 0x40000000. 240×320, 2 colors, 537 nonzero pixels |
| 68 | <code>MTK魔法寿司_320480.vxp</code> | <img src="images/MTK%E9%AD%94%E6%B3%95%E5%AF%BF%E5%8F%B8_320480.png" width="120" alt="MTK魔法寿司_320480"> | Memory fault | 200 frames, idle | 0x40000000. 240×320, 2 colors, 537 nonzero pixels |
| 69 | <code>MTK魔法ikun_240320.vxp</code> | <img src="images/MTK%E9%AD%94%E6%B3%95ikun_240320.png" width="120" alt="MTK魔法ikun_240320"> | Memory fault | 200 frames, idle | 0x40000000. 240×320, 2 colors, 537 nonzero pixels |
| 70 | <code>MTK熊猫.vxp</code> | <img src="images/MTK%E7%86%8A%E7%8C%AB.png" width="120" alt="MTK熊猫"> | Captured | 200 frames, idle | 240×320, 224 colors, 38720 nonzero pixels |
| 71 | <code>MTK幽浮入侵.vxp</code> | <img src="images/MTK%E5%B9%BD%E6%B5%AE%E5%85%A5%E4%BE%B5.png" width="120" alt="MTK幽浮入侵"> | Captured | 200 frames, idle | 240×320, 22 colors, 36432 nonzero pixels |
| 72 | <code>NesGo_1MB_21.5.2508.vxp</code> | <img src="images/NesGo_1MB_21.5.2508.png" width="120" alt="NesGo_1MB_21.5.2508"> | File picker | 200 frames, idle | Select an external NES ROM from guest storage. Cartridge output was verified separately at 320×240 with a test ROM. 240×320, 2 colors, 76800 nonzero pixels |
| 73 | <code>NesGo_2MB_21.5.2508.vxp</code> | <img src="images/NesGo_2MB_21.5.2508.png" width="120" alt="NesGo_2MB_21.5.2508"> | File picker | 200 frames, idle | Select an external NES ROM from guest storage. Cartridge output was verified separately at 320×240 with a test ROM. 240×320, 2 colors, 76800 nonzero pixels |
| 74 | <code>幸福滚蛋_128x160_CHEN.vxp</code> | <img src="images/%E5%B9%B8%E7%A6%8F%E6%BB%9A%E8%9B%8B_128x160_CHEN.png" width="120" alt="幸福滚蛋_128x160_CHEN"> | Captured | 200 frames, idle | 128×160, 255 colors, 20480 nonzero pixels |
| 75 | <code>埃及密码_176X220_CHEN.vxp</code> | <img src="images/%E5%9F%83%E5%8F%8A%E5%AF%86%E7%A0%81_176X220_CHEN.png" width="120" alt="埃及密码_176X220_CHEN"> | Captured | 200 frames, six keys | 176×220, 180 colors, 38695 nonzero pixels |
| 76 | <code>皇牌实战_176X220_CHEN.vxp</code> | <img src="images/%E7%9A%87%E7%89%8C%E5%AE%9E%E6%88%98_176X220_CHEN.png" width="120" alt="皇牌实战_176X220_CHEN"> | Captured | 200 frames, idle | 176×220, 261 colors, 38720 nonzero pixels |
| 77 | <code>黄金矿工_176X220_CHEN.vxp</code> | <img src="images/%E9%BB%84%E9%87%91%E7%9F%BF%E5%B7%A5_176X220_CHEN.png" width="120" alt="黄金矿工_176X220_CHEN"> | Captured | 200 frames, six keys | 176×220, 159 colors, 38168 nonzero pixels |
| 78 | <code>美女老虎机_176X220_CHEN.vxp</code> | <img src="images/%E7%BE%8E%E5%A5%B3%E8%80%81%E8%99%8E%E6%9C%BA_176X220_CHEN.png" width="120" alt="美女老虎机_176X220_CHEN"> | Captured | 200 frames, idle | 176×220, 494 colors, 38409 nonzero pixels |
| 79 | <code>跑酷时代_176X220_CHEN.vxp</code> | <img src="images/%E8%B7%91%E9%85%B7%E6%97%B6%E4%BB%A3_176X220_CHEN.png" width="120" alt="跑酷时代_176X220_CHEN"> | Captured | 200 frames, keys and taps | 176×220, 4 colors, 31108 nonzero pixels |
| 80 | <code>幸福滚蛋_176X220_CHEN.vxp</code> | <img src="images/%E5%B9%B8%E7%A6%8F%E6%BB%9A%E8%9B%8B_176X220_CHEN.png" width="120" alt="幸福滚蛋_176X220_CHEN"> | Captured | 200 frames, idle | 176×220, 141 colors, 38720 nonzero pixels |
| 81 | <code>保龄球_240X320_SC.vxp</code> | <img src="images/%E4%BF%9D%E9%BE%84%E7%90%83_240X320_SC.png" width="120" alt="保龄球_240X320_SC"> | Captured | 200 frames, six keys | 240×320, 493 colors, 74571 nonzero pixels |
| 82 | <code>暴力摩托_240X320_SC.vxp</code> | <img src="images/%E6%9A%B4%E5%8A%9B%E6%91%A9%E6%89%98_240X320_SC.png" width="120" alt="暴力摩托_240X320_SC"> | Captured | 200 frames, six keys | 240×320, 70 colors, 24562 nonzero pixels |
| 83 | <code>平衡滚球_240X320_SC.vxp</code> | <img src="images/%E5%B9%B3%E8%A1%A1%E6%BB%9A%E7%90%83_240X320_SC.png" width="120" alt="平衡滚球_240X320_SC"> | Captured | 200 frames, six keys | 240×320, 290 colors, 76700 nonzero pixels |
| 84 | <code>pgy_240X320.vxp</code> | <img src="images/pgy_240X320.png" width="120" alt="pgy_240X320"> | Captured | 200 frames, idle | 240×320, 730 colors, 76120 nonzero pixels |
| 85 | <code>版幻剑书吧.vxp</code> | <img src="images/%E7%89%88%E5%B9%BB%E5%89%91%E4%B9%A6%E5%90%A7.png" width="120" alt="版幻剑书吧"> | Captured | 200 frames, six keys | 240×320, 84 colors, 76800 nonzero pixels |
| 86 | <code>变形金刚.vxp</code> | <img src="images/%E5%8F%98%E5%BD%A2%E9%87%91%E5%88%9A.png" width="120" alt="变形金刚"> | Captured | 200 frames, six keys | 240×320, 115 colors, 32540 nonzero pixels |
| 87 | <code>缤纷乐园.vxp</code> | <img src="images/%E7%BC%A4%E7%BA%B7%E4%B9%90%E5%9B%AD.png" width="120" alt="缤纷乐园"> | Captured | 200 frames, six keys | 240×320, 258 colors, 76721 nonzero pixels |
| 88 | <code>冰泓狂魔天骄侠女..vxp</code> | <img src="images/%E5%86%B0%E6%B3%93%E7%8B%82%E9%AD%94%E5%A4%A9%E9%AA%84%E4%BE%A0%E5%A5%B3.png" width="120" alt="冰泓狂魔天骄侠女."> | Captured | 200 frames, six keys | 240×320, 364 colors, 73377 nonzero pixels |
| 89 | <code>彩视界买彩票.vxp</code> | <img src="images/%E5%BD%A9%E8%A7%86%E7%95%8C%E4%B9%B0%E5%BD%A9%E7%A5%A8.png" width="120" alt="彩视界买彩票"> | Startup screen | 200 frames, idle | Waiting for lottery data. 240×320, 67 colors, 76800 nonzero pixels |
| 90 | <code>超级斗地主-明星模仿秀_v112.vxp</code> | <img src="images/%E8%B6%85%E7%BA%A7%E6%96%97%E5%9C%B0%E4%B8%BB-%E6%98%8E%E6%98%9F%E6%A8%A1%E4%BB%BF%E7%A7%80_v112.png" width="120" alt="超级斗地主-明星模仿秀_v112"> | Captured | 200 frames, idle | 240×320, 47 colors, 5924 nonzero pixels |
| 91 | <code>超级连连看.vxp</code> | <img src="images/%E8%B6%85%E7%BA%A7%E8%BF%9E%E8%BF%9E%E7%9C%8B.png" width="120" alt="超级连连看"> | Captured | 200 frames, idle | 240×320, 397 colors, 76800 nonzero pixels |
| 92 | <code>成都分乐疯狂台球_v002.vxp</code> | <img src="images/%E6%88%90%E9%83%BD%E5%88%86%E4%B9%90%E7%96%AF%E7%8B%82%E5%8F%B0%E7%90%83_v002.png" width="120" alt="成都分乐疯狂台球_v002"> | Captured | 200 frames, idle | 240×320, 1168 colors, 75560 nonzero pixels |
| 93 | <code>成都分乐王牌坦克_003.vxp</code> | <img src="images/%E6%88%90%E9%83%BD%E5%88%86%E4%B9%90%E7%8E%8B%E7%89%8C%E5%9D%A6%E5%85%8B_003.png" width="120" alt="成都分乐王牌坦克_003"> | Captured | 200 frames, six keys | 240×320, 353 colors, 72533 nonzero pixels |
| 94 | <code>城市英雄.vxp</code> | <img src="images/%E5%9F%8E%E5%B8%82%E8%8B%B1%E9%9B%84.png" width="120" alt="城市英雄"> | Captured | 200 frames, six keys | 240×320, 297 colors, 75821 nonzero pixels |
| 95 | <code>宠物宝宝养成.vxp</code> | <img src="images/%E5%AE%A0%E7%89%A9%E5%AE%9D%E5%AE%9D%E5%85%BB%E6%88%90.png" width="120" alt="宠物宝宝养成"> | Captured | 200 frames, six keys | 240×320, 153 colors, 76372 nonzero pixels |
| 96 | <code>磁力球.vxp</code> | <img src="images/%E7%A3%81%E5%8A%9B%E7%90%83.png" width="120" alt="磁力球"> | Captured | 200 frames, idle | 240×320, 120 colors, 75257 nonzero pixels |
| 97 | <code>磁力球２.vxp</code> | <img src="images/%E7%A3%81%E5%8A%9B%E7%90%83%EF%BC%92.png" width="120" alt="磁力球２"> | Captured | 200 frames, idle | 240×320, 136 colors, 72135 nonzero pixels |
| 98 | <code>搓衣服.vxp</code> | <img src="images/%E6%90%93%E8%A1%A3%E6%9C%8D.png" width="120" alt="搓衣服"> | Captured | 200 frames, six keys | 240×320, 2 colors, 3503 nonzero pixels |
| 99 | <code>邓丽君卡拉ok正版.vxp</code> | <img src="images/%E9%82%93%E4%B8%BD%E5%90%9B%E5%8D%A1%E6%8B%89ok%E6%AD%A3%E7%89%88.png" width="120" alt="邓丽君卡拉ok正版"> | Captured | 200 frames, six keys | 240×320, 67 colors, 76800 nonzero pixels |
| 100 | <code>钉子户大战拆迁队_v002.vxp</code> | <img src="images/%E9%92%89%E5%AD%90%E6%88%B7%E5%A4%A7%E6%88%98%E6%8B%86%E8%BF%81%E9%98%9F_v002.png" width="120" alt="钉子户大战拆迁队_v002"> | Captured | 200 frames, six keys | 240×320, 25 colors, 76800 nonzero pixels |
| 101 | <code>疯狂保龄球.vxp</code> | <img src="images/%E7%96%AF%E7%8B%82%E4%BF%9D%E9%BE%84%E7%90%83.png" width="120" alt="疯狂保龄球"> | Captured | 200 frames, six keys | 240×320, 4 colors, 76800 nonzero pixels |
| 102 | <code>广东麻将.vxp</code> | <img src="images/%E5%B9%BF%E4%B8%9C%E9%BA%BB%E5%B0%86.png" width="120" alt="广东麻将"> | Captured | 200 frames, idle | 240×320, 261 colors, 76593 nonzero pixels |
| 103 | <code>机甲风暴.vxp</code> | <img src="images/%E6%9C%BA%E7%94%B2%E9%A3%8E%E6%9A%B4.png" width="120" alt="机甲风暴"> | Captured | 200 frames, idle | 240×320, 5 colors, 1997 nonzero pixels |
| 104 | <code>劲舞坛之梁静茹.vxp</code> | <img src="images/%E5%8A%B2%E8%88%9E%E5%9D%9B%E4%B9%8B%E6%A2%81%E9%9D%99%E8%8C%B9.png" width="120" alt="劲舞坛之梁静茹"> | Captured | 400 frames, six keys | 240×320, 135 colors, 76593 nonzero pixels |
| 105 | <code>劲舞坛之五月天.vxp</code> | <img src="images/%E5%8A%B2%E8%88%9E%E5%9D%9B%E4%B9%8B%E4%BA%94%E6%9C%88%E5%A4%A9.png" width="120" alt="劲舞坛之五月天"> | Captured | 200 frames, six keys | 240×320, 146 colors, 37809 nonzero pixels |
| 106 | <code>绝密飞行.vxp</code> | <img src="images/%E7%BB%9D%E5%AF%86%E9%A3%9E%E8%A1%8C.png" width="120" alt="绝密飞行"> | Captured | 200 frames, six keys | 240×320, 88 colors, 44226 nonzero pixels |
| 107 | <code>绝色宝贝.vxp</code> | <img src="images/%E7%BB%9D%E8%89%B2%E5%AE%9D%E8%B4%9D.png" width="120" alt="绝色宝贝"> | Captured | 200 frames, keys and taps | 240×320, 2849 colors, 70630 nonzero pixels |
| 108 | <code>抗日集结号.vxp</code> | <img src="images/%E6%8A%97%E6%97%A5%E9%9B%86%E7%BB%93%E5%8F%B7.png" width="120" alt="抗日集结号"> | Captured | 200 frames, six keys | 240×320, 27 colors, 30000 nonzero pixels |
| 109 | <code>口袋怪兽.vxp</code> | <img src="images/%E5%8F%A3%E8%A2%8B%E6%80%AA%E5%85%BD.png" width="120" alt="口袋怪兽"> | Captured | 200 frames, idle | 240×320, 4 colors, 1357 nonzero pixels |
| 110 | <code>口袋灵兽.vxp</code> | <img src="images/%E5%8F%A3%E8%A2%8B%E7%81%B5%E5%85%BD.png" width="120" alt="口袋灵兽"> | Captured | 200 frames, idle | 240×320, 4 colors, 1357 nonzero pixels |
| 111 | <code>灵隐禅寺.vxp</code> | <img src="images/%E7%81%B5%E9%9A%90%E7%A6%85%E5%AF%BA.png" width="120" alt="灵隐禅寺"> | Captured | 200 frames, keys and taps | 240×320, 97 colors, 76788 nonzero pixels |
| 112 | <code>凌空气球.vxp</code> | <img src="images/%E5%87%8C%E7%A9%BA%E6%B0%94%E7%90%83.png" width="120" alt="凌空气球"> | Captured | 200 frames, idle | 240×320, 2 colors, 126 nonzero pixels |
| 113 | <code>蚂蚁阅读.vxp</code> | <img src="images/%E8%9A%82%E8%9A%81%E9%98%85%E8%AF%BB.png" width="120" alt="蚂蚁阅读"> | Captured | 200 frames, keys and taps | 240×320, 333 colors, 76678 nonzero pixels |
| 114 | <code>冒险岛2.vxp</code> | <img src="images/%E5%86%92%E9%99%A9%E5%B2%9B2.png" width="120" alt="冒险岛2"> | Captured | 200 frames, six keys | 240×320, 90 colors, 22062 nonzero pixels |
| 115 | <code>美少女炫彩方块.vxp</code> | <img src="images/%E7%BE%8E%E5%B0%91%E5%A5%B3%E7%82%AB%E5%BD%A9%E6%96%B9%E5%9D%97.png" width="120" alt="美少女炫彩方块"> | Captured | 200 frames, six keys | 240×320, 83 colors, 74457 nonzero pixels |
| 116 | <code>明星斗地主.vxp</code> | <img src="images/%E6%98%8E%E6%98%9F%E6%96%97%E5%9C%B0%E4%B8%BB.png" width="120" alt="明星斗地主"> | Captured | 200 frames, six keys | 240×320, 72 colors, 74816 nonzero pixels |
| 117 | <code>魔兽炮塔战役.vxp</code> | <img src="images/%E9%AD%94%E5%85%BD%E7%82%AE%E5%A1%94%E6%88%98%E5%BD%B9.png" width="120" alt="魔兽炮塔战役"> | Captured | 200 frames, six keys | 240×320, 257 colors, 73216 nonzero pixels |
| 118 | <code>魔塔之王者归来.vxp</code> | <img src="images/%E9%AD%94%E5%A1%94%E4%B9%8B%E7%8E%8B%E8%80%85%E5%BD%92%E6%9D%A5.png" width="120" alt="魔塔之王者归来"> | Captured | 200 frames, six keys | 240×320, 114 colors, 75692 nonzero pixels |
| 119 | <code>女优棋牌室.vxp</code> | <img src="images/%E5%A5%B3%E4%BC%98%E6%A3%8B%E7%89%8C%E5%AE%A4.png" width="120" alt="女优棋牌室"> | Captured | 200 frames, keys and taps | 240×320, 111 colors, 76800 nonzero pixels |
| 120 | <code>排野战.vxp</code> | <img src="images/%E6%8E%92%E9%87%8E%E6%88%98.png" width="120" alt="排野战"> | Captured | 200 frames, six keys | 240×320, 123 colors, 76551 nonzero pixels |
| 121 | <code>泡妞魔术.vxp</code> | <img src="images/%E6%B3%A1%E5%A6%9E%E9%AD%94%E6%9C%AF.png" width="120" alt="泡妞魔术"> | Captured | 200 frames, idle | 240×320, 391 colors, 72438 nonzero pixels |
| 122 | <code>企鹅也发烧.vxp</code> | <img src="images/%E4%BC%81%E9%B9%85%E4%B9%9F%E5%8F%91%E7%83%A7.png" width="120" alt="企鹅也发烧"> | Captured | 200 frames, idle | 240×320, 72 colors, 76800 nonzero pixels |
| 123 | <code>气泡历险记.vxp</code> | <img src="images/%E6%B0%94%E6%B3%A1%E5%8E%86%E9%99%A9%E8%AE%B0.png" width="120" alt="气泡历险记"> | Captured | 200 frames, idle | 240×320, 224 colors, 76800 nonzero pixels |
| 124 | <code>拳皇2010.vxp</code> | <img src="images/%E6%8B%B3%E7%9A%872010.png" width="120" alt="拳皇2010"> | Captured | 200 frames, six keys | 240×320, 49 colors, 37757 nonzero pixels |
| 125 | <code>热血江湖天玄录.vxp</code> | <img src="images/%E7%83%AD%E8%A1%80%E6%B1%9F%E6%B9%96%E5%A4%A9%E7%8E%84%E5%BD%95.png" width="120" alt="热血江湖天玄录"> | Captured | 200 frames, keys and taps | 240×320, 190 colors, 75199 nonzero pixels |
| 126 | <code>瑞昌星月暗黑魔兽-V006.vxp</code> | <img src="images/%E7%91%9E%E6%98%8C%E6%98%9F%E6%9C%88%E6%9A%97%E9%BB%91%E9%AD%94%E5%85%BD-V006.png" width="120" alt="瑞昌星月暗黑魔兽-V006"> | Startup prompt | 200 frames, idle | Low-contrast sound prompt. 240×320, 2 colors, 389 nonzero pixels |
| 127 | <code>三国关羽传_v1.01.vxp</code> | <img src="images/%E4%B8%89%E5%9B%BD%E5%85%B3%E7%BE%BD%E4%BC%A0_v1.01.png" width="120" alt="三国关羽传_v1.01"> | Captured | 200 frames, six keys | 240×320, 10 colors, 74864 nonzero pixels |
| 128 | <code>三国美女斗地主-240320-V007.vxp</code> | <img src="images/%E4%B8%89%E5%9B%BD%E7%BE%8E%E5%A5%B3%E6%96%97%E5%9C%B0%E4%B8%BB-240320-V007.png" width="120" alt="三国美女斗地主-240320-V007"> | Captured | 200 frames, idle | 240×320, 2 colors, 503 nonzero pixels |
| 129 | <code>三国美女斗地主-240400-V003.vxp</code> | <img src="images/%E4%B8%89%E5%9B%BD%E7%BE%8E%E5%A5%B3%E6%96%97%E5%9C%B0%E4%B8%BB-240400-V003.png" width="120" alt="三国美女斗地主-240400-V003"> | Captured | 200 frames, six keys | 240×320, 61 colors, 67510 nonzero pixels |
| 130 | <code>三国争霸_v106.vxp</code> | <img src="images/%E4%B8%89%E5%9B%BD%E4%BA%89%E9%9C%B8_v106.png" width="120" alt="三国争霸_v106"> | Captured | 600 frames, extended keys and taps | 240×320, 74 colors, 73283 nonzero pixels |
| 131 | <code>鲨游梦幻西游.vxp</code> | <img src="images/%E9%B2%A8%E6%B8%B8%E6%A2%A6%E5%B9%BB%E8%A5%BF%E6%B8%B8.png" width="120" alt="鲨游梦幻西游"> | Captured | 200 frames, six keys | 240×320, 39 colors, 76800 nonzero pixels |
| 132 | <code>上海美宁证券之星.vxp</code> | <img src="images/%E4%B8%8A%E6%B5%B7%E7%BE%8E%E5%AE%81%E8%AF%81%E5%88%B8%E4%B9%8B%E6%98%9F.png" width="120" alt="上海美宁证券之星"> | Captured | 200 frames, idle | 240×320, 11 colors, 64893 nonzero pixels |
| 133 | <code>埃及密码_240x320_CHEN.vxp</code> | <img src="images/%E5%9F%83%E5%8F%8A%E5%AF%86%E7%A0%81_240x320_CHEN.png" width="120" alt="埃及密码_240x320_CHEN"> | Captured | 200 frames, six keys | 240×320, 300 colors, 76770 nonzero pixels |
| 134 | <code>皇牌实战_240x320_CHEN.vxp</code> | <img src="images/%E7%9A%87%E7%89%8C%E5%AE%9E%E6%88%98_240x320_CHEN.png" width="120" alt="皇牌实战_240x320_CHEN"> | Captured | 200 frames, idle | 240×320, 271 colors, 76800 nonzero pixels |
| 135 | <code>黄金矿工_240x320_CHEN.vxp</code> | <img src="images/%E9%BB%84%E9%87%91%E7%9F%BF%E5%B7%A5_240x320_CHEN.png" width="120" alt="黄金矿工_240x320_CHEN"> | Captured | 200 frames, idle | 240×320, 271 colors, 76593 nonzero pixels |
| 136 | <code>极品飞车_240x320_CHEN.vxp</code> | <img src="images/%E6%9E%81%E5%93%81%E9%A3%9E%E8%BD%A6_240x320_CHEN.png" width="120" alt="极品飞车_240x320_CHEN"> | Captured | 200 frames, keys and taps | 240×320, 315 colors, 76628 nonzero pixels |
| 137 | <code>美女老虎机_240x320_CHEN.vxp</code> | <img src="images/%E7%BE%8E%E5%A5%B3%E8%80%81%E8%99%8E%E6%9C%BA_240x320_CHEN.png" width="120" alt="美女老虎机_240x320_CHEN"> | Captured | 200 frames, idle | 240×320, 217 colors, 75964 nonzero pixels |
| 138 | <code>跑酷时代_240x320_CHEN.vxp</code> | <img src="images/%E8%B7%91%E9%85%B7%E6%97%B6%E4%BB%A3_240x320_CHEN.png" width="120" alt="跑酷时代_240x320_CHEN"> | Captured | 200 frames, six keys | 240×320, 3 colors, 75709 nonzero pixels |
| 139 | <code>妄撮_240x320_CHS.vxp</code> | <img src="images/%E5%A6%84%E6%92%AE_240x320_CHS.png" width="120" alt="妄撮_240x320_CHS"> | Captured | 200 frames, idle | 240×320, 116 colors, 76800 nonzero pixels |
| 140 | <code>幸福滚蛋_240x320_CHEN.vxp</code> | <img src="images/%E5%B9%B8%E7%A6%8F%E6%BB%9A%E8%9B%8B_240x320_CHEN.png" width="120" alt="幸福滚蛋_240x320_CHEN"> | Captured | 200 frames, idle | 240×320, 263 colors, 76800 nonzero pixels |
| 141 | <code>HAPPY战争_240x320_CHEN.vxp</code> | <img src="images/HAPPY%E6%88%98%E4%BA%89_240x320_CHEN.png" width="120" alt="HAPPY战争_240x320_CHEN"> | Captured | 200 frames, idle | 240×320, 135 colors, 65915 nonzero pixels |
| 142 | <code>愤怒的小鸟_240x320_SC.vxp</code> | <img src="images/%E6%84%A4%E6%80%92%E7%9A%84%E5%B0%8F%E9%B8%9F_240x320_SC.png" width="120" alt="愤怒的小鸟_240x320_SC"> | Captured | 200 frames, idle | 240×320, 1890 colors, 75866 nonzero pixels |
| 143 | <code>扑鱼达人_240x320_SC.vxp</code> | <img src="images/%E6%89%91%E9%B1%BC%E8%BE%BE%E4%BA%BA_240x320_SC.png" width="120" alt="扑鱼达人_240x320_SC"> | Captured | 300 frames, keys and taps | 240×320, 8346 colors, 75424 nonzero pixels |
| 144 | <code>水果忍者_240x320_SC.vxp</code> | <img src="images/%E6%B0%B4%E6%9E%9C%E5%BF%8D%E8%80%85_240x320_SC.png" width="120" alt="水果忍者_240x320_SC"> | Captured | 200 frames, keys and taps | 240×320, 1508 colors, 75140 nonzero pixels |
| 145 | <code>生死时速.vxp</code> | <img src="images/%E7%94%9F%E6%AD%BB%E6%97%B6%E9%80%9F.png" width="120" alt="生死时速"> | Captured | 200 frames, six keys | 240×320, 161 colors, 63446 nonzero pixels |
| 146 | <code>胜利大逃亡.vxp</code> | <img src="images/%E8%83%9C%E5%88%A9%E5%A4%A7%E9%80%83%E4%BA%A1.png" width="120" alt="胜利大逃亡"> | Captured | 200 frames, six keys | 240×320, 141 colors, 67323 nonzero pixels |
| 147 | <code>水晶迷情.vxp</code> | <img src="images/%E6%B0%B4%E6%99%B6%E8%BF%B7%E6%83%85.png" width="120" alt="水晶迷情"> | Captured | 200 frames, idle | 240×320, 96 colors, 76800 nonzero pixels |
| 148 | <code>塔罗圣三角.vxp</code> | <img src="images/%E5%A1%94%E7%BD%97%E5%9C%A3%E4%B8%89%E8%A7%92.png" width="120" alt="塔罗圣三角"> | Captured | 200 frames, idle | 240×320, 50 colors, 6683 nonzero pixels |
| 149 | <code>贪吃蛇.vxp</code> | <img src="images/%E8%B4%AA%E5%90%83%E8%9B%87.png" width="120" alt="贪吃蛇"> | Captured | 400 frames, six keys | 240×320, 441 colors, 76742 nonzero pixels |
| 150 | <code>天地传说之沉香救母.vxp</code> | <img src="images/%E5%A4%A9%E5%9C%B0%E4%BC%A0%E8%AF%B4%E4%B9%8B%E6%B2%89%E9%A6%99%E6%95%91%E6%AF%8D.png" width="120" alt="天地传说之沉香救母"> | Captured | 200 frames, idle | 240×320, 4 colors, 1357 nonzero pixels |
| 151 | <code>跳吧跳吧-v106.vxp</code> | <img src="images/%E8%B7%B3%E5%90%A7%E8%B7%B3%E5%90%A7-v106.png" width="120" alt="跳吧跳吧-v106"> | Captured | 200 frames, six keys | 240×320, 495 colors, 75626 nonzero pixels |
| 152 | <code>蛙人行动.vxp</code> | <img src="images/%E8%9B%99%E4%BA%BA%E8%A1%8C%E5%8A%A8.png" width="120" alt="蛙人行动"> | Captured | 200 frames, keys and taps | 240×320, 69 colors, 6771 nonzero pixels |
| 153 | <code>网找茬儿.vxp</code> | <img src="images/%E7%BD%91%E6%89%BE%E8%8C%AC%E5%84%BF.png" width="120" alt="网找茬儿"> | Captured | 200 frames, idle | 240×320, 402 colors, 76800 nonzero pixels |
| 154 | <code>妄搓.vxp</code> | <img src="images/%E5%A6%84%E6%90%93.png" width="120" alt="妄搓"> | Captured | 200 frames, idle | 240×320, 550 colors, 76302 nonzero pixels |
| 155 | <code>无敌方块消.vxp</code> | <img src="images/%E6%97%A0%E6%95%8C%E6%96%B9%E5%9D%97%E6%B6%88.png" width="120" alt="无敌方块消"> | Captured | 200 frames, six keys | 240×320, 33 colors, 15254 nonzero pixels |
| 156 | <code>五月天卡拉ok正版.vxp</code> | <img src="images/%E4%BA%94%E6%9C%88%E5%A4%A9%E5%8D%A1%E6%8B%89ok%E6%AD%A3%E7%89%88.png" width="120" alt="五月天卡拉ok正版"> | Captured | 200 frames, six keys | 240×320, 261 colors, 56061 nonzero pixels |
| 157 | <code>午夜狂飙.vxp</code> | <img src="images/%E5%8D%88%E5%A4%9C%E7%8B%82%E9%A3%99.png" width="120" alt="午夜狂飙"> | Captured | 200 frames, six keys | 240×320, 67 colors, 70689 nonzero pixels |
| 158 | <code>喜羊羊与灰太狼.vxp</code> | <img src="images/%E5%96%9C%E7%BE%8A%E7%BE%8A%E4%B8%8E%E7%81%B0%E5%A4%AA%E7%8B%BC.png" width="120" alt="喜羊羊与灰太狼"> | Captured | 200 frames, six keys | 240×320, 292 colors, 41726 nonzero pixels |
| 159 | <code>掀裙子.vxp</code> | <img src="images/%E6%8E%80%E8%A3%99%E5%AD%90.png" width="120" alt="掀裙子"> | Captured | 200 frames, keys and taps | 240×320, 1049 colors, 40647 nonzero pixels |
| 160 | <code>小鸡快跑.vxp</code> | <img src="images/%E5%B0%8F%E9%B8%A1%E5%BF%AB%E8%B7%91.png" width="120" alt="小鸡快跑"> | Captured | 200 frames, idle | 240×320, 9 colors, 11791 nonzero pixels |
| 161 | <code>掌游开心农场.vxp</code> | <img src="images/%E6%8E%8C%E6%B8%B8%E5%BC%80%E5%BF%83%E5%86%9C%E5%9C%BA.png" width="120" alt="掌游开心农场"> | Captured | 200 frames, six keys | 240×320, 704 colors, 75238 nonzero pixels |
| 162 | <code>赵云传.vxp</code> | <img src="images/%E8%B5%B5%E4%BA%91%E4%BC%A0.png" width="120" alt="赵云传"> | Captured | 200 frames, idle | 240×320, 3 colors, 543 nonzero pixels |
| 163 | <code>真西游记.vxp</code> | <img src="images/%E7%9C%9F%E8%A5%BF%E6%B8%B8%E8%AE%B0.png" width="120" alt="真西游记"> | Captured | 200 frames, idle | 240×320, 49 colors, 5065 nonzero pixels |
| 164 | <code>正版第一滴血.vxp</code> | <img src="images/%E6%AD%A3%E7%89%88%E7%AC%AC%E4%B8%80%E6%BB%B4%E8%A1%80.png" width="120" alt="正版第一滴血"> | Captured | 200 frames, six keys | 240×320, 114 colors, 55240 nonzero pixels |
| 165 | <code>植物大战僵尸.vxp</code> | <img src="images/%E6%A4%8D%E7%89%A9%E5%A4%A7%E6%88%98%E5%83%B5%E5%B0%B8.png" width="120" alt="植物大战僵尸"> | Captured | 200 frames, six keys | 240×320, 238 colors, 49664 nonzero pixels |
| 166 | <code>植物大战僵尸2.vxp</code> | <img src="images/%E6%A4%8D%E7%89%A9%E5%A4%A7%E6%88%98%E5%83%B5%E5%B0%B82.png" width="120" alt="植物大战僵尸2"> | Captured | 200 frames, six keys | 240×320, 255 colors, 64424 nonzero pixels |
| 167 | <code>植物大战吸血鬼.vxp</code> | <img src="images/%E6%A4%8D%E7%89%A9%E5%A4%A7%E6%88%98%E5%90%B8%E8%A1%80%E9%AC%BC.png" width="120" alt="植物大战吸血鬼"> | Captured | 200 frames, idle | 240×320, 267 colors, 72265 nonzero pixels |
| 168 | <code>纸团丽人.vxp</code> | <img src="images/%E7%BA%B8%E5%9B%A2%E4%B8%BD%E4%BA%BA.png" width="120" alt="纸团丽人"> | Captured | 200 frames, six keys | 240×320, 164 colors, 76549 nonzero pixels |
| 169 | <code>CS反恐特警_v105.vxp</code> | <img src="images/CS%E5%8F%8D%E6%81%90%E7%89%B9%E8%AD%A6_v105.png" width="120" alt="CS反恐特警_v105"> | Captured | 200 frames, six keys | 240×320, 331 colors, 75264 nonzero pixels |
| 170 | <code>巴厘岛拼图 Bali Puzzle 240x320.vxp</code> | <img src="images/%E5%B7%B4%E5%8E%98%E5%B2%9B%E6%8B%BC%E5%9B%BE%20Bali%20Puzzle%20240x320.png" width="120" alt="巴厘岛拼图 Bali Puzzle 240x320"> | Captured | 200 frames, idle | 240×320, 151 colors, 76499 nonzero pixels |
| 171 | <code>宝石比赛 Jewel Match 240x320.vxp</code> | <img src="images/%E5%AE%9D%E7%9F%B3%E6%AF%94%E8%B5%9B%20Jewel%20Match%20240x320.png" width="120" alt="宝石比赛 Jewel Match 240x320"> | Captured | 200 frames, idle | 240×320, 151 colors, 76499 nonzero pixels |
| 172 | <code>比基尼海滩保龄球 触摸 Bikini Beach Bowling Touch 240x320.vxp</code> | <img src="images/%E6%AF%94%E5%9F%BA%E5%B0%BC%E6%B5%B7%E6%BB%A9%E4%BF%9D%E9%BE%84%E7%90%83%20%E8%A7%A6%E6%91%B8%20Bikini%20Beach%20Bowling%20Touch%20240x320.png" width="120" alt="比基尼海滩保龄球 触摸 Bikini Beach Bowling Touch 240x320"> | Captured | 200 frames, idle | 240×320, 2 colors, 74725 nonzero pixels |
| 173 | <code>变换机器人 Transform Robots 240x320.vxp</code> | <img src="images/%E5%8F%98%E6%8D%A2%E6%9C%BA%E5%99%A8%E4%BA%BA%20Transform%20Robots%20240x320.png" width="120" alt="变换机器人 Transform Robots 240x320"> | Captured | 200 frames, six keys | 240×320, 251 colors, 58527 nonzero pixels |
| 174 | <code>冰人热 Ice Hot People 240x320.vxp</code> | <img src="images/%E5%86%B0%E4%BA%BA%E7%83%AD%20Ice%20Hot%20People%20240x320.png" width="120" alt="冰人热 Ice Hot People 240x320"> | Captured | 200 frames, keys and taps | 240×320, 120 colors, 76701 nonzero pixels |
| 175 | <code>超级马里奥 SUPER MARIO 240x320.vxp</code> | <img src="images/%E8%B6%85%E7%BA%A7%E9%A9%AC%E9%87%8C%E5%A5%A5%20SUPER%20MARIO%20240x320.png" width="120" alt="超级马里奥 SUPER MARIO 240x320"> | Captured | 200 frames, keys and taps | 240×320, 517 colors, 76486 nonzero pixels |
| 176 | <code>超级魔法学校 Super Magic School 240x320.vxp</code> | <img src="images/%E8%B6%85%E7%BA%A7%E9%AD%94%E6%B3%95%E5%AD%A6%E6%A0%A1%20Super%20Magic%20School%20240x320.png" width="120" alt="超级魔法学校 Super Magic School 240x320"> | Captured | 200 frames, keys and taps | 240×320, 272 colors, 63880 nonzero pixels |
| 177 | <code>超人 Superman 240x320.vxp</code> | <img src="images/%E8%B6%85%E4%BA%BA%20Superman%20240x320.png" width="120" alt="超人 Superman 240x320"> | Captured | 600 frames, extended keys and taps | 240×320, 108 colors, 74772 nonzero pixels |
| 178 | <code>吹裙 Blowing Skirt.vxp</code> | <img src="images/%E5%90%B9%E8%A3%99%20Blowing%20Skirt.png" width="120" alt="吹裙 Blowing Skirt"> | Captured | 200 frames, idle | 240×320, 353 colors, 76787 nonzero pixels |
| 179 | <code>锤击鼹鼠 Hamering Mole 240x320.vxp</code> | <img src="images/%E9%94%A4%E5%87%BB%E9%BC%B9%E9%BC%A0%20Hamering%20Mole%20240x320.png" width="120" alt="锤击鼹鼠 Hamering Mole 240x320"> | Captured | 200 frames, idle | 240×320, 11 colors, 76348 nonzero pixels |
| 180 | <code>刺客信条 Assassin Creed 3 ( 完整版和免费版 ).vxp</code> | <img src="images/%E5%88%BA%E5%AE%A2%E4%BF%A1%E6%9D%A1%20Assassin%20Creed%203%20%28%20%E5%AE%8C%E6%95%B4%E7%89%88%E5%92%8C%E5%85%8D%E8%B4%B9%E7%89%88%20%29.png" width="120" alt="刺客信条 Assassin Creed 3 ( 完整版和免费版 )"> | Captured | 200 frames, six keys | 240×320, 12 colors, 2606 nonzero pixels |
| 181 | <code>大闹天宫 The Monky King 240x320.vxp</code> | <img src="images/%E5%A4%A7%E9%97%B9%E5%A4%A9%E5%AE%AB%20The%20Monky%20King%20240x320.png" width="120" alt="大闹天宫 The Monky King 240x320"> | Captured | 200 frames, idle | 240×320, 44 colors, 76800 nonzero pixels |
| 182 | <code>岛屿冒险 Island Adventure 240x320.vxp</code> | <img src="images/%E5%B2%9B%E5%B1%BF%E5%86%92%E9%99%A9%20Island%20Adventure%20240x320.png" width="120" alt="岛屿冒险 Island Adventure 240x320"> | Captured | 200 frames, idle | 240×320, 9 colors, 1324 nonzero pixels |
| 183 | <code>第二次世界大战 World War II 240x320.vxp</code> | <img src="images/%E7%AC%AC%E4%BA%8C%E6%AC%A1%E4%B8%96%E7%95%8C%E5%A4%A7%E6%88%98%20World%20War%20II%20240x320.png" width="120" alt="第二次世界大战 World War II 240x320"> | Captured | 200 frames, six keys | 240×320, 162 colors, 76800 nonzero pixels |
| 184 | <code>钓鱼大师 Fishing Master 240x320.vxp</code> | <img src="images/%E9%92%93%E9%B1%BC%E5%A4%A7%E5%B8%88%20Fishing%20Master%20240x320.png" width="120" alt="钓鱼大师 Fishing Master 240x320"> | Captured | 200 frames, six keys | 240×320, 1049 colors, 76493 nonzero pixels |
| 185 | <code>断块断路器 Block Breaker 3 Unlimited TS 240x320.vxp</code> | <img src="images/%E6%96%AD%E5%9D%97%E6%96%AD%E8%B7%AF%E5%99%A8%20Block%20Breaker%203%20Unlimited%20TS%20240x320.png" width="120" alt="断块断路器 Block Breaker 3 Unlimited TS 240x320"> | Captured | 200 frames, idle | 240×320, 13 colors, 76602 nonzero pixels |
| 186 | <code>断块断路器 Block Breaker 3.vxp</code> | <img src="images/%E6%96%AD%E5%9D%97%E6%96%AD%E8%B7%AF%E5%99%A8%20Block%20Breaker%203.png" width="120" alt="断块断路器 Block Breaker 3"> | Captured | 200 frames, idle | 240×320, 14 colors, 76596 nonzero pixels |
| 187 | <code>饿鸟 HungryBird 240x320.vxp</code> | <img src="images/%E9%A5%BF%E9%B8%9F%20HungryBird%20240x320.png" width="120" alt="饿鸟 HungryBird 240x320"> | Captured | 200 frames, idle | 240×320, 61 colors, 26488 nonzero pixels |
| 188 | <code>鳄鱼吃 Crocodile Eat Eat 240x320.vxp</code> | <img src="images/%E9%B3%84%E9%B1%BC%E5%90%83%20Crocodile%20Eat%20Eat%20240x320.png" width="120" alt="鳄鱼吃 Crocodile Eat Eat 240x320"> | Memory fault | 200 frames, idle | 0x00000004. 240×320, 3 colors, 76800 nonzero pixels |
| 189 | <code>飞人 Flyman 240x320.vxp</code> | <img src="images/%E9%A3%9E%E4%BA%BA%20Flyman%20240x320.png" width="120" alt="飞人 Flyman 240x320"> | Captured | 200 frames, keys and taps | 240×320, 457 colors, 11355 nonzero pixels |
| 190 | <code>复仇者 Avengers 240x320.vxp</code> | <img src="images/%E5%A4%8D%E4%BB%87%E8%80%85%20Avengers%20240x320.png" width="120" alt="复仇者 Avengers 240x320"> | Captured | 400 frames, six keys | 240×320, 22 colors, 3726 nonzero pixels |
| 191 | <code>复仇者 TheAvengers 320x480.vxp</code> | <img src="images/%E5%A4%8D%E4%BB%87%E8%80%85%20TheAvengers%20320x480.png" width="120" alt="复仇者 TheAvengers 320x480"> | Network timeout | 4500 frames, idle | The guest reports a connection timeout during startup. 320×480, 2 colors, 153600 nonzero pixels |
| 192 | <code>搞笑泡泡 Funny Bubble 240x320.vxp</code> | <img src="images/%E6%90%9E%E7%AC%91%E6%B3%A1%E6%B3%A1%20Funny%20Bubble%20240x320.png" width="120" alt="搞笑泡泡 Funny Bubble 240x320"> | Captured | 200 frames, six keys | 240×320, 682 colors, 76469 nonzero pixels |
| 193 | <code>公主墙 Princess Wall 320x480.vxp</code> | <img src="images/%E5%85%AC%E4%B8%BB%E5%A2%99%20Princess%20Wall%20320x480.png" width="120" alt="公主墙 Princess Wall 320x480"> | Captured | 200 frames, six keys | 320×480, 340 colors, 152184 nonzero pixels |
| 194 | <code>古里 Goolie 240x320.vxp</code> | <img src="images/%E5%8F%A4%E9%87%8C%20Goolie%20240x320.png" width="120" alt="古里 Goolie 240x320"> | Captured | 200 frames, six keys | 240×320, 36 colors, 76800 nonzero pixels |
| 195 | <code>怪兽消除 MONSTER MATCH 240x320.vxp</code> | <img src="images/%E6%80%AA%E5%85%BD%E6%B6%88%E9%99%A4%20MONSTER%20MATCH%20240x320.png" width="120" alt="怪兽消除 MONSTER MATCH 240x320"> | Captured | 200 frames, idle | 240×320, 151 colors, 76499 nonzero pixels |
| 196 | <code>国王战斗 King combat III 240x320.vxp</code> | <img src="images/%E5%9B%BD%E7%8E%8B%E6%88%98%E6%96%97%20King%20combat%20III%20240x320.png" width="120" alt="国王战斗 King combat III 240x320"> | Captured | 200 frames, idle | 240×320, 271 colors, 76800 nonzero pixels |
| 197 | <code>孩子Abc KidsAbc 240x320.vxp</code> | <img src="images/%E5%AD%A9%E5%AD%90Abc%20KidsAbc%20240x320.png" width="120" alt="孩子Abc KidsAbc 240x320"> | Captured | 200 frames, idle | 240×320, 6703 colors, 76790 nonzero pixels |
| 198 | <code>滑板 Skateboard.vxp</code> | <img src="images/%E6%BB%91%E6%9D%BF%20Skateboard.png" width="120" alt="滑板 Skateboard"> | Captured | 200 frames, idle | 240×320, 66 colors, 45299 nonzero pixels |
| 199 | <code>欢乐园 Fun Park CN 240x320.vxp</code> | <img src="images/%E6%AC%A2%E4%B9%90%E5%9B%AD%20Fun%20Park%20CN%20240x320.png" width="120" alt="欢乐园 Fun Park CN 240x320"> | Captured | 200 frames, six keys | 240×320, 258 colors, 76721 nonzero pixels |
| 200 | <code>极品飞车 Dipankar Roy - Need for speed.vxp</code> | <img src="images/%E6%9E%81%E5%93%81%E9%A3%9E%E8%BD%A6%20Dipankar%20Roy%20-%20Need%20for%20speed.png" width="120" alt="极品飞车 Dipankar Roy - Need for speed"> | Captured | 200 frames, keys and taps | 240×320, 315 colors, 76628 nonzero pixels |
| 201 | <code>极品飞车 Need For Speed 240x320.vxp</code> | <img src="images/%E6%9E%81%E5%93%81%E9%A3%9E%E8%BD%A6%20Need%20For%20Speed%20240x320.png" width="120" alt="极品飞车 Need For Speed 240x320"> | Captured | 200 frames, keys and taps | 240×320, 315 colors, 76628 nonzero pixels |
| 202 | <code>极速惊魂 Runaway Car 240x320.vxp</code> | <img src="images/%E6%9E%81%E9%80%9F%E6%83%8A%E9%AD%82%20Runaway%20Car%20240x320.png" width="120" alt="极速惊魂 Runaway Car 240x320"> | Captured | 200 frames, six keys | 240×320, 171 colors, 22106 nonzero pixels |
| 203 | <code>极限摩托车手 Moto Race 320x480.vxp</code> | <img src="images/%E6%9E%81%E9%99%90%E6%91%A9%E6%89%98%E8%BD%A6%E6%89%8B%20Moto%20Race%20320x480.png" width="120" alt="极限摩托车手 Moto Race 320x480"> | Captured | 200 frames, idle | 320×480, 373 colors, 153527 nonzero pixels |
| 204 | <code>集结号 The Assembly Cn.vxp</code> | <img src="images/%E9%9B%86%E7%BB%93%E5%8F%B7%20The%20Assembly%20Cn.png" width="120" alt="集结号 The Assembly Cn"> | Captured | 200 frames, six keys | 240×320, 27 colors, 30000 nonzero pixels |
| 205 | <code>建筑拼图 Building Puzzle 240x320.vxp</code> | <img src="images/%E5%BB%BA%E7%AD%91%E6%8B%BC%E5%9B%BE%20Building%20Puzzle%20240x320.png" width="120" alt="建筑拼图 Building Puzzle 240x320"> | Captured | 200 frames, idle | 240×320, 151 colors, 76499 nonzero pixels |
| 206 | <code>江南拼图 Gangnam Puzzle 240x320.vxp</code> | <img src="images/%E6%B1%9F%E5%8D%97%E6%8B%BC%E5%9B%BE%20Gangnam%20Puzzle%20240x320.png" width="120" alt="江南拼图 Gangnam Puzzle 240x320"> | Captured | 200 frames, idle | 240×320, 151 colors, 76499 nonzero pixels |
| 207 | <code>僵尸迷城 ZOMBIE INFECTION 240x320.vxp</code> | <img src="images/%E5%83%B5%E5%B0%B8%E8%BF%B7%E5%9F%8E%20ZOMBIE%20INFECTION%20240x320.png" width="120" alt="僵尸迷城 ZOMBIE INFECTION 240x320"> | Captured | 200 frames, idle | 240×320, 2 colors, 300 nonzero pixels |
| 208 | <code>僵尸vs植物 Zombies Vs. Plants 240x320.vxp</code> | <img src="images/%E5%83%B5%E5%B0%B8vs%E6%A4%8D%E7%89%A9%20Zombies%20Vs.%20Plants%20240x320.png" width="120" alt="僵尸vs植物 Zombies Vs. Plants 240x320"> | Captured | 200 frames, idle | 240×320, 2 colors, 312 nonzero pixels |
| 209 | <code>金奈快车 CHENNAI EXPRESS 240x320.vxp</code> | <img src="images/%E9%87%91%E5%A5%88%E5%BF%AB%E8%BD%A6%20CHENNAI%20EXPRESS%20240x320.png" width="120" alt="金奈快车 CHENNAI EXPRESS 240x320"> | Captured | 200 frames, idle | 240×320, 114 colors, 76565 nonzero pixels |
| 210 | <code>金属SLU METAL SLUG 240x320.vxp</code> | <img src="images/%E9%87%91%E5%B1%9ESLU%20METAL%20SLUG%20240x320.png" width="120" alt="金属SLU METAL SLUG 240x320"> | Captured | 200 frames, idle | 240×320, 4 colors, 872 nonzero pixels |
| 211 | <code>经典老虎机 Classic Slot.vxp</code> | <img src="images/%E7%BB%8F%E5%85%B8%E8%80%81%E8%99%8E%E6%9C%BA%20Classic%20Slot.png" width="120" alt="经典老虎机 Classic Slot"> | Captured | 200 frames, idle | 240×320, 155 colors, 76780 nonzero pixels |
| 212 | <code>卡特赛车 Cut The Rope.vxp</code> | <img src="images/%E5%8D%A1%E7%89%B9%E8%B5%9B%E8%BD%A6%20Cut%20The%20Rope.png" width="120" alt="卡特赛车 Cut The Rope"> | Captured | 200 frames, idle | 240×320, 7 colors, 37440 nonzero pixels |
| 213 | <code>开心农场 Happy Farm CN 240x320.vxp</code> | <img src="images/%E5%BC%80%E5%BF%83%E5%86%9C%E5%9C%BA%20Happy%20Farm%20CN%20240x320.png" width="120" alt="开心农场 Happy Farm CN 240x320"> | Captured | 200 frames, keys and taps | 240×320, 869 colors, 75243 nonzero pixels |
| 214 | <code>快乐的蛋 Happy Egg 240x320.vxp</code> | <img src="images/%E5%BF%AB%E4%B9%90%E7%9A%84%E8%9B%8B%20Happy%20Egg%20240x320.png" width="120" alt="快乐的蛋 Happy Egg 240x320"> | Captured | 200 frames, idle | 240×320, 263 colors, 76800 nonzero pixels |
| 215 | <code>快乐的蛋 HappyEgg QVGA 600K CHEN 120424.vxp</code> | <img src="images/%E5%BF%AB%E4%B9%90%E7%9A%84%E8%9B%8B%20HappyEgg%20QVGA%20600K%20CHEN%20120424.png" width="120" alt="快乐的蛋 HappyEgg QVGA 600K CHEN 120424"> | Captured | 200 frames, idle | 240×320, 263 colors, 76800 nonzero pixels |
| 216 | <code>快乐战争 HappyWar MT6250(MONNAF) works in all vxp phone-1.vxp</code> | <img src="images/%E5%BF%AB%E4%B9%90%E6%88%98%E4%BA%89%20HappyWar%20MT6250%28MONNAF%29%20works%20in%20all%20vxp%20phone-1.png" width="120" alt="快乐战争 HappyWar MT6250(MONNAF) works in all vxp phone-1"> | Captured | 200 frames, idle | 240×320, 135 colors, 65915 nonzero pixels |
| 217 | <code>老虎机 Slot Machine.vxp</code> | <img src="images/%E8%80%81%E8%99%8E%E6%9C%BA%20Slot%20Machine.png" width="120" alt="老虎机 Slot Machine"> | Captured | 200 frames, idle | 240×320, 217 colors, 75964 nonzero pixels |
| 218 | <code>沥青6肾上腺素 Asphalt 6 Adrenaline 240x320 FullVersion.vxp</code> | <img src="images/%E6%B2%A5%E9%9D%926%E8%82%BE%E4%B8%8A%E8%85%BA%E7%B4%A0%20Asphalt%206%20Adrenaline%20240x320%20FullVersion.png" width="120" alt="沥青6肾上腺素 Asphalt 6 Adrenaline 240x320 FullVersion"> | Captured | 200 frames, idle | 240×320, 7 colors, 37440 nonzero pixels |
| 219 | <code>龙火 Dragon Fire 240x320.vxp</code> | <img src="images/%E9%BE%99%E7%81%AB%20Dragon%20Fire%20240x320.png" width="120" alt="龙火 Dragon Fire 240x320"> | Captured | 200 frames, idle | 240×320, 279 colors, 70872 nonzero pixels |
| 220 | <code>龙猎人 Dragon Hunter 240x320.vxp</code> | <img src="images/%E9%BE%99%E7%8C%8E%E4%BA%BA%20Dragon%20Hunter%20240x320.png" width="120" alt="龙猎人 Dragon Hunter 240x320"> | Captured | 200 frames, keys and taps | 240×320, 419 colors, 68384 nonzero pixels |
| 221 | <code>美莫拉 Beauty Mora.vxp</code> | <img src="images/%E7%BE%8E%E8%8E%AB%E6%8B%89%20Beauty%20Mora.png" width="120" alt="美莫拉 Beauty Mora"> | Captured | 200 frames, idle | 240×320, 11 colors, 76281 nonzero pixels |
| 222 | <code>魔兽争霸 Warcraft 240x320.vxp</code> | <img src="images/%E9%AD%94%E5%85%BD%E4%BA%89%E9%9C%B8%20Warcraft%20240x320.png" width="120" alt="魔兽争霸 Warcraft 240x320"> | Captured | 200 frames, six keys | 240×320, 109 colors, 36304 nonzero pixels |
| 223 | <code>脑力挑战 Brain Chalange 3.vxp</code> | <img src="images/%E8%84%91%E5%8A%9B%E6%8C%91%E6%88%98%20Brain%20Chalange%203.png" width="120" alt="脑力挑战 Brain Chalange 3"> | Captured | 200 frames, idle | 240×320, 17 colors, 76800 nonzero pixels |
| 224 | <code>脑力挑战 Brain Challenge 3 240x320.vxp</code> | <img src="images/%E8%84%91%E5%8A%9B%E6%8C%91%E6%88%98%20Brain%20Challenge%203%20240x320.png" width="120" alt="脑力挑战 Brain Challenge 3 240x320"> | Captured | 200 frames, idle | 240×320, 17 colors, 76800 nonzero pixels |
| 225 | <code>脑力挑战 Brain Challenge 3 320x480.vxp</code> | <img src="images/%E8%84%91%E5%8A%9B%E6%8C%91%E6%88%98%20Brain%20Challenge%203%20320x480.png" width="120" alt="脑力挑战 Brain Challenge 3 320x480"> | First test | 1560 frames, title recipe | The Daily Test reaches its Number Order challenge and responds to taps. 320×480, 7 colors, 153517 nonzero pixels |
| 226 | <code>女孩俄罗斯方块 Girl Tetris CN 240x320.vxp</code> | <img src="images/%E5%A5%B3%E5%AD%A9%E4%BF%84%E7%BD%97%E6%96%AF%E6%96%B9%E5%9D%97%20Girl%20Tetris%20CN%20240x320.png" width="120" alt="女孩俄罗斯方块 Girl Tetris CN 240x320"> | Captured | 200 frames, six keys | 240×320, 83 colors, 74457 nonzero pixels |
| 227 | <code>女孩拼图 Girl Puzzle 240x320.vxp</code> | <img src="images/%E5%A5%B3%E5%AD%A9%E6%8B%BC%E5%9B%BE%20Girl%20Puzzle%20240x320.png" width="120" alt="女孩拼图 Girl Puzzle 240x320"> | Captured | 200 frames, idle | 240×320, 151 colors, 76499 nonzero pixels |
| 228 | <code>跑酷 Parkour 240x320.vxp</code> | <img src="images/%E8%B7%91%E9%85%B7%20Parkour%20240x320.png" width="120" alt="跑酷 Parkour 240x320"> | Captured | 200 frames, six keys | 240×320, 3 colors, 75709 nonzero pixels |
| 229 | <code>泡泡疯狂街机 Bubble Frenzy Arcrade Nokia 220 225 215 222.vxp</code> | <img src="images/%E6%B3%A1%E6%B3%A1%E7%96%AF%E7%8B%82%E8%A1%97%E6%9C%BA%20Bubble%20Frenzy%20Arcrade%20Nokia%20220%20225%20215%20222.png" width="120" alt="泡泡疯狂街机 Bubble Frenzy Arcrade Nokia 220 225 215 222"> | Captured | 200 frames, keys and taps | 240×320, 327 colors, 76800 nonzero pixels |
| 230 | <code>泡泡猎人 Bubble Hunter 240x320.vxp</code> | <img src="images/%E6%B3%A1%E6%B3%A1%E7%8C%8E%E4%BA%BA%20Bubble%20Hunter%20240x320.png" width="120" alt="泡泡猎人 Bubble Hunter 240x320"> | Captured | 200 frames, six keys | 240×320, 373 colors, 75390 nonzero pixels |
| 231 | <code>汽车难题 Car Puzzle 240x320.vxp</code> | <img src="images/%E6%B1%BD%E8%BD%A6%E9%9A%BE%E9%A2%98%20Car%20Puzzle%20240x320.png" width="120" alt="汽车难题 Car Puzzle 240x320"> | Captured | 200 frames, idle | 240×320, 277 colors, 76499 nonzero pixels |
| 232 | <code>切片水果 Slice Fruit 240x320.vxp</code> | <img src="images/%E5%88%87%E7%89%87%E6%B0%B4%E6%9E%9C%20Slice%20Fruit%20240x320.png" width="120" alt="切片水果 Slice Fruit 240x320"> | Captured | 200 frames, idle | 240×320, 3 colors, 936 nonzero pixels |
| 233 | <code>青蛙终结者 Frog Terminator 240x320.vxp</code> | <img src="images/%E9%9D%92%E8%9B%99%E7%BB%88%E7%BB%93%E8%80%85%20Frog%20Terminator%20240x320.png" width="120" alt="青蛙终结者 Frog Terminator 240x320"> | Captured | 200 frames, six keys | 240×320, 1049 colors, 76688 nonzero pixels |
| 234 | <code>热血江湖天玄录 The Yulgang Tianxian Recorded 240x320.vxp</code> | <img src="images/%E7%83%AD%E8%A1%80%E6%B1%9F%E6%B9%96%E5%A4%A9%E7%8E%84%E5%BD%95%20The%20Yulgang%20Tianxian%20Recorded%20240x320.png" width="120" alt="热血江湖天玄录 The Yulgang Tianxian Recorded 240x320"> | Captured | 200 frames, keys and taps | 240×320, 190 colors, 75199 nonzero pixels |
| 235 | <code>赛车追逐 Car Race 240x320.vxp</code> | <img src="images/%E8%B5%9B%E8%BD%A6%E8%BF%BD%E9%80%90%20Car%20Race%20240x320.png" width="120" alt="赛车追逐 Car Race 240x320"> | Captured | 200 frames, six keys | 240×320, 497 colors, 76800 nonzero pixels |
| 236 | <code>三大帝国 Three Kingdoms Magestic 240x320.vxp</code> | <img src="images/%E4%B8%89%E5%A4%A7%E5%B8%9D%E5%9B%BD%20Three%20Kingdoms%20Magestic%20240x320.png" width="120" alt="三大帝国 Three Kingdoms Magestic 240x320"> | Captured | 200 frames, idle | 240×320, 3 colors, 526 nonzero pixels |
| 237 | <code>神庙逃亡 Temple Run.vxp</code> | <img src="images/%E7%A5%9E%E5%BA%99%E9%80%83%E4%BA%A1%20Temple%20Run.png" width="120" alt="神庙逃亡 Temple Run"> | Captured | 200 frames, six keys | 240×320, 3 colors, 75709 nonzero pixels |
| 238 | <code>神奇蜘蛛侠(1) The Amazing Spider-Man (1).vxp</code> | <img src="images/%E7%A5%9E%E5%A5%87%E8%9C%98%E8%9B%9B%E4%BE%A0%281%29%20The%20Amazing%20Spider-Man%20%281%29.png" width="120" alt="神奇蜘蛛侠(1) The Amazing Spider-Man (1)"> | Partial game image | 900 frames, title recipe | The trial renders the character and scene with visible background artifacts. 240×320, 38 colors, 75888 nonzero pixels |
| 239 | <code>使命召唤 Call Of Duty 240x320.vxp</code> | <img src="images/%E4%BD%BF%E5%91%BD%E5%8F%AC%E5%94%A4%20Call%20Of%20Duty%20240x320.png" width="120" alt="使命召唤 Call Of Duty 240x320"> | Memory fault | 200 frames, idle | 0x00000012. 240×320, 2 colors, 878 nonzero pixels |
| 240 | <code>撕连衣裙 Tear Dress TS.vxp</code> | <img src="images/%E6%92%95%E8%BF%9E%E8%A1%A3%E8%A3%99%20Tear%20Dress%20TS.png" width="120" alt="撕连衣裙 Tear Dress TS"> | Captured | 200 frames, idle | 240×320, 244 colors, 76800 nonzero pixels |
| 241 | <code>锁定D块俄罗斯方块 Lock D Block TETRIS 240x320.vxp</code> | <img src="images/%E9%94%81%E5%AE%9AD%E5%9D%97%E4%BF%84%E7%BD%97%E6%96%AF%E6%96%B9%E5%9D%97%20Lock%20D%20Block%20TETRIS%20240x320.png" width="120" alt="锁定D块俄罗斯方块 Lock D Block TETRIS 240x320"> | Captured | 200 frames, idle | 240×320, 3078 colors, 76800 nonzero pixels |
| 242 | <code>坦克城 Tank City 240x320.vxp</code> | <img src="images/%E5%9D%A6%E5%85%8B%E5%9F%8E%20Tank%20City%20240x320.png" width="120" alt="坦克城 Tank City 240x320"> | Captured | 200 frames, six keys | 240×320, 33 colors, 38400 nonzero pixels |
| 243 | <code>汤姆杰瑞 Tom And Jerry 240x320.vxp</code> | <img src="images/%E6%B1%A4%E5%A7%86%E6%9D%B0%E7%91%9E%20Tom%20And%20Jerry%20240x320.png" width="120" alt="汤姆杰瑞 Tom And Jerry 240x320"> | Captured | 200 frames, idle | 240×320, 4 colors, 302 nonzero pixels |
| 244 | <code>特迪闪光牌 Teddy Flashing Card Cn.vxp</code> | <img src="images/%E7%89%B9%E8%BF%AA%E9%97%AA%E5%85%89%E7%89%8C%20Teddy%20Flashing%20Card%20Cn.png" width="120" alt="特迪闪光牌 Teddy Flashing Card Cn"> | Captured | 200 frames, idle | 240×320, 4 colors, 1599 nonzero pixels |
| 245 | <code>兔侠传奇 Kung Fu Rabbit 240x320.vxp</code> | <img src="images/%E5%85%94%E4%BE%A0%E4%BC%A0%E5%A5%87%20Kung%20Fu%20Rabbit%20240x320.png" width="120" alt="兔侠传奇 Kung Fu Rabbit 240x320"> | Captured | 200 frames, idle | 240×320, 3 colors, 1021 nonzero pixels |
| 246 | <code>推石小子 Boulder Dash 240x320.vxp</code> | <img src="images/%E6%8E%A8%E7%9F%B3%E5%B0%8F%E5%AD%90%20Boulder%20Dash%20240x320.png" width="120" alt="推石小子 Boulder Dash 240x320"> | Captured | 200 frames, idle | 240×320, 4 colors, 872 nonzero pixels |
| 247 | <code>午夜水池3 Midnight Pool 3.vxp</code> | <img src="images/%E5%8D%88%E5%A4%9C%E6%B0%B4%E6%B1%A03%20Midnight%20Pool%203.png" width="120" alt="午夜水池3 Midnight Pool 3"> | Captured | 200 frames, idle | 240×320, 31 colors, 14466 nonzero pixels |
| 248 | <code>现代战争2完整版比拉尔 Modern combat 2 full version BILAL.vxp</code> | <img src="images/%E7%8E%B0%E4%BB%A3%E6%88%98%E4%BA%892%E5%AE%8C%E6%95%B4%E7%89%88%E6%AF%94%E6%8B%89%E5%B0%94%20Modern%20combat%202%20full%20version%20BILAL.png" width="120" alt="现代战争2完整版比拉尔 Modern combat 2 full version BILAL"> | Captured | 200 frames, six keys | 240×320, 12 colors, 58176 nonzero pixels |
| 249 | <code>香蕉战争 Banana War 240x320.vxp</code> | <img src="images/%E9%A6%99%E8%95%89%E6%88%98%E4%BA%89%20Banana%20War%20240x320.png" width="120" alt="香蕉战争 Banana War 240x320"> | Captured | 200 frames, idle | 240×320, 11 colors, 76348 nonzero pixels |
| 250 | <code>小大城市移动免费增值 Little Big City Mobile Freemium.vxp</code> | <img src="images/%E5%B0%8F%E5%A4%A7%E5%9F%8E%E5%B8%82%E7%A7%BB%E5%8A%A8%E5%85%8D%E8%B4%B9%E5%A2%9E%E5%80%BC%20Little%20Big%20City%20Mobile%20Freemium.png" width="120" alt="小大城市移动免费增值 Little Big City Mobile Freemium"> | Captured | 600 frames, extended keys and taps | 240×320, 189 colors, 75353 nonzero pixels |
| 251 | <code>小行星 多屏幕 Asteroids Multi-Screen.vxp</code> | <img src="images/%E5%B0%8F%E8%A1%8C%E6%98%9F%20%E5%A4%9A%E5%B1%8F%E5%B9%95%20Asteroids%20Multi-Screen.png" width="120" alt="小行星 多屏幕 Asteroids Multi-Screen"> | Captured | 200 frames, idle | 240×320, 3 colors, 2918 nonzero pixels |
| 252 | <code>小行星 Asteroids 320x480.vxp</code> | <img src="images/%E5%B0%8F%E8%A1%8C%E6%98%9F%20Asteroids%20320x480.png" width="120" alt="小行星 Asteroids 320x480"> | Captured | 200 frames, idle | 320×480, 2 colors, 2542 nonzero pixels |
| 253 | <code>星际大战 Starwars 240x320.vxp</code> | <img src="images/%E6%98%9F%E9%99%85%E5%A4%A7%E6%88%98%20Starwars%20240x320.png" width="120" alt="星际大战 Starwars 240x320"> | Captured | 200 frames, six keys | 240×320, 875 colors, 68094 nonzero pixels |
| 254 | <code>星祖玛 Star Zuma 240x320.vxp</code> | <img src="images/%E6%98%9F%E7%A5%96%E7%8E%9B%20Star%20Zuma%20240x320.png" width="120" alt="星祖玛 Star Zuma 240x320"> | Captured | 200 frames, idle | 240×320, 2 colors, 312 nonzero pixels |
| 255 | <code>亚当和夏娃 Adam n Eve 240x320.vxp</code> | <img src="images/%E4%BA%9A%E5%BD%93%E5%92%8C%E5%A4%8F%E5%A8%83%20Adam%20n%20Eve%20240x320.png" width="120" alt="亚当和夏娃 Adam n Eve 240x320"> | Captured | 200 frames, idle | 240×320, 4 colors, 872 nonzero pixels |
| 256 | <code>野蛮归来 Savage Return Home 240x320.vxp</code> | <img src="images/%E9%87%8E%E8%9B%AE%E5%BD%92%E6%9D%A5%20Savage%20Return%20Home%20240x320.png" width="120" alt="野蛮归来 Savage Return Home 240x320"> | Captured | 200 frames, six keys | 240×320, 173 colors, 57258 nonzero pixels |
| 257 | <code>银河战斗 Galaxy Fight TS 240x320.vxp</code> | <img src="images/%E9%93%B6%E6%B2%B3%E6%88%98%E6%96%97%20Galaxy%20Fight%20TS%20240x320.png" width="120" alt="银河战斗 Galaxy Fight TS 240x320"> | Captured | 200 frames, six keys | 240×320, 523 colors, 72892 nonzero pixels |
| 258 | <code>英雄箍 Hero Hoops 240x320.vxp</code> | <img src="images/%E8%8B%B1%E9%9B%84%E7%AE%8D%20Hero%20Hoops%20240x320.png" width="120" alt="英雄箍 Hero Hoops 240x320"> | Captured | 200 frames, six keys | 240×320, 2 colors, 296 nonzero pixels |
| 259 | <code>游戏盒 Gamebox 6 In 1 240x320.vxp</code> | <img src="images/%E6%B8%B8%E6%88%8F%E7%9B%92%20Gamebox%206%20In%201%20240x320.png" width="120" alt="游戏盒 Gamebox 6 In 1 240x320"> | Captured | 200 frames, idle | 240×320, 11 colors, 76348 nonzero pixels |
| 260 | <code>有趣的盒子 Funbox.vxp</code> | <img src="images/%E6%9C%89%E8%B6%A3%E7%9A%84%E7%9B%92%E5%AD%90%20Funbox.png" width="120" alt="有趣的盒子 Funbox"> | Captured | 200 frames, idle | 240×320, 1971 colors, 76800 nonzero pixels |
| 261 | <code>扎普赛车 Zapper Racing 240x320.vxp</code> | <img src="images/%E6%89%8E%E6%99%AE%E8%B5%9B%E8%BD%A6%20Zapper%20Racing%20240x320.png" width="120" alt="扎普赛车 Zapper Racing 240x320"> | Captured | 200 frames, idle | 240×320, 250 colors, 75328 nonzero pixels |
| 262 | <code>战争之家 HOUSE OF WAR 240x320.vxp</code> | <img src="images/%E6%88%98%E4%BA%89%E4%B9%8B%E5%AE%B6%20HOUSE%20OF%20WAR%20240x320.png" width="120" alt="战争之家 HOUSE OF WAR 240x320"> | Captured | 200 frames, six keys | 240×320, 212 colors, 75559 nonzero pixels |
| 263 | <code>真实足球 Real Football 2012 240x320.vxp</code> | <img src="images/%E7%9C%9F%E5%AE%9E%E8%B6%B3%E7%90%83%20Real%20Football%202012%20240x320.png" width="120" alt="真实足球 Real Football 2012 240x320"> | Captured | 200 frames, idle | 240×320, 21 colors, 74768 nonzero pixels |
| 264 | <code>终极格斗 Ultimate Fighting 240x320.vxp</code> | <img src="images/%E7%BB%88%E6%9E%81%E6%A0%BC%E6%96%97%20Ultimate%20Fighting%20240x320.png" width="120" alt="终极格斗 Ultimate Fighting 240x320"> | Captured | 200 frames, six keys | 240×320, 53 colors, 10344 nonzero pixels |
| 265 | <code>自行车冒险 Bike Adventure 176x220.vxp</code> | <img src="images/%E8%87%AA%E8%A1%8C%E8%BD%A6%E5%86%92%E9%99%A9%20Bike%20Adventure%20176x220.png" width="120" alt="自行车冒险 Bike Adventure 176x220"> | Guest exited | 200 frames, idle | 176×220, 2334 colors, 38720 nonzero pixels |
| 266 | <code>自行车冒险 Bike Adventure 240x320.vxp</code> | <img src="images/%E8%87%AA%E8%A1%8C%E8%BD%A6%E5%86%92%E9%99%A9%20Bike%20Adventure%20240x320.png" width="120" alt="自行车冒险 Bike Adventure 240x320"> | Guest exited | 200 frames, idle | 240×320, 3092 colors, 76800 nonzero pixels |
| 267 | <code>足球宝贝拼图 Football Baby Puzzle 240x320.vxp</code> | <img src="images/%E8%B6%B3%E7%90%83%E5%AE%9D%E8%B4%9D%E6%8B%BC%E5%9B%BE%20Football%20Baby%20Puzzle%20240x320.png" width="120" alt="足球宝贝拼图 Football Baby Puzzle 240x320"> | Captured | 200 frames, idle | 240×320, 151 colors, 76499 nonzero pixels |
| 268 | <code>足球明星之谜 Soccer Star Puzzle 240x320.vxp</code> | <img src="images/%E8%B6%B3%E7%90%83%E6%98%8E%E6%98%9F%E4%B9%8B%E8%B0%9C%20Soccer%20Star%20Puzzle%20240x320.png" width="120" alt="足球明星之谜 Soccer Star Puzzle 240x320"> | Captured | 200 frames, idle | 240×320, 277 colors, 76499 nonzero pixels |
| 269 | <code>钻石扭转者 Diamond Twister 2 Nokia 225 mre.vxp</code> | <img src="images/%E9%92%BB%E7%9F%B3%E6%89%AD%E8%BD%AC%E8%80%85%20Diamond%20Twister%202%20Nokia%20225%20mre.png" width="120" alt="钻石扭转者 Diamond Twister 2 Nokia 225 mre"> | Captured | 200 frames, six keys | 240×320, 9 colors, 75940 nonzero pixels |
| 270 | <code>G-FLY CN 240x320.vxp</code> | <img src="images/G-FLY%20CN%20240x320.png" width="120" alt="G-FLY CN 240x320"> | Captured | 200 frames, idle | 240×320, 50 colors, 6683 nonzero pixels |
| 271 | <code>Gameloft商店直播 Gameloft store live (works in nokia 220,225,222).vxp</code> | <img src="images/Gameloft%E5%95%86%E5%BA%97%E7%9B%B4%E6%92%AD%20Gameloft%20store%20live%20%28works%20in%20nokia%20220%2C225%2C222%29.png" width="120" alt="Gameloft商店直播 Gameloft store live (works in nokia 220,225,222)"> | Startup prompt | 200 frames, idle | Reports that the SIM card is missing. 240×320, 3 colors, 32625 nonzero pixels |
| 272 | <code>Games.vxp</code> | <img src="images/Games.png" width="120" alt="Games"> | Captured | 200 frames, idle | 240×320, 302 colors, 41593 nonzero pixels |
| 273 | <code>Gt赛车 Gt racing.vxp</code> | <img src="images/Gt%E8%B5%9B%E8%BD%A6%20Gt%20racing.png" width="120" alt="Gt赛车 Gt racing"> | Captured | 200 frames, idle | 240×320, 7 colors, 35757 nonzero pixels |
| 274 | <code>Humayun Rashid - 哆啦A梦和大雄冒险.vxp</code> | — | Truncated package | — | Missing compressed-image descriptor and resource data |
| 275 | <code>Koushik Mandal - 寿司对对碰.vxp</code> | <img src="images/Koushik%20Mandal%20-%20%E5%AF%BF%E5%8F%B8%E5%AF%B9%E5%AF%B9%E7%A2%B0.png" width="120" alt="Koushik Mandal - 寿司对对碰"> | Captured | 200 frames, idle | 240×320, 2 colors, 144 nonzero pixels |
| 276 | <code>N.O.V.A.3 240x320.vxp</code> | <img src="images/N.O.V.A.3%20240x320.png" width="120" alt="N.O.V.A.3 240x320"> | Captured | 300 frames, idle | 240×320, 5 colors, 6386 nonzero pixels |
| 277 | <code>Pragathees Waran - 小车公式赛车2.vxp</code> | <img src="images/Pragathees%20Waran%20-%20%E5%B0%8F%E8%BD%A6%E5%85%AC%E5%BC%8F%E8%B5%9B%E8%BD%A62.png" width="120" alt="Pragathees Waran - 小车公式赛车2"> | Captured | 200 frames, six keys | 240×320, 64 colors, 76787 nonzero pixels |
| 278 | <code>Tap Tap Tap 240x320.vxp</code> | <img src="images/Tap%20Tap%20Tap%20240x320.png" width="120" alt="Tap Tap Tap 240x320"> | Captured | 200 frames, idle | 240×320, 2 colors, 144 nonzero pixels |
| 279 | <code>QCS反恐特警_v100.vxp</code> | <img src="images/QCS%E5%8F%8D%E6%81%90%E7%89%B9%E8%AD%A6_v100.png" width="120" alt="QCS反恐特警_v100"> | Captured | 200 frames, six keys | 240×320, 14 colors, 49752 nonzero pixels |
| 280 | <code>QQ斗地主_v102.vxp</code> | <img src="images/QQ%E6%96%97%E5%9C%B0%E4%B8%BB_v102.png" width="120" alt="QQ斗地主_v102"> | Captured | 200 frames, idle | 240×320, 114 colors, 76528 nonzero pixels |
| 281 | <code>保龄球_240X400_SC.vxp</code> | <img src="images/%E4%BF%9D%E9%BE%84%E7%90%83_240X400_SC.png" width="120" alt="保龄球_240X400_SC"> | Captured | 200 frames, six keys | 240×400, 537 colors, 93771 nonzero pixels |
| 282 | <code>暴力摩托_240X400_SC.vxp</code> | <img src="images/%E6%9A%B4%E5%8A%9B%E6%91%A9%E6%89%98_240X400_SC.png" width="120" alt="暴力摩托_240X400_SC"> | Captured | 200 frames, six keys | 240×400, 70 colors, 33977 nonzero pixels |
| 283 | <code>平衡滚球_240X400_SC.vxp</code> | <img src="images/%E5%B9%B3%E8%A1%A1%E6%BB%9A%E7%90%83_240X400_SC.png" width="120" alt="平衡滚球_240X400_SC"> | Captured | 200 frames, six keys | 240×400, 301 colors, 95892 nonzero pixels |
| 284 | <code>pgy_240X400.vxp</code> | <img src="images/pgy_240X400.png" width="120" alt="pgy_240X400"> | Captured | 200 frames, idle | 240×400, 725 colors, 95262 nonzero pixels |
| 285 | <code>埃及密码_240x400_CHEN.vxp</code> | <img src="images/%E5%9F%83%E5%8F%8A%E5%AF%86%E7%A0%81_240x400_CHEN.png" width="120" alt="埃及密码_240x400_CHEN"> | Captured | 200 frames, six keys | 240×400, 300 colors, 95970 nonzero pixels |
| 286 | <code>皇牌实战_240x400_CHEN.vxp</code> | <img src="images/%E7%9A%87%E7%89%8C%E5%AE%9E%E6%88%98_240x400_CHEN.png" width="120" alt="皇牌实战_240x400_CHEN"> | Captured | 200 frames, idle | 240×400, 271 colors, 96000 nonzero pixels |
| 287 | <code>黄金矿工_240x400_CHEN.vxp</code> | <img src="images/%E9%BB%84%E9%87%91%E7%9F%BF%E5%B7%A5_240x400_CHEN.png" width="120" alt="黄金矿工_240x400_CHEN"> | Captured | 200 frames, idle | 240×400, 282 colors, 95793 nonzero pixels |
| 288 | <code>美女老虎机_240x400_CHEN.vxp</code> | <img src="images/%E7%BE%8E%E5%A5%B3%E8%80%81%E8%99%8E%E6%9C%BA_240x400_CHEN.png" width="120" alt="美女老虎机_240x400_CHEN"> | Captured | 200 frames, idle | 240×400, 221 colors, 95087 nonzero pixels |
| 289 | <code>跑酷时代_240x400_CHEN.vxp</code> | <img src="images/%E8%B7%91%E9%85%B7%E6%97%B6%E4%BB%A3_240x400_CHEN.png" width="120" alt="跑酷时代_240x400_CHEN"> | Captured | 200 frames, keys and taps | 240×400, 4 colors, 85763 nonzero pixels |
| 290 | <code>妄撮._240x400_CHS.vxp</code> | <img src="images/%E5%A6%84%E6%92%AE._240x400_CHS.png" width="120" alt="妄撮._240x400_CHS"> | Captured | 200 frames, idle | 240×400, 55 colors, 96000 nonzero pixels |
| 291 | <code>幸福滚蛋_240x400_CHEN.vxp</code> | <img src="images/%E5%B9%B8%E7%A6%8F%E6%BB%9A%E8%9B%8B_240x400_CHEN.png" width="120" alt="幸福滚蛋_240x400_CHEN"> | Captured | 200 frames, idle | 240×400, 263 colors, 96000 nonzero pixels |
| 292 | <code>HAPPY战争_240x400_CHEN.vxp</code> | <img src="images/HAPPY%E6%88%98%E4%BA%89_240x400_CHEN.png" width="120" alt="HAPPY战争_240x400_CHEN"> | Captured | 200 frames, idle | 240×400, 135 colors, 85097 nonzero pixels |
| 293 | <code>愤怒的小鸟_240x400_SC.vxp</code> | <img src="images/%E6%84%A4%E6%80%92%E7%9A%84%E5%B0%8F%E9%B8%9F_240x400_SC.png" width="120" alt="愤怒的小鸟_240x400_SC"> | Captured | 200 frames, keys and taps | 240×400, 4894 colors, 95873 nonzero pixels |
| 294 | <code>扑鱼达人_240x400_SC.vxp</code> | <img src="images/%E6%89%91%E9%B1%BC%E8%BE%BE%E4%BA%BA_240x400_SC.png" width="120" alt="扑鱼达人_240x400_SC"> | Captured | 200 frames, idle | 240×400, 11955 colors, 95773 nonzero pixels |
| 295 | <code>水果忍者_240x400_SC.vxp</code> | <img src="images/%E6%B0%B4%E6%9E%9C%E5%BF%8D%E8%80%85_240x400_SC.png" width="120" alt="水果忍者_240x400_SC"> | Captured | 200 frames, idle | 240×400, 1529 colors, 94231 nonzero pixels |
| 296 | <code>暴力摩托_320X240_SC.vxp</code> | <img src="images/%E6%9A%B4%E5%8A%9B%E6%91%A9%E6%89%98_320X240_SC.png" width="120" alt="暴力摩托_320X240_SC"> | Captured | 200 frames, six keys | 320×240, 17 colors, 4184 nonzero pixels |
| 297 | <code>平衡滚球_320X240_SC.vxp</code> | <img src="images/%E5%B9%B3%E8%A1%A1%E6%BB%9A%E7%90%83_320X240_SC.png" width="120" alt="平衡滚球_320X240_SC"> | Captured | 200 frames, six keys | 320×240, 285 colors, 76717 nonzero pixels |
| 298 | <code>黄金矿工_320x240_CHEN.vxp</code> | <img src="images/%E9%BB%84%E9%87%91%E7%9F%BF%E5%B7%A5_320x240_CHEN.png" width="120" alt="黄金矿工_320x240_CHEN"> | Captured | 200 frames, idle | 320×240, 271 colors, 76593 nonzero pixels |
| 299 | <code>幸福滚蛋_320x240_CHEN.vxp</code> | <img src="images/%E5%B9%B8%E7%A6%8F%E6%BB%9A%E8%9B%8B_320x240_CHEN.png" width="120" alt="幸福滚蛋_320x240_CHEN"> | Captured | 200 frames, six keys | 320×240, 311 colors, 76800 nonzero pixels |
| 300 | <code>保龄球_320X480_SC.vxp</code> | <img src="images/%E4%BF%9D%E9%BE%84%E7%90%83_320X480_SC.png" width="120" alt="保龄球_320X480_SC"> | Captured | 200 frames, six keys | 320×480, 518 colors, 150326 nonzero pixels |
| 301 | <code>暴力摩托_320X480_SC.vxp</code> | <img src="images/%E6%9A%B4%E5%8A%9B%E6%91%A9%E6%89%98_320X480_SC.png" width="120" alt="暴力摩托_320X480_SC"> | Captured | 200 frames, idle | 320×480, 22 colors, 6187 nonzero pixels |
| 302 | <code>平衡滚球_320X480_SC.vxp</code> | <img src="images/%E5%B9%B3%E8%A1%A1%E6%BB%9A%E7%90%83_320X480_SC.png" width="120" alt="平衡滚球_320X480_SC"> | Captured | 200 frames, idle | 320×480, 22 colors, 152644 nonzero pixels |
| 303 | <code>pgy_320X480.vxp</code> | <img src="images/pgy_320X480.png" width="120" alt="pgy_320X480"> | Captured | 200 frames, idle | 320×480, 867 colors, 152694 nonzero pixels |
| 304 | <code>埃及密码_320x480_CHEN.vxp</code> | <img src="images/%E5%9F%83%E5%8F%8A%E5%AF%86%E7%A0%81_320x480_CHEN.png" width="120" alt="埃及密码_320x480_CHEN"> | Captured | 200 frames, six keys | 320×480, 394 colors, 153524 nonzero pixels |
| 305 | <code>皇牌实战_320x480_CHEN.vxp</code> | <img src="images/%E7%9A%87%E7%89%8C%E5%AE%9E%E6%88%98_320x480_CHEN.png" width="120" alt="皇牌实战_320x480_CHEN"> | Captured | 200 frames, idle | 320×480, 208 colors, 150078 nonzero pixels |
| 306 | <code>黄金矿工_320x480_CHEN.vxp</code> | <img src="images/%E9%BB%84%E9%87%91%E7%9F%BF%E5%B7%A5_320x480_CHEN.png" width="120" alt="黄金矿工_320x480_CHEN"> | Captured | 200 frames, keys and taps | 320×480, 189 colors, 153072 nonzero pixels |
| 307 | <code>极品飞车_320x480_CHEN.vxp</code> | <img src="images/%E6%9E%81%E5%93%81%E9%A3%9E%E8%BD%A6_320x480_CHEN.png" width="120" alt="极品飞车_320x480_CHEN"> | Captured | 200 frames, idle | 320×480, 373 colors, 153527 nonzero pixels |
| 308 | <code>美女老虎机_320x480_CHEN.vxp</code> | <img src="images/%E7%BE%8E%E5%A5%B3%E8%80%81%E8%99%8E%E6%9C%BA_320x480_CHEN.png" width="120" alt="美女老虎机_320x480_CHEN"> | Captured | 200 frames, idle | 320×480, 511 colors, 150869 nonzero pixels |
| 309 | <code>跑酷时代_320x480_CHEN.vxp</code> | <img src="images/%E8%B7%91%E9%85%B7%E6%97%B6%E4%BB%A3_320x480_CHEN.png" width="120" alt="跑酷时代_320x480_CHEN"> | Captured | 200 frames, six keys | 320×480, 3 colors, 152149 nonzero pixels |
| 310 | <code>妄撮_320x480_CHS.vxp</code> | <img src="images/%E5%A6%84%E6%92%AE_320x480_CHS.png" width="120" alt="妄撮_320x480_CHS"> | Captured | 200 frames, idle | 320×480, 56 colors, 153600 nonzero pixels |
| 311 | <code>幸福滚蛋_320x480_CHEN.vxp</code> | <img src="images/%E5%B9%B8%E7%A6%8F%E6%BB%9A%E8%9B%8B_320x480_CHEN.png" width="120" alt="幸福滚蛋_320x480_CHEN"> | Captured | 200 frames, idle | 320×480, 282 colors, 153600 nonzero pixels |
| 312 | <code>HAPPY战争_320x480_CHEN.vxp</code> | <img src="images/HAPPY%E6%88%98%E4%BA%89_320x480_CHEN.png" width="120" alt="HAPPY战争_320x480_CHEN"> | Captured | 200 frames, idle | 320×480, 117 colors, 140558 nonzero pixels |
| 313 | <code>愤怒的小鸟_320X480_SC.vxp</code> | <img src="images/%E6%84%A4%E6%80%92%E7%9A%84%E5%B0%8F%E9%B8%9F_320X480_SC.png" width="120" alt="愤怒的小鸟_320X480_SC"> | Captured | 200 frames, idle | 320×480, 1793 colors, 151211 nonzero pixels |
| 314 | <code>扑鱼达人_320X480_SC.vxp</code> | <img src="images/%E6%89%91%E9%B1%BC%E8%BE%BE%E4%BA%BA_320X480_SC.png" width="120" alt="扑鱼达人_320X480_SC"> | Captured | 200 frames, idle | 320×480, 14037 colors, 153237 nonzero pixels |
| 315 | <code>水果忍者_320X480_SC.vxp</code> | <img src="images/%E6%B0%B4%E6%9E%9C%E5%BF%8D%E8%80%85_320X480_SC.png" width="120" alt="水果忍者_320X480_SC"> | Captured | 200 frames, idle | 320×480, 1593 colors, 151745 nonzero pixels |
| 316 | <code>武林OL2.0.vxp</code> | <img src="images/%E6%AD%A6%E6%9E%97OL2.0.png" width="120" alt="武林OL2.0"> | Title screen | 200 frames, idle | The title screen renders. Online gameplay remains unverified. 320×480, 300 colors, 153386 nonzero pixels |
| 317 | <code>保龄球_480X800_SC.vxp</code> | <img src="images/%E4%BF%9D%E9%BE%84%E7%90%83_480X800_SC.png" width="120" alt="保龄球_480X800_SC"> | Captured | 200 frames, six keys | 480×800, 567 colors, 381883 nonzero pixels |
| 318 | <code>暴力摩托_480X800_SC.vxp</code> | <img src="images/%E6%9A%B4%E5%8A%9B%E6%91%A9%E6%89%98_480X800_SC.png" width="120" alt="暴力摩托_480X800_SC"> | Captured | 200 frames, six keys | 480×800, 253 colors, 130786 nonzero pixels |
| 319 | <code>平衡滚球_480X800_SC.vxp</code> | <img src="images/%E5%B9%B3%E8%A1%A1%E6%BB%9A%E7%90%83_480X800_SC.png" width="120" alt="平衡滚球_480X800_SC"> | Captured | 200 frames, idle | 480×800, 22 colors, 382512 nonzero pixels |
| 320 | <code>pgy_480X800.vxp</code> | <img src="images/pgy_480X800.png" width="120" alt="pgy_480X800"> | Captured | 200 frames, keys and taps | 480×800, 863 colors, 383145 nonzero pixels |
| 321 | <code>埃及密码_480x800_CHS.vxp</code> | <img src="images/%E5%9F%83%E5%8F%8A%E5%AF%86%E7%A0%81_480x800_CHS.png" width="120" alt="埃及密码_480x800_CHS"> | Captured | 200 frames, six keys | 480×800, 744 colors, 383980 nonzero pixels |
| 322 | <code>皇牌实战_480x800_CHS.vxp</code> | <img src="images/%E7%9A%87%E7%89%8C%E5%AE%9E%E6%88%98_480x800_CHS.png" width="120" alt="皇牌实战_480x800_CHS"> | Captured | 200 frames, six keys | 480×800, 459 colors, 383526 nonzero pixels |
| 323 | <code>黄金矿工_480x800_CHS.vxp</code> | <img src="images/%E9%BB%84%E9%87%91%E7%9F%BF%E5%B7%A5_480x800_CHS.png" width="120" alt="黄金矿工_480x800_CHS"> | Captured | 200 frames, six keys | 480×800, 229 colors, 381444 nonzero pixels |
| 324 | <code>极品飞车_480x800_CHS.vxp</code> | <img src="images/%E6%9E%81%E5%93%81%E9%A3%9E%E8%BD%A6_480x800_CHS.png" width="120" alt="极品飞车_480x800_CHS"> | Captured | 200 frames, six keys | 480×800, 326 colors, 383542 nonzero pixels |
| 325 | <code>美女老虎机_480x800_CHS.vxp</code> | <img src="images/%E7%BE%8E%E5%A5%B3%E8%80%81%E8%99%8E%E6%9C%BA_480x800_CHS.png" width="120" alt="美女老虎机_480x800_CHS"> | Captured | 200 frames, idle | 480×800, 1172 colors, 372340 nonzero pixels |
| 326 | <code>跑酷时代_480x800_CHS.vxp</code> | <img src="images/%E8%B7%91%E9%85%B7%E6%97%B6%E4%BB%A3_480x800_CHS.png" width="120" alt="跑酷时代_480x800_CHS"> | Captured | 200 frames, six keys | 480×800, 6 colors, 377595 nonzero pixels |
| 327 | <code>妄撮_480x800_CHS.vxp</code> | <img src="images/%E5%A6%84%E6%92%AE_480x800_CHS.png" width="120" alt="妄撮_480x800_CHS"> | Captured | 200 frames, idle | 480×800, 83 colors, 384000 nonzero pixels |
| 328 | <code>幸福滚蛋_480x800_CHS.vxp</code> | <img src="images/%E5%B9%B8%E7%A6%8F%E6%BB%9A%E8%9B%8B_480x800_CHS.png" width="120" alt="幸福滚蛋_480x800_CHS"> | Captured | 200 frames, keys and taps | 480×800, 486 colors, 384000 nonzero pixels |
| 329 | <code>HAPPY战争_480x800_CHS.vxp</code> | <img src="images/HAPPY%E6%88%98%E4%BA%89_480x800_CHS.png" width="120" alt="HAPPY战争_480x800_CHS"> | Captured | 200 frames, six keys | 480×800, 197 colors, 267637 nonzero pixels |
| 330 | <code>愤怒的小鸟_480x800_SC.vxp</code> | <img src="images/%E6%84%A4%E6%80%92%E7%9A%84%E5%B0%8F%E9%B8%9F_480x800_SC.png" width="120" alt="愤怒的小鸟_480x800_SC"> | Captured | 200 frames, idle | 480×800, 2150 colors, 377610 nonzero pixels |
| 331 | <code>扑鱼达人_480x800_SC.vxp</code> | <img src="images/%E6%89%91%E9%B1%BC%E8%BE%BE%E4%BA%BA_480x800_SC.png" width="120" alt="扑鱼达人_480x800_SC"> | Captured | 200 frames, idle | 480×800, 16666 colors, 383222 nonzero pixels |
| 332 | <code>水果忍者_480x800_SC.vxp</code> | <img src="images/%E6%B0%B4%E6%9E%9C%E5%BF%8D%E8%80%85_480x800_SC.png" width="120" alt="水果忍者_480x800_SC"> | Captured | 200 frames, idle | 480×800, 1935 colors, 381851 nonzero pixels |
