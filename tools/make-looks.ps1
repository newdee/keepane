<#
.SYNOPSIS
  The pictures of the looks: every built-in theme, and the phone page's styles.

.DESCRIPTION
  1. Records one still per theme (tests/demo_frames.rs record_theme_still,
     drawn by tools/render-frames.ps1; a light paper in a light window).
  2. Takes the phone page's chat in each style, dark and light
     (tools/make-phone-shots.ps1 -Styles).
  3. Puts them together:
     - docs/img/themes.webp, every theme by group, a row each. A theme's
       picture is its own look: it has no light twin.
     - docs/img/styles[-zh][-light].webp: the top of the chat in each style,
       named in English or Chinese, on a dark or a light page.

  WebP keeps them small for the site and the READMEs; the full-size PNGs
  and the single pictures stay under target/looks. Needs ffmpeg (with libwebp).

.EXAMPLE
  pwsh -File tools/make-looks.ps1
.EXAMPLE
  pwsh -File tools/make-looks.ps1 -Compose   # only put the pictures taken before together
#>
[CmdletBinding()]
param(
    [string]$Work = "target/looks",
    [switch]$Compose
)

$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")
if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) { throw "ffmpeg is not on the PATH" }
Add-Type -AssemblyName System.Drawing

cargo build -q
if ($LASTEXITCODE -ne 0) { throw "build failed" }
$themes = & target\debug\keepane.exe list-themes -J | ConvertFrom-Json
$themeDir = Join-Path $Work "themes"
$styleDir = Join-Path $Work "styles"
New-Item -ItemType Directory -Force $themeDir, $styleDir | Out-Null

if (-not $Compose) {
    foreach ($t in $themes) {
        $frames = Join-Path $Work "$($t.name)-frames"; $png = Join-Path $Work "$($t.name)-png"
        foreach ($d in $frames, $png) {
            if (Test-Path $d) { Remove-Item -Recurse -Force $d }
            New-Item -ItemType Directory -Force $d | Out-Null
        }
        $env:KEEPANE_DEMO_THEME = $t.name
        $env:KEEPANE_DEMO_OUT = (Resolve-Path $frames).Path
        cargo test -q --release --test demo_frames -- --ignored --exact record_theme_still
        if ($LASTEXITCODE -ne 0) { throw "recording $($t.name) failed" }
        $light = $false
        if ($t.paper) {
            $h = $t.paper.TrimStart('#')
            $rgb = 0, 2, 4 | ForEach-Object { [Convert]::ToInt32($h.Substring($_, 2), 16) }
            $light = (0.2126 * $rgb[0] + 0.7152 * $rgb[1] + 0.0722 * $rgb[2]) -gt 140
        }
        pwsh -NoProfile -File tools/render-frames.ps1 -In $frames -Out $png -Light:$light
        if ($LASTEXITCODE -ne 0) { throw "rendering $($t.name) failed" }
        Copy-Item (Get-ChildItem $png -Filter "still-*.png" | Select-Object -First 1).FullName (Join-Path $themeDir "$($t.name).png") -Force
    }
    Remove-Item Env:KEEPANE_DEMO_THEME, Env:KEEPANE_DEMO_OUT -ErrorAction SilentlyContinue
    foreach ($light in $false, $true) {
        pwsh -NoProfile -File tools/make-phone-shots.ps1 -Styles -Light:$light -StylesOut $styleDir
        if ($LASTEXITCODE -ne 0) { throw "the styles' pictures failed" }
    }
}

function Color($hex) { [System.Drawing.ColorTranslator]::FromHtml($hex) }

# Tiles in rows (a short row centred), each with its label under it.
function Save-Grid($rows, $out, $bg, $ink, $font, [int]$tw, [int]$th, [scriptblock]$draw) {
    $gap = 24; $label = [int]($font.Size * 2.3); $pad = 28
    $cols = [int](($rows | ForEach-Object { $_.Length } | Measure-Object -Maximum).Maximum)
    $W = $pad * 2 + $cols * $tw + ($cols - 1) * $gap
    $H = $pad * 2 + $rows.Count * ($th + $label) + ($rows.Count - 1) * $gap
    $bmp = New-Object System.Drawing.Bitmap $W, $H
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
    $g.Clear((Color $bg))
    $brush = New-Object System.Drawing.SolidBrush (Color $ink)
    for ($r = 0; $r -lt $rows.Count; $r++) {
        $row = $rows[$r]
        $x0 = $pad + [int](($cols - $row.Length) * ($tw + $gap) / 2)
        for ($c = 0; $c -lt $row.Length; $c++) {
            $x = $x0 + $c * ($tw + $gap); $y = $pad + $r * ($th + $label + $gap)
            $text = & $draw $g $row[$c] $x $y
            $size = $g.MeasureString($text, $font)
            $g.DrawString($text, $font, $brush, $x + ($tw - $size.Width) / 2, $y + $th + 6)
        }
    }
    $g.Dispose()
    $bmp.Save((Join-Path (Get-Location) $out), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

function Save-Webp($png, [int]$width) {
    $webp = Join-Path "docs/img" ([IO.Path]::GetFileNameWithoutExtension($png) + ".webp")
    ffmpeg -v error -y -i $png -vf "scale=${width}:-1:flags=lanczos" -c:v libwebp -quality 80 $webp
    if ($LASTEXITCODE -ne 0) { throw "webp $webp failed" }
    "{0} {1} KB, {2} {3} KB" -f $png, [math]::Round((Get-Item $png).Length / 1KB), $webp, [math]::Round((Get-Item $webp).Length / 1KB)
}

# The themes: a row per group, in list-themes' order.
$byGroup = [ordered]@{}
foreach ($t in $themes) {
    if (-not $byGroup.Contains($t.group)) { $byGroup[$t.group] = [System.Collections.Generic.List[string]]::new() }
    $byGroup[$t.group].Add($t.name)
}
$rows = [System.Collections.Generic.List[object]]::new()
foreach ($k in $byGroup.Keys) { $rows.Add([string[]]$byGroup[$k].ToArray()) }
$one = [System.Drawing.Image]::FromFile((Resolve-Path (Join-Path $themeDir "$($themes[0].name).png")))
$tw = [int]($one.Width / 2); $th = [int]($one.Height / 2); $one.Dispose()
$mono = New-Object System.Drawing.Font("Cascadia Mono", 15)
Save-Grid $rows (Join-Path $Work "themes.png") "#80807c" "#121212" $mono $tw $th {
    param($g, $name, $x, $y)
    $img = [System.Drawing.Image]::FromFile((Resolve-Path (Join-Path $themeDir "$name.png")))
    $g.DrawImage($img, $x, $y, $tw, $th); $img.Dispose()
    $name
}
Save-Webp (Join-Path $Work "themes.png") 1920

# The styles: the top of the chat (its header and first lines), five and four.
$names = [regex]::Match((Get-Content web/src/pageStyles.ts -Raw), 'STYLES = \[([^\]]+)\]').Groups[1].Value -split ',' |
    ForEach-Object { $_.Trim().Trim('"') }
$styleNames = @{
    en = @{ default = "Default"; clean = "Clean"; compact = "Compact"; lively = "Lively"; glass = "Liquid glass"; tactile = "Tactile"; sketch = "Hand-drawn"; tui = "Terminal"; soft = "Soft relief" }
    zh = @{ default = "默认"; clean = "清爽"; compact = "紧凑"; lively = "活泼"; glass = "液态玻璃"; tactile = "强交互"; sketch = "手绘"; tui = "终端"; soft = "柔光浮雕" }
}
$missing = $names | Where-Object { -not $styleNames.en.ContainsKey($_) }
if ($missing) { throw "no label for the style $($missing -join ', '): add it here" }
$half = [int][math]::Ceiling($names.Count / 2)
$srows = [System.Collections.Generic.List[object]]::new()
$srows.Add([string[]]$names[0..($half - 1)]); $srows.Add([string[]]$names[$half..($names.Count - 1)])
$one = [System.Drawing.Image]::FromFile((Resolve-Path (Join-Path $styleDir "$($names[0]).png")))
$sw = $one.Width; $crop = [int]($one.Height * 0.62); $one.Dispose()
$sans = New-Object System.Drawing.Font("Microsoft YaHei UI", 14)
foreach ($lang in "en", "zh") {
    foreach ($light in $false, $true) {
        $suffix = $(if ($lang -eq "zh") { "-zh" } else { "" }) + $(if ($light) { "-light" } else { "" })
        $out = Join-Path $Work "styles$suffix.png"
        Save-Grid $srows $out $(if ($light) { "#fdfdfb" } else { "#121212" }) $(if ($light) { "#393a34" } else { "#dbd7ca" }) $sans $sw $crop {
            param($g, $name, $x, $y)
            $img = [System.Drawing.Image]::FromFile((Resolve-Path (Join-Path $styleDir "$name$(if ($light) { '-light' }).png")))
            $g.DrawImage($img, (New-Object System.Drawing.Rectangle $x, $y, $sw, $crop), 0, 0, $sw, $crop, [System.Drawing.GraphicsUnit]::Pixel)
            $img.Dispose()
            $styleNames[$lang][$name]
        }
        Save-Webp $out 1600
    }
}
