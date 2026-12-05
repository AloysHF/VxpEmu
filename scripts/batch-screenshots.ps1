<#
.SYNOPSIS
    Capture screenshots for VRE/MRE packages (.vxp and .axf).

.DESCRIPTION
    Runs the standalone emulator headlessly for every .vxp/.axf package
    under the selected game directory. PNG screenshots are written to
    tmp/work/batch-screenshots. When no binary is supplied, the latest release binary is
    built before capture.

.PARAMETER Frames
    Number of frames to run before capturing. Default: 200. Selected
    applications use capture-specific frame counts.

.PARAMETER Binary
    Path to the vxpemu executable. Default: the release build output.

.PARAMETER GameDirectory
    Directory searched recursively for .vxp/.axf packages.

.PARAMETER OutputDirectory
    Directory where PNG screenshots are written.

.PARAMETER ReportPath
    Optional JSON report with a row for every package and its capture result.

.PARAMETER PersistDirectory
    Optional directory of guest save files, passed as --persist-dir. Seed
    files (for example score.db) placed here are loaded at boot.

.PARAMETER Press
    Repeatable frame:key schedule applied to every package without its own
    recipe, for example 30:lsk,60:lsk. Use an empty per-title recipe Press
    array to capture that title without presses.

.PARAMETER Tap
    Repeatable frame:x:y schedule in guest pixels for packages without a
    title-specific recipe, for example 40:120:160,75:24:304.
#>

param(
    [ValidateRange(0, [int]::MaxValue)]
    [int]$Frames = 200,
    [string]$Binary = "",
    [Parameter(Mandatory)]
    [string]$GameDirectory,
    [string]$OutputDirectory = "",
    [string]$PersistDirectory = "",
    [string[]]$Press = @(),
    [string[]]$Tap = @(),
    [string]$ReportPath = ""
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot

if (-not $OutputDirectory) {
    $OutputDirectory = Join-Path $repoRoot "tmp/work/batch-screenshots"
}
if (-not (Test-Path -LiteralPath $GameDirectory -PathType Container)) {
    Write-Error "Game directory not found: $GameDirectory"
    exit 1
}

New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null

if (-not $Binary) {
    $Binary = Join-Path $repoRoot "target\release\vxpemu.exe"
    if ($env:OS -ne "Windows_NT") {
        $Binary = Join-Path $repoRoot "target/release/vxpemu"
    }

    Write-Host "Building the latest release binary..." -ForegroundColor Yellow
    try {
        Push-Location $repoRoot
        cargo build --release -p vxpemu --bin vxpemu
        if ($LASTEXITCODE -ne 0) {
            throw "Release build failed with exit code $LASTEXITCODE."
        }
    } finally {
        Pop-Location
    }
}

if (-not (Test-Path -LiteralPath $Binary -PathType Leaf)) {
    Write-Error "vxpemu binary not found: $Binary"
    exit 1
}

# Per-title bring-up recipes: the scripted key presses (frame:key) needed to
# reach a representative screen. Keys: up, down, left, right, ok, lsk, rsk,
# 0-9, star, pound. Titles not listed use the default frame count and the
# global -Press schedule. Add an override here after verifying a different
# sequence in docs/Game-Compatibility.md.
$recipes = @{
    "Blocks1231qv" = @{ Frames = 220; Press = @("20:lsk", "40:ok", "100:ok", "176:right", "180:right", "184:right", "188:right", "192:right", "196:right") }
    "MTK直升机_176220" = @{ Frames = 241; Press = @("75:ok", "100:ok", "135:ok") }
    "贪吃蛇 v1.0.5" = @{ Frames = 120; Press = @() }
    "扑鱼达人_240x320_SC" = @{
        Frames = 300
        Press = @("30:lsk", "60:lsk", "90:ok", "120:ok", "150:lsk", "180:ok")
        Tap = @("40:120:160", "75:24:304", "110:228:304", "145:120:160", "175:120:160")
    }
    "极品飞车 Need For Speed 240x320" = @{
        Frames = 200
        Press = @("30:lsk", "60:lsk", "90:ok", "120:ok", "150:lsk", "180:ok")
        Tap = @("40:120:160", "75:24:304", "110:228:304", "145:120:160", "175:120:160")
    }
    "N.O.V.A.3 240x320" = @{ Frames = 300; Press = @() }
    "复仇者 TheAvengers 320x480" = @{ Frames = 4500; Press = @() }
    "脑力挑战 Brain Challenge 3 320x480" = @{
        Frames = 1560
        Press = @("30:lsk", "60:lsk", "90:ok", "120:ok", "150:lsk", "180:ok", "260:ok", "340:lsk", "420:ok", "500:ok", "540:right")
        Tap = @(
            "50:20:453", "100:155:220", "200:155:140", "280:155:250", "350:25:460",
            "510:160:245", "640:160:245", "870:160:245", "955:160:268", "1080:60:95",
            "1180:160:268", "1260:160:325", "1405:160:390"
        )
    }
    "神奇蜘蛛侠(1) The Amazing Spider-Man (1)" = @{
        Frames = 900
        Press = @("30:lsk", "60:lsk", "90:ok", "120:ok", "150:lsk", "180:ok", "260:ok", "340:lsk", "420:ok", "455:down", "470:ok", "595:5", "625:right", "645:ok", "685:right", "720:up")
        Tap = @("210:120:160", "300:120:208", "380:120:160")
    }

    # The six-press bring-up stops before these titles reach a better screen,
    # or faults inside the guest. Keep their idle 200-frame capture instead.
    "Super赛亚人传说（已破解）(1)" = @{ Frames = 200; Press = @() }
    "Super赛亚人传说（已破解）" = @{ Frames = 200; Press = @() }
    "大鱼吃小鱼-破解版无rc" = @{ Frames = 200; Press = @() }
    "山脊赛车-无rc破解版" = @{ Frames = 200; Press = @() }
    "战国英雄传" = @{ Frames = 200; Press = @() }
    "指环王之霍比特人正版（240x400）" = @{ Frames = 200; Press = @() }
}

$games = @(Get-ChildItem -LiteralPath $GameDirectory -Recurse -File |
    Where-Object { $_.Extension -ieq ".vxp" -or $_.Extension -ieq ".axf" } |
    Sort-Object FullName)

if ($games.Count -eq 0) {
    Write-Warning "No .vxp/.axf packages found under $GameDirectory"
    exit 0
}

function Get-SafeBaseName {
    param(
        [Parameter(Mandatory)]
        [string]$BaseName
    )

    $safeName = $BaseName -replace '[<>:"/\\|?*\x00-\x1F]', '_'
    $safeName = $safeName.Trim().TrimEnd('.')
    if (-not $safeName) {
        return "unnamed"
    }
    return $safeName
}

Write-Host "Using binary: $Binary"
Write-Host "Game dir:     $GameDirectory"
Write-Host "Output dir:   $OutputDirectory"
Write-Host "Frames:       $Frames"
Write-Host "Games:        $($games.Count)"
Write-Host ""

$success = 0
$warned = 0
$failed = 0
$usedNames = [System.Collections.Generic.HashSet[string]]::new(
    [System.StringComparer]::OrdinalIgnoreCase
)
$captureResults = [System.Collections.Generic.List[object]]::new()
$corpusRoot = (Resolve-Path -LiteralPath $GameDirectory).Path.TrimEnd([char[]]"\/")

foreach ($game in $games) {
    $baseName = [System.IO.Path]::GetFileNameWithoutExtension($game.Name)
    $recipe = if ($recipes.ContainsKey($baseName)) { $recipes[$baseName] } else { @{} }
    $captureFrames = if ($recipe.ContainsKey("Frames")) { $recipe["Frames"] } else { $Frames }
    $capturePress = if ($recipe.ContainsKey("Press")) { $recipe["Press"] } else { $Press }
    $captureTap = if ($recipe.ContainsKey("Tap")) {
        $recipe["Tap"]
    } elseif ($recipe.Count -eq 0) {
        $Tap
    }
    $frameLabel = if ($captureFrames -eq 1) { "1 frame" } else { "$captureFrames frames" }

    $safeName = Get-SafeBaseName $baseName
    $imageDirectory = $OutputDirectory
    $relativeGamePath = $game.FullName.Substring($corpusRoot.Length + 1)
    $group = ($relativeGamePath -split '[/\\]')[0]
    if ($group -in @("A", "B", "C")) {
        $imageDirectory = Join-Path $OutputDirectory $group
        New-Item -ItemType Directory -Force -Path $imageDirectory | Out-Null
    }
    $imageName = "$safeName.png"
    $outPath = Join-Path $imageDirectory $imageName
    $duplicate = 2
    while (-not $usedNames.Add($outPath)) {
        $imageName = "$safeName-$duplicate.png"
        $outPath = Join-Path $imageDirectory $imageName
        $duplicate++
    }
    Write-Host -NoNewline "  $baseName ($frameLabel) ... "

    # The frontend overwrites the PNG in place. Record the start time so a
    # stale file cannot be reported as the current result.
    $captureStarted = Get-Date

    $status = "Fail"
    $detail = "Execution failed"
    $nonzero = $null
    $colors = $null
    $halt = $null
    $haltDetail = $null
    $screenshot = $null
    $exitCode = -1
    $previousErrorActionPreference = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $captureArgs = @($game.FullName,
            "--screenshot", $outPath,
            "--screenshot-frames", $captureFrames)
        if ($PersistDirectory) {
            $captureArgs += @("--persist-dir", $PersistDirectory)
        }
        # PowerShell variables are case-insensitive: never bind $press here,
        # or the global -Press parameter is overwritten after the first game.
        foreach ($pressSpec in $capturePress) {
            $captureArgs += @("--press", $pressSpec)
        }
        foreach ($tapSpec in $captureTap) {
            $captureArgs += @("--tap", $tapSpec)
        }
        $output = & $Binary @captureArgs 2>&1
        $exitCode = $LASTEXITCODE
        $diagnostics = $output | Out-String
        $diagnostics = [regex]::Replace(
            $diagnostics,
            '\x1B\[[0-?]*[ -/]*[@-~]',
            ''
        )
        if ($diagnostics -match 'frame nonzero=(\d+) colors=(\d+)') {
            $nonzero = [int]$Matches[1]
            $colors = [int]$Matches[2]
        }
        if ($diagnostics -match '(?m)^halt: (\w+)([^\r\n]*)') {
            $halt = $Matches[1]
            $haltDetail = $Matches[0].Trim()
        }

        if ($exitCode -ne 0) {
            $diagnosticLines = @($diagnostics -split '\r?\n' |
                ForEach-Object { $_.Trim() } |
                Where-Object { $_ })
            if ($diagnosticLines.Count -gt 0) {
                $detail = $diagnosticLines[$diagnosticLines.Count - 1]
                $detail = $detail -replace '^\d+:\s*', ''
                $detail = $detail -replace '^Error:\s*', ''
            } else {
                $detail = "Exited with code $exitCode"
            }
            Write-Host $detail -ForegroundColor Red
        } elseif (-not (Test-Path -LiteralPath $outPath -PathType Leaf)) {
            $detail = "No screenshot produced"
            Write-Host $detail -ForegroundColor Red
        } elseif ((Get-Item -LiteralPath $outPath).LastWriteTime -lt $captureStarted.AddSeconds(-2)) {
            $status = "Warn"
            $detail = "Stale screenshot file"
            Write-Host $detail -ForegroundColor Yellow
        } else {
            $screenshot = if ($group -in @("A", "B", "C")) { "$group/$imageName" } else { $imageName }
            if ($null -eq $nonzero -or $null -eq $colors) {
                $status = "Warn"
                $detail = "Frame statistics unavailable"
                Write-Host $detail -ForegroundColor Yellow
            } elseif ($nonzero -eq 0 -or $colors -le 1) {
                $status = "Warn"
                $detail = "Blank or single-color frame"
                Write-Host "$detail ($colors colors)" -ForegroundColor Yellow
            } else {
                $status = "Pass"
                $detail = "Rendered $colors colors"
                $size = (Get-Item -LiteralPath $outPath).Length
                Write-Host "OK ($colors colors, $([math]::Round($size / 1KB)) KB)" -ForegroundColor Green
            }
        }
    } catch {
        $detail = $_.Exception.Message
        Write-Host "FAILED ($detail)" -ForegroundColor Red
    } finally {
        $ErrorActionPreference = $previousErrorActionPreference
    }

    switch ($status) {
        "Pass" { $success++ }
        "Warn" { $warned++ }
        default { $failed++ }
    }
    if ($ReportPath) {
        $captureResults.Add([pscustomobject]@{
            package = $relativeGamePath
            image = $screenshot
            frames = $captureFrames
            presses = @($capturePress | Where-Object { $_ })
            taps = @($captureTap | Where-Object { $_ })
            status = $status
            nonzero = $nonzero
            colors = $colors
            halt = $halt
            haltDetail = $haltDetail
            detail = $detail
        })
    }
}

if ($ReportPath) {
    ConvertTo-Json -InputObject $captureResults.ToArray() -Depth 4 |
        Set-Content -LiteralPath $ReportPath -Encoding utf8
}
Write-Host ""
Write-Host "Done: $success succeeded, $warned warned, $failed failed out of $($games.Count) total."
