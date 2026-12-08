<#
.SYNOPSIS
  Saves a PNG screenshot of the primary screen (or of a region), for visual
  verification during tests. Works on the interactive desktop only.
.EXAMPLE
  .\scripts\screenshot.ps1 -Path out.png
  .\scripts\screenshot.ps1 -Path bar.png -Bottom 80
#>
param(
    [Parameter(Mandatory)] [string]$Path,
    [int]$Bottom = 0,     # capture only the bottom N physical pixels
    [int]$Top = 0         # capture only the top N physical pixels
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System.Runtime.InteropServices;
public static class DpiAware { [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(System.IntPtr v); }
'@
[void][DpiAware]::SetProcessDpiAwarenessContext([System.IntPtr](-4))  # per-monitor v2: physical pixels
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$x = $b.X; $y = $b.Y; $w = $b.Width; $h = $b.Height
if ($Bottom -gt 0) { $y = $b.Bottom - $Bottom; $h = $Bottom }
elseif ($Top -gt 0) { $h = $Top }
$bmp = New-Object System.Drawing.Bitmap $w, $h
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($x, $y, 0, 0, $bmp.Size)
$bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Write-Output "saved $Path ($w x $h)"
