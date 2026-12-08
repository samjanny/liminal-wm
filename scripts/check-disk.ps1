<#
.SYNOPSIS
  Reports free disk space for the build drive and, below a threshold, cleans
  obsolete *debug* build artifacts of this repository.

.DESCRIPTION
  Policy (see STATUS.md, "Build resource management"):
  - never deletes source code, experiment results or benchmark data: only
    target\debug (and experiments' private target\debug dirs) are eligible;
  - never runs while a cargo/rustc process is active (would break a build);
  - release artifacts are kept (they are what benchmarks/sandbox use).

.PARAMETER ThresholdGB
  Clean only when free space is below this value. Default 50.

.PARAMETER WhatIf
  Report what would be removed without removing it.
#>
[CmdletBinding()]
param(
    [double]$ThresholdGB = 50,
    [switch]$WhatIf
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$drive = (Get-Item $repo).PSDrive
$freeGB = [math]::Round($drive.Free / 1GB, 1)
Write-Output ("Free space on {0}: {1} GB (threshold {2} GB)" -f $drive.Name, $freeGB, $ThresholdGB)

$targets = @(Join-Path $repo 'target\debug') +
    @(Get-ChildItem (Join-Path $repo 'experiments') -Directory -ErrorAction SilentlyContinue |
        ForEach-Object { Join-Path $_.FullName 'target\debug' })
$targets = $targets | Where-Object { Test-Path $_ }
foreach ($t in $targets) {
    $mb = [math]::Round(((Get-ChildItem $t -Recurse -File -ErrorAction SilentlyContinue |
        Measure-Object Length -Sum).Sum) / 1MB, 1)
    Write-Output ("  debug artifacts: {0} ({1} MB)" -f $t, $mb)
}

if ($freeGB -ge $ThresholdGB) { Write-Output 'OK: no cleanup needed.'; exit 0 }

$busy = Get-Process cargo, rustc, link -ErrorAction SilentlyContinue
if ($busy) {
    Write-Warning ("Low space, but a build is running ({0}); not cleaning now." -f
        (($busy | Select-Object -ExpandProperty Name -Unique) -join ', '))
    exit 2
}
foreach ($t in $targets) {
    # Guard: only ever delete a directory literally named target\debug inside the repo.
    if ($t -notlike (Join-Path $repo '*') -or $t -notmatch '\\target\\debug$') { continue }
    if ($WhatIf) { Write-Output "Would remove $t"; continue }
    Remove-Item -LiteralPath $t -Recurse -Force
    Write-Output "Removed $t"
}
$after = [math]::Round((Get-Item $repo).PSDrive.Free / 1GB, 1)
Write-Output ("Free space now: {0} GB" -f $after)
