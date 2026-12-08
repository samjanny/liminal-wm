# Shared helpers for the Liminal test and measurement scripts.
# Dot-source: . "$PSScriptRoot\lib\Common.ps1"
# Compatible with Windows PowerShell 5.1 (Windows Sandbox) and PowerShell 7.

Set-StrictMode -Version 2
if (-not ('Liminal.Native' -as [type])) {
    Add-Type -Path (Join-Path $PSScriptRoot 'Native.cs')
}

[void][Liminal.Native]::MakeDpiAware()
$script:Results = New-Object System.Collections.Generic.List[object]

function Add-Result {
    param(
        [Parameter(Mandatory)] [string]$Name,
        [Parameter(Mandatory)] [ValidateSet('passed', 'failed', 'not run', 'unsupported')] [string]$Status,
        [string]$Detail = ''
    )
    $script:Results.Add([pscustomobject]@{ test = $Name; status = $Status; detail = $Detail })
    $color = @{ 'passed' = 'Green'; 'failed' = 'Red'; 'not run' = 'Yellow'; 'unsupported' = 'DarkYellow' }[$Status]
    Write-Host ("[{0,-11}] {1}  {2}" -f $Status, $Name, $Detail) -ForegroundColor $color
}

function Get-Results { return , $script:Results.ToArray() }

# Waits until a line matching $Pattern appears in the log after line $From.
# Returns the matching line, or $null on timeout.
function Wait-LogLine {
    param([string]$Path, [string]$Pattern, [int]$From = 0, [int]$TimeoutMs = 5000)
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        if (Test-Path $Path) {
            $lines = @(Get-Content -LiteralPath $Path -Encoding UTF8 -ErrorAction SilentlyContinue)
            for ($i = $From; $i -lt $lines.Count; $i++) {
                if ($lines[$i] -match $Pattern) { return $lines[$i] }
            }
        }
        Start-Sleep -Milliseconds 100
    }
    return $null
}

function Get-LogLineCount([string]$Path) {
    if (-not (Test-Path $Path)) { return 0 }
    return @(Get-Content -LiteralPath $Path -Encoding UTF8).Count
}

function Wait-Until {
    param([scriptblock]$Condition, [int]$TimeoutMs = 5000)
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        if (& $Condition) { return $true }
        Start-Sleep -Milliseconds 100
    }
    return [bool](& $Condition)
}

function Format-Hwnd([IntPtr]$h) { return ('0x{0:x}' -f $h.ToInt64()) }

# One snapshot of every process (optionally only one session), as objects.
function Get-ProcSnapshot {
    param([int]$Session = -1, [switch]$Gui)
    $all = [Liminal.Native]::Processes([bool]$Gui)
    if ($Session -ge 0) { $all = @($all | Where-Object { $_.SessionId -eq $Session }) }
    return $all
}

# CPU and wakeup deltas between two snapshots of the same process set.
function Get-ProcDelta {
    param($Before, $After, [double]$Seconds)
    $map = @{}
    foreach ($p in $Before) { $map["$($p.Pid)/$($p.CreateTime)"] = $p }
    foreach ($a in $After) {
        $b = $map["$($a.Pid)/$($a.CreateTime)"]
        if ($null -eq $b) { continue }
        [pscustomobject]@{
            name               = $a.Name
            pid                = $a.Pid
            cpu_ms             = [math]::Round((($a.UserTime100ns + $a.KernelTime100ns) - ($b.UserTime100ns + $b.KernelTime100ns)) / 10000.0, 2)
            cycles             = $a.CycleTime - $b.CycleTime
            context_switches   = [Liminal.Native]::SwitchDelta($b, $a)
            switches_per_sec   = [math]::Round([Liminal.Native]::SwitchDelta($b, $a) / $Seconds, 2)
            private_ws         = $a.PrivateWorkingSet
            working_set        = $a.WorkingSet
            private_bytes      = $a.PrivateBytes
            threads            = $a.Threads
            handles            = $a.Handles
            gdi                = $a.GdiObjects
            user               = $a.UserObjects
        }
    }
}

function ConvertTo-MiB([long]$b) { return [math]::Round($b / 1MB, 2) }

# Sum of a numeric property (Measure-Object returns no Sum for empty input
# under strict mode).
function Get-Sum($Items, [string]$Property) {
    $t = 0.0
    foreach ($i in @($Items)) { if ($null -ne $i) { $t += [double]$i.$Property } }
    return $t
}

function Save-Json($Object, [string]$Path) {
    $Object | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $Path -Encoding UTF8
}

function Get-EnvironmentInfo {
    $os = Get-CimInstance Win32_OperatingSystem
    $cs = Get-CimInstance Win32_ComputerSystem
    [pscustomobject]@{
        timestamp      = (Get-Date).ToString('o')
        os_caption     = $os.Caption
        os_build       = $os.BuildNumber
        os_version     = $os.Version
        locale         = (Get-Culture).Name
        ram_bytes      = [long]$cs.TotalPhysicalMemory
        logical_cpus   = [int]$cs.NumberOfLogicalProcessors
        model          = $cs.Model
        is_sandbox     = ($env:USERNAME -eq 'WDAGUtilityAccount')
        powershell     = $PSVersionTable.PSVersion.ToString()
        elevated       = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
        shell_window   = [Liminal.Native]::ClassOf([Liminal.Native]::GetShellWindow())
        explorer_count = @(Get-Process explorer -ErrorAction SilentlyContinue).Count
    }
}
