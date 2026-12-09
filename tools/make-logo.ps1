# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 f0rsieXD

# Builds the CFUC logo (SVG, PNG, ICO) from one set of numbers so the
# three files always match. Seven swept blades like the reference fan,
# coloured along the app's aurora palette, around a bright hub.
param(
    [string]$OutDir = (Join-Path $PSScriptRoot '..\assets\logo'),
    [double]$Offset = -20   # rotation of the whole fan, degrees
)
Add-Type -AssemblyName System.Drawing
$inv = [Globalization.CultureInfo]::InvariantCulture
New-Item -ItemType Directory -Force $OutDir | Out-Null

# ---- design numbers -------------------------------------------------------
$BG    = '#0F172A'   # app background
$INK   = '#F8FAFC'   # app text colour
$Stops = '#22C55E', '#38BDF8', '#A78BFA'   # green, cyan, violet (app accent colours)
$Blades = 7
$Corner = 112
$CutR = 46    # dark disc that trims the blade roots
$HubR = 22    # bright hub
$RingR = 226; $RingW = 10; $RingColor = '#475569'   # the fan's housing (the app's border colour)
$BladeScale = 0.98
# One blade, pointing up from the centre (x right, y down, origin = fan
# centre): a root point, then three curves - the strongly curved leading
# edge sweeping out to the tip, the rounded tip, and the near-straight
# trailing edge back to the root. Drawn at BladeScale.
$Root   = @(-8, -44)
$Curves = @(
    @(@(-34, -112), @(16, -180), @(100, -190)),
    @(@(124, -192), @(138, -160), @(122, -140)),
    @(@(96, -118),  @(58, -82),   @(20, -44))
)

function Rgb([string]$h) { 1, 3, 5 | ForEach-Object { [Convert]::ToInt32($h.Substring($_, 2), 16) } }
function Mix($a, $b, [double]$t) { 0..2 | ForEach-Object { [int][Math]::Round($a[$_] + ($b[$_] - $a[$_]) * $t) } }
function Hex($c) { '#{0:X2}{1:X2}{2:X2}' -f $c[0], $c[1], $c[2] }
function Aurora([double]$p) {
    $s = $Stops | ForEach-Object { , (Rgb $_) }
    if ($p -le 0.5) { Mix $s[0] $s[1] ($p * 2) } else { Mix $s[1] $s[2] (($p - 0.5) * 2) }
}
# Colours run green -> violet across the fan and back, so no hard seam.
$mid = ($Blades - 1) / 2
$colors = 0..($Blades - 1) | ForEach-Object { Hex (Aurora (1 - [Math]::Abs($_ - $mid) / $mid)) }
$angles = 0..($Blades - 1) | ForEach-Object { $Offset + $_ * 360.0 / $Blades }

# ---- SVG ------------------------------------------------------------------
$d = "M $($Root[0]) $($Root[1])"
foreach ($c in $Curves) { $d += " C $($c[0][0]) $($c[0][1]) $($c[1][0]) $($c[1][1]) $($c[2][0]) $($c[2][1])" }
$d += " Z"
$sb = New-Object Text.StringBuilder
[void]$sb.AppendLine('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512" role="img" aria-label="CFUC logo">')
[void]$sb.AppendLine('  <title>CFUC</title>')
[void]$sb.AppendLine("  <rect width=`"512`" height=`"512`" rx=`"$Corner`" fill=`"$BG`"/>")
[void]$sb.AppendLine("  <circle cx=`"256`" cy=`"256`" r=`"$RingR`" fill=`"none`" stroke=`"$RingColor`" stroke-width=`"$RingW`"/>")
$bs = $BladeScale.ToString('0.###', $inv)
for ($k = 0; $k -lt $Blades; $k++) {
    $a = $angles[$k].ToString('0.###', $inv)
    [void]$sb.AppendLine("  <path transform=`"translate(256 256) rotate($a) scale($bs)`" fill=`"$($colors[$k])`" d=`"$d`"/>")
}
[void]$sb.AppendLine("  <circle cx=`"256`" cy=`"256`" r=`"$CutR`" fill=`"$BG`"/>")
[void]$sb.AppendLine("  <circle cx=`"256`" cy=`"256`" r=`"$HubR`" fill=`"$INK`"/>")
[void]$sb.AppendLine('</svg>')
[IO.File]::WriteAllText("$OutDir\cfuc-logo.svg", $sb.ToString(), (New-Object Text.UTF8Encoding($false)))

# ---- raster ---------------------------------------------------------------
function Brush([string]$h) { $c = Rgb $h; New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(255, $c[0], $c[1], $c[2])) }
function P($pt) { New-Object Drawing.PointF ([single]$pt[0]), ([single]$pt[1]) }

function Render([int]$size) {
    $bmp = New-Object Drawing.Bitmap $size, $size, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.PixelOffsetMode = [Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([Drawing.Color]::Transparent)
    $g.ScaleTransform($size / 512.0, $size / 512.0)

    $r = $Corner * 2
    $bgPath = New-Object Drawing.Drawing2D.GraphicsPath
    $bgPath.AddArc(0, 0, $r, $r, 180, 90)
    $bgPath.AddArc(512 - $r, 0, $r, $r, 270, 90)
    $bgPath.AddArc(512 - $r, 512 - $r, $r, $r, 0, 90)
    $bgPath.AddArc(0, 512 - $r, $r, $r, 90, 90)
    $bgPath.CloseFigure()
    $g.FillPath((Brush $BG), $bgPath)

    $blade = New-Object Drawing.Drawing2D.GraphicsPath
    $from = $Root
    foreach ($c in $Curves) {
        $blade.AddBezier((P $from), (P $c[0]), (P $c[1]), (P $c[2]))
        $from = $c[2]
    }
    $blade.CloseFigure()
    $rc = Rgb $RingColor
    $ringPen = New-Object Drawing.Pen ([Drawing.Color]::FromArgb(255, $rc[0], $rc[1], $rc[2])), ([single]$RingW)
    $g.DrawEllipse($ringPen, 256 - $RingR, 256 - $RingR, $RingR * 2, $RingR * 2)
    for ($k = 0; $k -lt $Blades; $k++) {
        $state = $g.Save()
        $g.TranslateTransform(256, 256)
        $g.RotateTransform([single]$angles[$k])
        $g.ScaleTransform([single]$BladeScale, [single]$BladeScale)
        $g.FillPath((Brush $colors[$k]), $blade)
        $g.Restore($state)
    }

    $g.FillEllipse((Brush $BG), 256 - $CutR, 256 - $CutR, $CutR * 2, $CutR * 2)
    $g.FillEllipse((Brush $INK), 256 - $HubR, 256 - $HubR, $HubR * 2, $HubR * 2)
    $g.Dispose()
    $bmp
}
function PngBytes($bmp) {
    $ms = New-Object IO.MemoryStream
    $bmp.Save($ms, [Drawing.Imaging.ImageFormat]::Png)
    [byte[]]$arr = $ms.ToArray()
    , $arr   # the comma keeps PowerShell from unrolling the array into single bytes
}

# Classic icon image: a 32-bit DIB (bottom-up BGRA rows) plus an all-zero AND
# mask. Every Windows icon loader reads this form; PNG entries are only safe
# at 256 px.
function DibBytes($bmp) {
    $s = $bmp.Width
    $rect = New-Object Drawing.Rectangle 0, 0, $s, $s
    $data = $bmp.LockBits($rect, [Drawing.Imaging.ImageLockMode]::ReadOnly, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $stride = $data.Stride
    $raw = New-Object byte[] ($stride * $s)
    [Runtime.InteropServices.Marshal]::Copy($data.Scan0, $raw, 0, $raw.Length)
    $bmp.UnlockBits($data)
    $ms = New-Object IO.MemoryStream
    $w = New-Object IO.BinaryWriter $ms
    $w.Write([uint32]40); $w.Write([int32]$s); $w.Write([int32]($s * 2))
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]0); $w.Write([uint32]($s * $s * 4))
    $w.Write([int32]0); $w.Write([int32]0); $w.Write([uint32]0); $w.Write([uint32]0)
    for ($y = $s - 1; $y -ge 0; $y--) { $w.Write($raw, $y * $stride, $s * 4) }
    $mask = New-Object byte[] (([int][Math]::Ceiling($s / 32.0)) * 4 * $s)
    $w.Write($mask, 0, $mask.Length)
    $w.Flush()
    [byte[]]$arr = $ms.ToArray()
    , $arr
}

$big = Render 512
$big.Save("$OutDir\cfuc-logo.png", [Drawing.Imaging.ImageFormat]::Png)
$big.Dispose()

# Raw RGBA (straight alpha, top-down rows) that the app embeds for its window,
# tray and sidebar icons (src/shell.rs). Run this script again after changing
# the design, then rebuild.
foreach ($s in 32, 64) {
    $b = Render $s
    $rect = New-Object Drawing.Rectangle 0, 0, $s, $s
    $data = $b.LockBits($rect, [Drawing.Imaging.ImageLockMode]::ReadOnly, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $raw = New-Object byte[] ($data.Stride * $s)
    [Runtime.InteropServices.Marshal]::Copy($data.Scan0, $raw, 0, $raw.Length)
    $b.UnlockBits($data)
    for ($i = 0; $i -lt $raw.Length; $i += 4) { $swap = $raw[$i]; $raw[$i] = $raw[$i + 2]; $raw[$i + 2] = $swap }   # BGRA -> RGBA
    [IO.File]::WriteAllBytes("$OutDir\icon-$s.rgba", $raw)
    $b.Dispose()
}

# ICO with PNG-compressed images at the usual sizes.
$sizes = 16, 24, 32, 48, 64, 128, 256
$images = New-Object 'Collections.Generic.List[byte[]]'
foreach ($s in $sizes) {
    $b = Render $s
    if ($s -ge 256) { $images.Add((PngBytes $b)) } else { $images.Add((DibBytes $b)) }
    $b.Dispose()
}
$ms = New-Object IO.MemoryStream
$w = New-Object IO.BinaryWriter $ms
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
[uint32]$pos = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $s = $sizes[$i]
    $dim = [byte]$(if ($s -ge 256) { 0 } else { $s })   # 0 means 256 in the ICO format
    $w.Write($dim); $w.Write($dim)
    $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$images[$i].Length); $w.Write($pos)
    $pos += [uint32]$images[$i].Length
}
foreach ($img in $images) { $w.Write($img, 0, $img.Length) }
$w.Flush()
[IO.File]::WriteAllBytes("$OutDir\cfuc-logo.ico", $ms.ToArray())

Get-ChildItem $OutDir | Select-Object Name, Length | Format-Table -AutoSize | Out-String
