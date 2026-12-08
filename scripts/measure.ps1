<#
.SYNOPSIS
  Measures the memory and idle CPU of the current session (and of Liminal),
  locale-independently, and writes one JSON file per run.

.DESCRIPTION
  Each sample is a snapshot of every process of the current session
  (NtQuerySystemInformation: private working set, working set, private bytes,
  handles, threads, cycles, CPU time, context switches) plus GDI/USER objects
  where accessible and system memory (GetPerformanceInfo). Between the first
  and the last snapshot of a sample the machine is left idle for -IdleSeconds,
  so per-process CPU, cycles and context switches over that window measure
  idle activity ("wakeups").

  Scenario labels used in docs/BENCHMARKS.md:
    A = stock session (Explorer shell), B = Explorer + liminal --preview,
    C = liminal --shell (Explorer not running).

  Output contains process names only (no window titles, no command lines).

.EXAMPLE
  .\scripts\measure.ps1 -Label A-host -Samples 3 -IdleSeconds 30 -OutFile .\benchmarks\tmp\A.json
#>
param(
    [Parameter(Mandatory)] [string]$Label,
    [string]$OutFile = (Join-Path $PSScriptRoot ("..\benchmarks\tmp\measure-{0}-{1}.json" -f $Label, (Get-Date -Format 'yyyyMMdd-HHmmss'))),
    [int]$Samples = 3,
    [int]$IdleSeconds = 30,
    [int]$SettleSeconds = 10,
    [int]$PauseSeconds = 5
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\Common.ps1')

# Process groups for reporting (membership is by image name; a process that is
# absent in a scenario simply contributes nothing).
$ShellFamily = @(
    'explorer.exe', 'StartMenuExperienceHost.exe', 'ShellExperienceHost.exe', 'SearchHost.exe', 'SearchApp.exe',
    'TextInputHost.exe', 'Widgets.exe', 'WidgetService.exe', 'PhoneExperienceHost.exe', 'ShellHost.exe',
    'ShellAppRuntime.exe', 'LockApp.exe', 'CrossDeviceResume.exe', 'SecurityHealthSystray.exe'
)
$LiminalFamily = @('liminal.exe')

function Summarize($procs, [string[]]$names) {
    $sel = @($procs | Where-Object { $names -contains $_.Name })
    [pscustomobject]@{
        processes     = $sel.Count
        private_ws    = [long](Get-Sum $sel 'PrivateWorkingSet')
        working_set   = [long](Get-Sum $sel 'WorkingSet')
        private_bytes = [long](Get-Sum $sel 'PrivateBytes')
        threads       = [int](Get-Sum $sel 'Threads')
        handles       = [int](Get-Sum $sel 'Handles')
    }
}

$session = [Liminal.Native]::CurrentSession()
Write-Host "measure '$Label': session $session, settle $SettleSeconds s, $Samples x idle $IdleSeconds s"
Start-Sleep -Seconds $SettleSeconds

$samplesOut = @()
for ($i = 1; $i -le $Samples; $i++) {
    $sys0 = [Liminal.Native]::SystemMemory()
    $p0 = Get-ProcSnapshot -Session $session
    $t0 = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $IdleSeconds
    $secs = $t0.Elapsed.TotalSeconds
    $p1 = Get-ProcSnapshot -Session $session -Gui
    $sys1 = [Liminal.Native]::SystemMemory()
    $delta = @(Get-ProcDelta $p0 $p1 $secs)
    $sessionTotals = [pscustomobject]@{
        processes        = @($p1).Count
        private_ws       = [long](Get-Sum $p1 'PrivateWorkingSet')
        working_set      = [long](Get-Sum $p1 'WorkingSet')
        private_bytes    = [long](Get-Sum $p1 'PrivateBytes')
        threads          = [int](Get-Sum $p1 'Threads')
        handles          = [int](Get-Sum $p1 'Handles')
        idle_cpu_ms      = [math]::Round((Get-Sum $delta 'cpu_ms'), 1)
        idle_switches    = [long](Get-Sum $delta 'context_switches')
    }
    $samplesOut += [pscustomobject]@{
        index           = $i
        idle_seconds    = [math]::Round($secs, 2)
        system_before   = $sys0
        system_after    = $sys1
        session         = $sessionTotals
        shell_family    = Summarize $p1 $ShellFamily
        liminal         = Summarize $p1 $LiminalFamily
        processes       = @($delta | Sort-Object private_ws -Descending)
    }
    Write-Host ("  sample {0}: session private WS {1} MiB, commit {2} MiB, available {3} MiB, idle CPU {4} ms, switches {5}" -f $i,
        (ConvertTo-MiB $sessionTotals.private_ws), (ConvertTo-MiB $sys1['CommitTotal']), (ConvertTo-MiB $sys1['PhysicalAvailable']),
        $sessionTotals.idle_cpu_ms, $sessionTotals.idle_switches)
    if ($i -lt $Samples) { Start-Sleep -Seconds $PauseSeconds }
}

$result = [pscustomobject]@{
    label       = $Label
    environment = Get-EnvironmentInfo
    parameters  = [pscustomobject]@{ samples = $Samples; idle_seconds = $IdleSeconds; settle_seconds = $SettleSeconds }
    groups      = [pscustomobject]@{ shell_family = $ShellFamily; liminal = $LiminalFamily }
    samples     = $samplesOut
}
$dir = Split-Path -Parent $OutFile
if ($dir) { New-Item -ItemType Directory -Force $dir | Out-Null }
Save-Json $result $OutFile
Write-Host "written $OutFile"
