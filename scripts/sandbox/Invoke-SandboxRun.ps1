<#
.SYNOPSIS
  Host-side orchestrator: stages the binaries, generates the .wsb from the
  template and runs one or more test scenarios in Windows Sandbox, one fresh
  sandbox per scenario, collecting results under sandbox-out\results\.

.DESCRIPTION
  Requirements: the Windows Sandbox optional feature
  (Enable-WindowsOptionalFeature -Online -FeatureName Containers-DisposableClientVM -All,
  as administrator, then reboot). Nothing on the host is modified besides
  files under sandbox-out\ (git-ignored). The guest sees the staged copy
  read-only and writes only to its own results folder.

  Measurements taken in Windows Sandbox are PRELIMINARY: the sandbox shares
  memory pages with the host and has dynamic memory. Definitive numbers come
  from a dedicated Hyper-V VM with fixed RAM (docs/BENCHMARKS.md).

.EXAMPLE
  .\scripts\sandbox\Invoke-SandboxRun.ps1 -Scenario all -Build
  .\scripts\sandbox\Invoke-SandboxRun.ps1 -Scenario shell -KeepOpen
  .\scripts\sandbox\Invoke-SandboxRun.ps1 -Scenario manual
  .\scripts\sandbox\Invoke-SandboxRun.ps1 -Scenario demo     # Liminal as the shell, to try by hand
#>
param(
    [ValidateSet('baseline', 'preview', 'shell', 'shell-noshellwindow', 'manual', 'demo', 'all')] [string]$Scenario = 'all',
    [switch]$Build,
    [int]$MemoryMB = 4096,
    [int]$IdleSeconds = 30,
    [int]$Samples = 3,
    [int]$TimeoutMinutes = 30,
    [switch]$KeepOpen
)
$ErrorActionPreference = 'Stop'
$Repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$OutRoot = Join-Path $Repo 'sandbox-out'
$launcher = Join-Path $env:windir 'System32\WindowsSandbox.exe'
if (-not (Test-Path $launcher)) {
    throw "Windows Sandbox is not enabled. As administrator run:`n  Enable-WindowsOptionalFeature -Online -FeatureName Containers-DisposableClientVM -All`nthen reboot."
}
# Client-side processes of a running sandbox (the background service is not counted).
$SandboxProcs = @('WindowsSandbox', 'WindowsSandboxClient', 'WindowsSandboxRemoteSession')
if (Get-Process -Name $SandboxProcs -ErrorAction SilentlyContinue) {
    throw 'A Windows Sandbox is already running (only one instance is allowed). Close it first.'
}

if ($Build) {
    Push-Location $Repo
    try { cargo build --release; if ($LASTEXITCODE) { throw 'cargo build failed' } } finally { Pop-Location }
}
$exe = Join-Path $Repo 'target\release\liminal.exe'
if (-not (Test-Path $exe)) { throw "missing $exe (build with -Build)" }

# ---------------------------------------------------------------- stage (read-only in the guest)
$stage = Join-Path $OutRoot 'stage'
if (Test-Path $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Force (Join-Path $stage 'bin'), (Join-Path $stage 'config'), (Join-Path $stage 'scripts\lib'), (Join-Path $stage 'scripts\sandbox') | Out-Null
Copy-Item $exe (Join-Path $stage 'bin')
Copy-Item (Join-Path $Repo 'config\liminal.toml') (Join-Path $stage 'config')
Copy-Item (Join-Path $Repo 'scripts\*.ps1') (Join-Path $stage 'scripts')
Copy-Item (Join-Path $Repo 'scripts\lib\*') (Join-Path $stage 'scripts\lib')
Copy-Item (Join-Path $Repo 'scripts\sandbox\Run-InSandbox.ps1') (Join-Path $stage 'scripts\sandbox')
$commit = (git -C $Repo rev-parse --short HEAD) 2>$null
$dirty = [bool]((git -C $Repo status --porcelain) 2>$null)
[pscustomobject]@{
    commit      = $commit
    dirty_tree  = $dirty
    exe_sha256  = (Get-FileHash $exe -Algorithm SHA256).Hash
    exe_bytes   = (Get-Item $exe).Length
    staged      = (Get-Date).ToString('o')
} | ConvertTo-Json | Set-Content (Join-Path $stage 'manifest.json') -Encoding UTF8

# ---------------------------------------------------------------- run scenarios
$template = Get-Content (Join-Path $PSScriptRoot 'liminal.wsb.template') -Raw
$list = if ($Scenario -eq 'all') { @('baseline', 'preview', 'shell', 'shell-noshellwindow') } else { @($Scenario) }
$summary = @()
foreach ($s in $list) {
    $runId = (Get-Date -Format 'yyyyMMdd-HHmmss') + "-$s"
    $results = Join-Path $OutRoot "results\$runId"
    New-Item -ItemType Directory -Force $results | Out-Null
    $extra = "-IdleSeconds $IdleSeconds -Samples $Samples" + $(if ($KeepOpen) { ' -KeepOpen' } else { '' })
    $wsb = $template.Replace('{{STAGE}}', $stage).Replace('{{RESULTS}}', $results).Replace('{{SCENARIO}}', $s).Replace('{{EXTRA}}', $extra).Replace('{{MEMORY_MB}}', "$MemoryMB")
    $wsbPath = Join-Path $OutRoot "$runId.wsb"
    Set-Content -LiteralPath $wsbPath -Value $wsb -Encoding UTF8
    Write-Host "[$s] starting sandbox ($wsbPath)"
    Start-Process -FilePath $launcher -ArgumentList "`"$wsbPath`""
    if ($s -in @('manual', 'demo')) { Write-Host "$s session started (close the Sandbox window to end it); results (if any) go to" $results; break }

    $done = Join-Path $results 'done.json'
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while (-not (Test-Path $done) -and $sw.Elapsed.TotalMinutes -lt $TimeoutMinutes) { Start-Sleep -Seconds 10 }
    if (-not (Test-Path $done)) {
        Write-Warning "[$s] no done.json after $TimeoutMinutes min; leaving the sandbox open for inspection"
        $summary += [pscustomobject]@{ scenario = $s; status = 'timeout'; results = $results }
        break
    }
    $d = Get-Content $done -Raw | ConvertFrom-Json
    $counts = @{}
    Get-ChildItem $results -Recurse -Filter results.json | ForEach-Object {
        (Get-Content $_.FullName -Raw | ConvertFrom-Json).results | ForEach-Object { $counts[$_.status] = 1 + [int]$counts[$_.status] }
    }
    $summary += [pscustomobject]@{ scenario = $s; status = $d.status; minutes = [math]::Round($sw.Elapsed.TotalMinutes, 1); tests = (($counts.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ' '); results = $results }
    if (-not $KeepOpen) {
        # The guest shuts itself down; wait so the next scenario can start.
        $closed = $false
        for ($i = 0; $i -lt 60 -and -not $closed; $i++) { Start-Sleep -Seconds 5; $closed = -not (Get-Process -Name $SandboxProcs -ErrorAction SilentlyContinue) }
        if (-not $closed) { Write-Warning 'sandbox still running; close it to continue'; break }
    } elseif ($list.Count -gt 1) {
        Write-Warning '-KeepOpen with several scenarios: stopping after the first one'; break
    }
}
$summary | Format-Table -AutoSize
