<#
.SYNOPSIS
  Render the frames recorded by tests/demo_frames.rs as PNGs.

.DESCRIPTION
  Each frame is a JSON grid of coloured text runs taken from a real keepane
  session. This draws them with a monospace font inside a terminal-looking
  window, so the result is a picture of what the terminal actually showed.

.EXAMPLE
  $env:KEEPANE_DEMO_OUT = "target/demo-frames"
  cargo test --release --test demo_frames -- --ignored --nocapture
  pwsh -File tools/render-frames.ps1 -In target/demo-frames -Out target/demo-png
  # f0001.png ... for the animation, still-<name>.png for the pictures.
#>
[CmdletBinding()]
param(
    [string]$In = "target/demo-frames",
    [string]$Out = "target/demo-png",
    # Falls back to Cascadia Mono where Maple Mono is not installed.
    [string]$FontName = "Maple Mono NF CN",
    [double]$FontSize = 15,
    # Only render these frame numbers (1-based). Empty means all of them.
    [int[]]$Only = @(),
    [string]$Title = "keepane",
    # Width of a panel beside the terminal for frames that carry a `side`
    # (the tour: a chapter's title and lines, or the phone); 0: none.
    [int]$Panel = 0,
    # Draw it light: the Paper palette and a light window, for frames
    # recorded with `theme paper`.
    [switch]$Light
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$installed = (New-Object System.Drawing.Text.InstalledFontCollection).Families.Name
if ($installed -notcontains $FontName) {
    Write-Warning "$FontName is not installed; using Cascadia Mono"
    $FontName = "Cascadia Mono"
}

# Paper Dark, as the recordings' keepane theme (themes/paper-dark.conf, the
# default look) sets the panes.
$palette = @(
    "#393a34", "#dc696c", "#2b9870", "#efca4b", "#4f95cf", "#ec60a1", "#38aebe", "#dbd7ca",
    "#818181", "#dc696c", "#2b9870", "#efca4b", "#4f95cf", "#ec60a1", "#38aebe", "#ffffff"
)
$defaultFg = "#cecabe"
$defaultBg = "#171716"
$chromeBg = "#121212"
# The window's title, the side panel's accent, text and quieter text.
$titleFg = "#87837b"; $accentFg = "#dd625e"; $sideFg = "#cecabe"; $sideMuted = "#a5a29a"
if ($Light) {
    # Paper, as themes/paper.conf sets the panes.
    $palette = @(
        "#e3d8bf", "#a6363d", "#046641", "#815501", "#035fa0", "#b50165", "#036470", "#5a5346",
        "#5e584d", "#a6363d", "#046641", "#815501", "#035fa0", "#b50165", "#036470", "#33302a"
    )
    $defaultFg = "#33302a"; $defaultBg = "#f0e7d2"; $chromeBg = "#e3d8bf"
    $titleFg = "#635b4e"; $accentFg = "#a53736"; $sideFg = "#33302a"; $sideMuted = "#5a5346"
}

function To-Color([string]$spec, [string]$fallback) {
    if (-not $spec -or $spec -eq "default") { $spec = $fallback }
    if ($spec.StartsWith("#")) { return [System.Drawing.ColorTranslator]::FromHtml($spec) }
    $i = [int]$spec
    if ($i -lt 16) { return [System.Drawing.ColorTranslator]::FromHtml($palette[$i]) }
    if ($i -ge 232) {
        # 24-step grey ramp
        $v = 8 + 10 * ($i - 232)
        return [System.Drawing.Color]::FromArgb($v, $v, $v)
    }
    # 6x6x6 colour cube
    $n = $i - 16
    $steps = @(0, 95, 135, 175, 215, 255)
    return [System.Drawing.Color]::FromArgb($steps[[math]::Floor($n / 36)], $steps[[math]::Floor(($n % 36) / 6)], $steps[$n % 6])
}

$inDir = (Resolve-Path $In).Path
$frames = @(Get-ChildItem $inDir -Filter "*.json" | Where-Object { $_.Name -match '^(f\d+|still-.+)\.json$' } | Sort-Object Name)
if ($frames.Count -eq 0) { throw "no frames in $inDir" }
New-Item -ItemType Directory -Force $Out | Out-Null
$outDir = (Resolve-Path $Out).Path

# Cell metrics: a monospace font, measured once on a long run of characters.
$probe = New-Object System.Drawing.Bitmap 10, 10
$pg = [System.Drawing.Graphics]::FromImage($probe)
$pg.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
$font = New-Object System.Drawing.Font $FontName, $FontSize, ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Pixel)
$fontBold = New-Object System.Drawing.Font $FontName, $FontSize, ([System.Drawing.FontStyle]::Bold), ([System.Drawing.GraphicsUnit]::Pixel)
$fmt = [System.Drawing.StringFormat]::GenericTypographic
# Emoji (the chat page's 👥): the terminal font has none; GDI+ draws this one's in one colour.
$emojiFont = New-Object System.Drawing.Font "Segoe UI Emoji", ($FontSize - 2), ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Pixel)
$sample = "M" * 40
$cellW = [math]::Round($pg.MeasureString($sample, $font, [System.Drawing.PointF]::new(0, 0), $fmt).Width / 40, 2)
$cellH = [math]::Ceiling($font.GetHeight($pg)) + 2
$pg.Dispose(); $probe.Dispose()
# Block elements drawn as rectangles: the share of the cell each fills, from
# the bottom (negative: from the top).
$blocks = @{
    "█" = 1.0; "▁" = 0.125; "▂" = 0.25; "▃" = 0.375; "▄" = 0.5; "▅" = 0.625; "▆" = 0.75; "▇" = 0.875
    "▀" = -0.5; "▔" = -0.125
}
$blockChars = [char[]]($blocks.Keys -join '')
# A run's cells: one per character (a surrogate pair is one character). A
# wide character (Chinese, most emoji) is followed by a NUL, its second cell.
function Split-Cells([string]$text) {
    $cells = [System.Collections.Generic.List[string]]::new()
    for ($k = 0; $k -lt $text.Length; $k++) {
        if ([char]::IsHighSurrogate($text[$k]) -and $k + 1 -lt $text.Length) {
            $cells.Add($text.Substring($k, 2)); $k++
        } else {
            $cells.Add([string]$text[$k])
        }
    }
    , $cells
}

$pad = 18            # padding around the grid
$barH = 30           # window title bar

$first = Get-Content $frames[0].FullName -Raw | ConvertFrom-Json
$gridW = [int][math]::Ceiling($cellW * $first.cols)
$gridH = [int]($cellH * $first.rows)
$termW = $gridW + 2 * $pad
$imgW = $termW + $Panel
$imgH = $gridH + 2 * $pad + $barH

# The panel beside the terminal: the chapter's number and title, then either
# its lines or the phone's picture in a phone-shaped frame.
$sideFont = New-Object System.Drawing.Font "Segoe UI", 17, ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Pixel)
$sideTitle = New-Object System.Drawing.Font "Segoe UI Semibold", 27, ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Pixel)
$sideNum = New-Object System.Drawing.Font "Segoe UI Semibold", 15, ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Pixel)
$phones = @{}
function Draw-Side($g, $side) {
    $x0 = $termW + 26
    $w = $Panel - 48
    $accent = [System.Drawing.ColorTranslator]::FromHtml($accentFg)
    $text = New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml($sideFg))
    $muted = New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml($sideMuted))
    # The chapter's number as a chip, then its title.
    $chip = New-Object System.Drawing.SolidBrush $accent
    $g.FillRectangle($chip, [float]$x0, [float]($barH + 22), 44, 26)
    $dark = New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml($defaultBg))
    $g.DrawString(('{0:00}' -f [int]$side.n), $sideNum, $dark, [float]($x0 + 10), [float]($barH + 25))
    $g.DrawString($side.title, $sideTitle, $text, [float]($x0 - 2), [float]($barH + 56))
    $y = $barH + 108
    if ($side.phone) {
        if (-not $phones.ContainsKey($side.phone)) { $phones[$side.phone] = [System.Drawing.Image]::FromFile($side.phone) }
        $img = $phones[$side.phone]
        $h = $imgH - $y - 20
        $pw = [int]($h * $img.Width / $img.Height)
        $px = $termW + ($Panel - $pw) / 2
        # The phone: a dark body a little larger than its screen.
        $body = New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml("#0c0d12"))
        $path = New-Object System.Drawing.Drawing2D.GraphicsPath
        $r = 26; $bx = $px - 8; $by = $y - 8; $bw = $pw + 16; $bh = $h + 16
        $path.AddArc($bx, $by, $r, $r, 180, 90); $path.AddArc($bx + $bw - $r, $by, $r, $r, 270, 90)
        $path.AddArc($bx + $bw - $r, $by + $bh - $r, $r, $r, 0, 90); $path.AddArc($bx, $by + $bh - $r, $r, $r, 90, 90)
        $path.CloseFigure()
        $g.FillPath($body, $path)
        $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.DrawImage($img, [float]$px, [float]$y, [float]$pw, [float]$h)
        $body.Dispose(); $path.Dispose()
    } else {
        foreach ($line in $side.lines) {
            $g.DrawString($line, $sideFont, $muted, [float]$x0, [float]$y)
            $y += 27
        }
    }
    $text.Dispose(); $muted.Dispose(); $chip.Dispose(); $dark.Dispose()
}

foreach ($file in $frames) {
    $n = if ($file.BaseName -match '^f(\d+)$') { [int]$Matches[1] } else { 0 }
    if ($Only.Count -gt 0 -and $Only -notcontains $n) { continue }
    $frame = Get-Content $file.FullName -Raw | ConvertFrom-Json
    $bmp = New-Object System.Drawing.Bitmap $imgW, $imgH
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias

    # Window chrome: title bar with the usual three dots.
    $g.Clear([System.Drawing.ColorTranslator]::FromHtml($chromeBg))
    $bgBrush = New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml($defaultBg))
    $g.FillRectangle($bgBrush, 0, $barH, $termW, $imgH - $barH)
    foreach ($dot in @(@{x = 18; c = "#e06c75" }, @{x = 38; c = "#e5c07b" }, @{x = 58; c = "#98c379" })) {
        $b = New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml($dot.c))
        $g.FillEllipse($b, $dot.x - 5, ($barH / 2) - 5, 10, 10)
        $b.Dispose()
    }
    $titleBrush = New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml($titleFg))
    $titleFont = New-Object System.Drawing.Font "Segoe UI", 12, ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Pixel)
    $titleSize = $g.MeasureString($Title, $titleFont)
    $g.DrawString($Title, $titleFont, $titleBrush, ($termW - $titleSize.Width) / 2, ($barH - $titleSize.Height) / 2)

    $y = 0
    foreach ($line in $frame.lines) {
        $x = 0.0
        foreach ($run in $line) {
            $text = $run.t
            if (-not $text) { $x += 0; continue }
            $fg = To-Color $run.fg $defaultFg
            $bg = To-Color $run.bg $defaultBg
            if ($run.i) { $tmp = $fg; $fg = $bg; $bg = $tmp }
            # Dim (SGR 2), as terminals draw it: the colour half way to the background.
            if ($run.d) {
                $fg = [System.Drawing.Color]::FromArgb(($fg.R + $bg.R) / 2, ($fg.G + $bg.G) / 2, ($fg.B + $bg.B) / 2)
            }
            # Plain runs are one cell per UTF-16 unit; a run with a wide
            # character is split into its cells and drawn cell by cell.
            $cells = if ($text.IndexOf([char]0) -ge 0) { Split-Cells $text } else { $null }
            $w = $cellW * $(if ($cells) { $cells.Count } else { $text.Length })
            if ("$($run.bg)" -ne "default" -or $run.i) {
                # Whole pixels, not smoothed: smoothed edges let the window's
                # dark ground through between runs and rows (a light theme
                # shows it as grey lines).
                $b = New-Object System.Drawing.SolidBrush $bg
                $x0 = [int][math]::Round($pad + $x); $x1 = [int][math]::Round($pad + $x + $w)
                $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::None
                $g.FillRectangle($b, $x0, [int]($barH + $pad + $y * $cellH), $x1 - $x0, [int]$cellH)
                $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
                $b.Dispose()
            }
            $b = New-Object System.Drawing.SolidBrush $fg
            $f = if ($run.b) { $fontBold } else { $font }
            $top = [float]($barH + $pad + $y * $cellH)
            if ($cells -or $text.IndexOfAny($blockChars) -ge 0) {
                # Block elements filled to the cell's edges, as terminals draw
                # them: a font's glyph is shorter than the cell and leaves a
                # stripe between rows (the clock's digits, the bars).
                $list = if ($cells) { $cells } else { [string[]][char[]]$text }
                for ($k = 0; $k -lt $list.Count; $k++) {
                    $ch = $list[$k]
                    if ($ch -eq "`0") { continue }
                    $cx = [float]($pad + $x + $k * $cellW)
                    $share = $blocks[[string]$ch]
                    if ($null -ne $share) {
                        # Whole pixels, not smoothed: smoothed edges on the
                        # row boundaries leave a faint seam between rows.
                        $h = [int][math]::Round($cellH * [math]::Abs($share))
                        $cy = if ($share -lt 0) { [int]$top } else { [int]$top + $cellH - $h }
                        $x0 = [int][math]::Round($cx)
                        $x1 = [int][math]::Round($cx + $cellW)
                        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::None
                        $g.FillRectangle($b, $x0, $cy, $x1 - $x0, $h)
                        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
                    } elseif ($ch.Length -eq 2) {
                        $g.DrawString($ch, $emojiFont, $b, $cx, [float]($top + 1), $fmt)
                    } elseif ($ch -ne ' ') {
                        $g.DrawString([string]$ch, $f, $b, $cx, $top, $fmt)
                    }
                }
            } else {
                $g.DrawString($text, $f, $b, [float]($pad + $x), $top, $fmt)
            }
            # Underlined (SGR 4): a line under the run, in its colour.
            if ($run.u) {
                $g.FillRectangle($b, [float]($pad + $x), [float]($top + $cellH - 3), [float]$w, [float]1.5)
            }
            $b.Dispose()
            $x += $w
        }
        $y++
    }

    # A block cursor, so the recording looks alive.
    if ($frame.cursor_visible) {
        $cx = $frame.cursor[0]; $cy = $frame.cursor[1]
        $b = New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml($defaultFg))
        $g.FillRectangle($b, [float]($pad + $cellW * $cx), [float]($barH + $pad + $cy * $cellH), [float]$cellW, [float]$cellH)
        $b.Dispose()
    }

    if ($Panel -gt 0 -and $frame.side) { Draw-Side $g $frame.side }

    $g.Dispose()
    $bmp.Save((Join-Path $outDir ($file.BaseName + ".png")), [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

Write-Host "rendered $(@(Get-ChildItem $outDir -Filter *.png).Count) frames at ${imgW}x${imgH} into $outDir"
