<#
.SYNOPSIS
  Shell-mode functional and compatibility test: Liminal as the session shell
  with Explorer stopped. ONLY for Windows Sandbox or a disposable VM.

.DESCRIPTION
  WARNING: this script stops explorer.exe and sets
  HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\AutoRestartShell
  to 0. It refuses to run outside Windows Sandbox unless -DisposableVm is
  given. Never run it on a machine you use.

  Steps (each recorded as passed / failed / not run / unsupported):
   1. stop Explorer; optionally measure the session with no shell (N);
   2. start `liminal --shell` (watchdog + shell child); check shell duties
      (SetShellWindow, SetTaskmanWindow, work area, ready events, startup apps);
   3. compatibility matrix: each app is started through Liminal's own launch
      path (`--exec`), then driven through the real taskbar buttons (click to
      minimize/restore), maximized and closed;
   4. keyboard: Win, Win+R, Alt+F1, Alt+Tab, Ctrl+Shift+Esc, Win+E, Win+D,
      volume key; resolution change; fullscreen window;
   5. idle measurement with Liminal as the shell (C);
   6. recovery: shell crash -> restart, --restart, deliberate --quit,
      repeated crashes -> fallback to Explorer.
  Results: results.json, liminal.log, screenshots and measure-*.json in -OutDir.

.EXAMPLE
  # inside Windows Sandbox (see scripts\sandbox\Run-InSandbox.ps1)
  .\test-shell.ps1 -Exe C:\Liminal\bin\liminal.exe -OutDir C:\Results\shell
#>
param(
    [Parameter(Mandatory)] [string]$Exe,
    [Parameter(Mandatory)] [string]$OutDir,
    [string]$SampleConfig = '',
    [switch]$DisposableVm,
    [switch]$NoShellWindow,
    [int]$IdleSeconds = 30,
    [int]$Samples = 3,
    [switch]$SkipMeasure,
    [switch]$SkipCrashTests
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\Common.ps1')
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$N = [Liminal.Native]

$inSandbox = ($env:USERNAME -eq 'WDAGUtilityAccount')
if (-not $inSandbox -and -not $DisposableVm) {
    throw 'test-shell.ps1 stops Explorer and changes HKLM Winlogon. It runs only inside Windows Sandbox, or with -DisposableVm in a throwaway VM.'
}

New-Item -ItemType Directory -Force $OutDir | Out-Null
$log = Join-Path $OutDir 'liminal.log'
$cfg = Join-Path $OutDir 'liminal.toml'
if (-not $SampleConfig) { $SampleConfig = Join-Path (Split-Path -Parent (Split-Path -Parent $Exe)) 'config\liminal.toml' }
$cfgText = Get-Content -LiteralPath $SampleConfig -Raw
if ($NoShellWindow) { $cfgText = $cfgText -replace 'set_shell_window\s*=\s*true', 'set_shell_window = false' }
Set-Content -LiteralPath $cfg -Value $cfgText -Encoding UTF8
$compat = New-Object System.Collections.Generic.List[object]
$timings = [ordered]@{}

function Shot([string]$name) {
    try { & (Join-Path $PSScriptRoot 'screenshot.ps1') -Path (Join-Path $OutDir "$name.png") | Out-Null } catch { Write-Host "screenshot failed: $_" }
}
function Get-LiminalProcs { @(Get-ProcSnapshot | Where-Object { $_.Name -eq 'liminal.exe' }) }
function Get-LiminalChild([int]$Parent) { @(Get-LiminalProcs | Where-Object { $_.ParentPid -eq $Parent }) | Select-Object -First 1 }
function Get-ExcludedPids { @(@(Get-LiminalProcs | ForEach-Object { $_.Pid }) + $PID) }

# First new, visible, titled top-level window; with -Process only one owned
# by a process whose name matches (a late window of the previous app must
# not be taken for this one).
function Get-NewWindow($Before, [int]$TimeoutMs = 15000, [string]$Process = '') {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $exclude = Get-ExcludedPids
        foreach ($h in $N::TopLevelWindows()) {
            if ($Before -contains $h) { continue }
            if (-not $N::IsWindowVisible($h) -or $N::IsCloaked($h)) { continue }
            if ($N::TitleOf($h) -eq '') { continue }
            if (($N::ExStyle($h) -band 0x80) -ne 0) { continue } # WS_EX_TOOLWINDOW
            if ($exclude -contains $N::PidOf($h)) { continue }
            if ($Process) {
                $name = ''
                try { $name = (Get-Process -Id $N::PidOf($h) -ErrorAction Stop).ProcessName } catch {}
                if ($name -notmatch $Process) { continue }
            }
            return $h
        }
        Start-Sleep -Milliseconds 200
    }
    return [IntPtr]::Zero
}

# Asks Liminal for its state and returns the dump lines written after the request.
function Get-Dump {
    $mark = Get-LogLineCount $log
    Start-Process -FilePath $Exe -ArgumentList '--dump' -Wait
    [void](Wait-LogLine $log 'dump: stats' -From $mark -TimeoutMs 3000)
    Start-Sleep -Milliseconds 200
    return @(Get-Content -LiteralPath $log -Encoding UTF8 | Select-Object -Skip $mark | Where-Object { $_ -match 'dump: ' })
}

function Get-ButtonPoint([IntPtr]$h) {
    $hx = Format-Hwnd $h
    foreach ($l in Get-Dump) {
        if ($l -match ('dump: button ' + [regex]::Escape($hx) + ' (-?\d+),(-?\d+)')) { return @([int]$matches[1], [int]$matches[2]) }
    }
    return $null
}

function Invoke-Exec([string]$File, [string]$Params = '') {
    $a = @('--exec', "`"$File`"")
    if ($Params) { $a += @('--params', "`"$Params`"") }
    $p = Start-Process -FilePath $Exe -ArgumentList $a -PassThru
    if ($p.WaitForExit(30000)) { return $p.ExitCode } else { return 'timeout' }
}

# Like ShellExecute: PATH (and app execution aliases) or App Paths.
function Test-AppAvailable([string]$File) {
    if (Get-Command $File -ErrorAction SilentlyContinue) { return $true }
    foreach ($root in 'HKLM:', 'HKCU:') {
        if (Test-Path "$root\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\$File") { return $true }
    }
    return $false
}

function Test-WorkAreaExcludesBar {
    $bar = $N::FindClass('LiminalTaskbar')
    $tb = $N::WindowRect($bar); $wa = $N::WorkArea()
    return ($wa.Bottom -le $tb.Top -or $wa.Top -ge $tb.Bottom -or $wa.Right -le $tb.Left -or $wa.Left -ge $tb.Right)
}

$env0 = Get-EnvironmentInfo
$wl = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon'
$pre = [pscustomobject]@{
    shell_window_class = $N::ClassOf($N::GetShellWindow())
    explorer_processes = @(Get-Process explorer -ErrorAction SilentlyContinue).Count
    auto_restart_shell = (Get-ItemProperty -Path $wl -Name AutoRestartShell -ErrorAction SilentlyContinue).AutoRestartShell
    winlogon_shell     = (Get-ItemProperty -Path $wl -Name Shell -ErrorAction SilentlyContinue).Shell
    shellappruntime    = Test-Path "$env:windir\System32\ShellAppRuntime.exe"
    calculator_pkg     = [bool](Get-AppxPackage -Name Microsoft.WindowsCalculator -ErrorAction SilentlyContinue)
    no_shell_window    = [bool]$NoShellWindow
}

# ================================================================ 0. control: packaged app with Explorer
# Same launch path as later (liminal --exec), while Explorer is still the
# shell: a failure without Explorer can then be attributed to its absence.
function Test-SettingsOpens([string]$Name) {
    $before = @($N::TopLevelWindows())
    $code = Invoke-Exec 'ms-settings:'
    $w = Get-NewWindow $before 20000 'ApplicationFrameHost|SystemSettings'
    $title = if ($w -ne [IntPtr]::Zero) { $N::TitleOf($w) } else { '' }
    $proc = ''
    if ($w -ne [IntPtr]::Zero) { try { $proc = (Get-Process -Id $N::PidOf($w)).ProcessName } catch {} }
    # An error box from the helper also is a new window: only the app counts.
    $ok = $w -ne [IntPtr]::Zero -and $proc -ne 'liminal' -and $title -ne 'ms-settings:'
    Add-Result $Name $(if ($ok) { 'passed' } else { 'failed' }) "helper exit $code; window '$title' ($proc)"
    if ($w -ne [IntPtr]::Zero) { [void]$N::PostMessageW($w, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
    Start-Sleep -Seconds 2
    # Helpers left waiting on an error box, and the app itself.
    Get-CimInstance Win32_Process -Filter "Name='liminal.exe'" | Where-Object { $_.CommandLine -match '--exec' } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Get-Process SystemSettings -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    return $ok
}
[void](Test-SettingsOpens 'control: Settings (UWP) opens while Explorer is the shell')

# ================================================================ 1. stop Explorer
try {
    Set-ItemProperty -Path $wl -Name AutoRestartShell -Value 0 -Type DWord
    Add-Result 'setup: AutoRestartShell=0 (disposable session only)' passed
} catch { Add-Result 'setup: AutoRestartShell=0 (disposable session only)' failed "$_" }
Get-Process explorer -ErrorAction SilentlyContinue | Stop-Process -Force
$gone = Wait-Until { @(Get-Process explorer -ErrorAction SilentlyContinue).Count -eq 0 -and $N::FindClass('Shell_TrayWnd') -eq [IntPtr]::Zero } -TimeoutMs 10000
Start-Sleep -Seconds 3
if (-not $gone -or @(Get-Process explorer -ErrorAction SilentlyContinue).Count -gt 0) {
    Add-Result 'setup: Explorer stopped and stays stopped' failed 'Explorer is running again'
    Save-Json ([pscustomobject]@{ environment = $env0; pre = $pre; results = Get-Results }) (Join-Path $OutDir 'results.json')
    exit 1
}
$sw0 = $N::GetShellWindow()
Add-Result 'setup: Explorer stopped and stays stopped' passed ("GetShellWindow after: '{0}'" -f $N::ClassOf($sw0))

if (-not $SkipMeasure) {
    & (Join-Path $PSScriptRoot 'measure.ps1') -Label 'N-no-shell' -OutFile (Join-Path $OutDir 'measure-N.json') -Samples $Samples -IdleSeconds $IdleSeconds -SettleSeconds 10
}

# ================================================================ 2. start the shell
$t0 = [Diagnostics.Stopwatch]::StartNew()
$wd = Start-Process -FilePath $Exe -ArgumentList '--shell', '--config', "`"$cfg`"", '--log', "`"$log`"" -PassThru
$null = $wd.Handle # keep the handle so ExitCode is readable later
$ready = Wait-LogLine $log 'startup complete' -TimeoutMs 20000
$timings['shell_start_to_ready_ms'] = $t0.ElapsedMilliseconds
$bar = $N::FindClass('LiminalTaskbar'); $desk = $N::FindClass('LiminalDesktop')
if ($ready -and $N::IsWindowVisible($bar) -and $N::IsWindowVisible($desk)) {
    Add-Result 'shell: starts (watchdog + shell), desktop and taskbar visible' passed "ready after ~$($timings['shell_start_to_ready_ms']) ms"
} else {
    Add-Result 'shell: starts (watchdog + shell), desktop and taskbar visible' failed
    Start-Process explorer.exe
    Save-Json ([pscustomobject]@{ environment = $env0; pre = $pre; results = Get-Results }) (Join-Path $OutDir 'results.json')
    exit 1
}
$child = Get-LiminalChild $wd.Id
Add-Result 'shell: watchdog supervises a shell child' $(if ($child) { 'passed' } else { 'failed' }) $(if ($child) { "watchdog $($wd.Id), shell $($child.Pid)" } else { '' })
Shot 'shell-start'

$logText = Get-Content -LiteralPath $log -Raw -Encoding UTF8
if ($NoShellWindow) {
    Add-Result 'shell: SetShellWindow skipped by configuration' $(if ($logText -notmatch 'SetShellWindow:') { 'passed' } else { 'failed' })
} else {
    $isShell = $N::GetShellWindow() -eq $desk
    Add-Result 'shell: desktop registered as shell window (SetShellWindow)' $(if ($logText -match 'SetShellWindow: true' -and $isShell) { 'passed' } else { 'failed' }) "GetShellWindow = '$($N::ClassOf($N::GetShellWindow()))'"
}
Add-Result 'shell: taskman window registered (SetTaskmanWindow)' $(if ($logText -match 'SetTaskmanWindow: true') { 'passed' } else { 'failed' })
Add-Result 'shell: minimized windows hidden (ARW_HIDE)' $(if ($logText -match 'ARW_HIDE: true') { 'passed' } else { 'failed' })
Add-Result 'shell: work area excludes the taskbar' $(if (Test-WorkAreaExcludesBar) { 'passed' } else { 'failed' })
$readyEvents = @([regex]::Matches($logText, 'ready event "([^"]+)": (set true|not present)') | ForEach-Object { $_.Groups[1].Value + '=' + $_.Groups[2].Value })
Add-Result 'shell: ready events signalled' $(if ($logText -match 'ready event .*set true') { 'passed' } else { 'failed' }) ($readyEvents -join '; ')
Add-Result 'shell: startup apps runner (runonce /AlternateShellStartup)' $(if ($logText -match 'startup apps: .*-> true') { 'passed' } else { 'failed' })

# ================================================================ 3. compatibility matrix
# Processes present before the tests: anything else still running before the
# C measurement was left behind by them (browsers keep background processes)
# and is stopped, so that C differs from N by Liminal only.
$session = [Liminal.Native]::CurrentSession()
$pidsBeforeCompat = @(Get-ProcSnapshot -Session $session | ForEach-Object { $_.Pid })
$apps = @(
    @{ name = 'Notepad'; file = 'notepad.exe' },
    @{ name = 'Command Prompt'; file = 'cmd.exe'; process = 'cmd|conhost|WindowsTerminal|OpenConsole' },
    @{ name = 'Windows PowerShell'; file = 'powershell.exe'; process = 'powershell|conhost|WindowsTerminal|OpenConsole' },
    @{ name = 'Task Manager'; file = 'taskmgr.exe'; process = '^Taskmgr$' },
    @{ name = 'Control Panel'; file = 'control.exe'; process = '^explorer$' },
    @{ name = 'Registry Editor'; file = 'regedit.exe'; process = '^regedit$' },
    @{ name = 'File Explorer (folder window)'; file = 'explorer.exe'; params = 'C:\Windows'; explorer = $true; process = '^explorer$' },
    @{ name = 'Microsoft Edge'; file = 'msedge.exe'; params = '--no-first-run about:blank'; process = '^msedge$'; timeout = 60000 },
    @{ name = 'Settings (UWP)'; file = 'ms-settings:'; uri = $true; process = 'ApplicationFrameHost|SystemSettings' },
    @{ name = 'Calculator (UWP)'; file = 'calc.exe'; package = 'Microsoft.WindowsCalculator'; process = 'ApplicationFrameHost|Calculator' },
    @{ name = 'Paint'; file = 'mspaint.exe'; process = 'mspaint|Paint' },
    @{ name = 'Windows Terminal'; file = 'wt.exe'; process = 'WindowsTerminal' }
)
# StrictMode in Windows PowerShell 5.1 rejects reading a missing hashtable key
# as a property: give every entry every optional key.
foreach ($app in $apps) {
    foreach ($k in 'params', 'uri', 'package', 'explorer', 'process') { if (-not $app.ContainsKey($k)) { $app[$k] = $null } }
    if (-not $app.ContainsKey('timeout')) { $app['timeout'] = 20000 }
}
foreach ($app in $apps) {
    $row = [ordered]@{ app = $app.name; file = $app.file; status = 'failed'; launched = $false; listed = $false; click_minimize = $false; click_restore = $false; maximize = $false; close = $false; removed = $false; ms_to_window = $null; process = ''; class = ''; note = '' }
    $missing = (-not $app.uri -and -not (Test-AppAvailable $app.file)) -or
        ($app.package -and -not (Get-AppxPackage -Name $app.package -ErrorAction SilentlyContinue))
    if ($missing) {
        $row.status = 'unsupported'; $row.note = 'not installed in this image'
        $compat.Add([pscustomobject]$row); Add-Result "compat: $($app.name)" unsupported $row.note; continue
    }
    $before = @($N::TopLevelWindows())
    $mark = Get-LogLineCount $log
    $t = [Diagnostics.Stopwatch]::StartNew()
    $code = Invoke-Exec $app.file $app.params
    $w = Get-NewWindow $before $app.timeout $app.process
    if ($w -eq [IntPtr]::Zero) {
        $row.note = "no window within $($app.timeout / 1000) s (helper exit $code)"
        $compat.Add([pscustomobject]$row); Add-Result "compat: $($app.name)" failed $row.note; continue
    }
    $row.launched = $true; $row.ms_to_window = $t.ElapsedMilliseconds
    $row.class = $N::ClassOf($w)
    try { $row.process = (Get-Process -Id $N::PidOf($w)).ProcessName } catch {}
    $hx = Format-Hwnd $w
    if ($app.explorer) {
        Start-Sleep -Seconds 2
        if ($N::FindClass('Shell_TrayWnd') -ne [IntPtr]::Zero) { $row.note = 'Explorer started its own taskbar/desktop (took over as shell)' }
    }
    $row.listed = [bool](Wait-LogLine $log ('tasks: .*' + [regex]::Escape($hx)) -From $mark -TimeoutMs 5000)
    # Taskbar clicks: foreground task -> minimize; minimized task -> restore.
    [void]$N::SetForegroundWindow($w); Start-Sleep -Milliseconds 400
    $pt = Get-ButtonPoint $w
    if ($pt) {
        $N::Click($pt[0], $pt[1], $false)
        $row.click_minimize = Wait-Until { $N::IsIconic($w) } -TimeoutMs 3000
        $N::Click($pt[0], $pt[1], $false)
        $row.click_restore = Wait-Until { -not $N::IsIconic($w) -and $N::GetForegroundWindow() -eq $w } -TimeoutMs 3000
    } else { $row.note += ' no taskbar button found;' }
    [void]$N::ShowWindow($w, 3); Start-Sleep -Milliseconds 700
    $r = $N::WindowRect($w); $wa = $N::WorkArea()
    $row.maximize = $N::IsZoomed($w) -and ($r.Bottom -le $wa.Bottom + 16) -and ($r.Top -ge $wa.Top - 16)
    [void]$N::ShowWindow($w, 9); Start-Sleep -Milliseconds 300
    $appPid = $N::PidOf($w)
    [void]$N::PostMessageW($w, 0x0112, [IntPtr]0xF060, [IntPtr]::Zero) # WM_SYSCOMMAND SC_CLOSE (Liminal's close)
    $row.close = Wait-Until { -not $N::IsWindow($w) -or -not $N::IsWindowVisible($w) } -TimeoutMs 8000
    if (-not $row.close) { try { Stop-Process -Id $appPid -Force } catch {} ; Start-Sleep -Milliseconds 500 }
    Start-Sleep -Milliseconds 500
    $row.removed = -not ((Get-Dump) -match ('dump: task ' + [regex]::Escape($hx)))
    if ($app.explorer) {
        # Leave no Explorer behind: it would take over the session.
        Get-Process explorer -ErrorAction SilentlyContinue | Stop-Process -Force
        Start-Sleep -Seconds 1
    }
    $ok = $row.launched -and $row.listed -and $row.click_minimize -and $row.click_restore -and $row.maximize -and $row.close -and $row.removed -and -not $row.note
    $row.status = $(if ($ok) { 'passed' } else { 'failed' })
    $compat.Add([pscustomobject]$row)
    $flags = 'launched={0} listed={1} click-min={2} click-restore={3} max={4} close={5} removed={6} {7}ms {8}' -f $row.launched, $row.listed, $row.click_minimize, $row.click_restore, $row.maximize, $row.close, $row.removed, $row.ms_to_window, $row.note
    Add-Result "compat: $($app.name)" $row.status $flags
}
Shot 'shell-after-compat'
# A failed activation leaves the helper waiting on its error box.
Get-CimInstance Win32_Process -Filter "Name='liminal.exe'" | Where-Object { $_.CommandLine -match '--exec' } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }


# ================================================================ 4. keyboard and system
$launcher = $N::FindClass('LiminalLauncher')
function Test-LauncherKey([string]$Name, [byte[]]$Keys, [string]$ExpectLog = '') {
    $mark = Get-LogLineCount $log
    $N::Chord($Keys)
    $shown = Wait-Until { $N::IsWindowVisible($launcher) } -TimeoutMs 2000
    $logOk = (-not $ExpectLog) -or [bool](Wait-LogLine $log $ExpectLog -From $mark -TimeoutMs 1000)
    Start-Sleep -Milliseconds 300
    $focus = $N::GetForegroundWindow() -eq $launcher
    if ($shown) { $N::Chord(0x1B); [void](Wait-Until { -not $N::IsWindowVisible($launcher) } -TimeoutMs 2000) }
    Add-Result $Name $(if ($shown -and $focus -and $logOk) { 'passed' } else { 'failed' }) "visible=$shown focus=$focus"
}
Test-LauncherKey 'keys: Win opens the launcher (taskman window)' @(0x5B)
Test-LauncherKey 'keys: Win+R opens the launcher in command mode' @(0x5B, 0x52) 'ShowLauncher \{ command: true \}'
Test-LauncherKey 'keys: Alt+F1 opens the launcher' @(0x12, 0x70)

# Alt+Tab between two windows
$before = @($N::TopLevelWindows()); [void](Invoke-Exec 'powershell.exe'); $w1 = Get-NewWindow $before 10000
$before = @($N::TopLevelWindows()); [void](Invoke-Exec 'cmd.exe'); $w2 = Get-NewWindow $before 10000
if ($w1 -ne [IntPtr]::Zero -and $w2 -ne [IntPtr]::Zero) {
    [void]$N::SetForegroundWindow($w1); Start-Sleep -Milliseconds 500
    [void]$N::SetForegroundWindow($w2); Start-Sleep -Milliseconds 500
    $N::Chord(0x12, 0x09); Start-Sleep -Milliseconds 800
    $fg = $N::GetForegroundWindow()
    Add-Result 'keys: Alt+Tab switches windows' $(if ($fg -eq $w1) { 'passed' } else { 'failed' }) ("foreground '{0}'" -f $N::ClassOf($fg))
    foreach ($w in @($w1, $w2)) { [void]$N::PostMessageW($w, 0x0112, [IntPtr]0xF060, [IntPtr]::Zero) }
    Start-Sleep -Seconds 1
} else { Add-Result 'keys: Alt+Tab switches windows' 'not run' 'test windows did not open' }

$tm0 = @(Get-Process taskmgr -ErrorAction SilentlyContinue).Count
$N::Chord(0x11, 0x10, 0x1B)
$tmOk = Wait-Until { @(Get-Process taskmgr -ErrorAction SilentlyContinue).Count -gt $tm0 } -TimeoutMs 5000
Add-Result 'keys: Ctrl+Shift+Esc starts Task Manager' $(if ($tmOk) { 'passed' } else { 'failed' })
Get-Process taskmgr -ErrorAction SilentlyContinue | Stop-Process -Force

$before = @($N::TopLevelWindows())
$N::Chord(0x5B, 0x45) # Win+E
$we = Get-NewWindow $before 5000
Add-Result 'keys: Win+E opens File Explorer' $(if ($we -ne [IntPtr]::Zero) { 'passed' } else { 'unsupported' }) $(if ($we -eq [IntPtr]::Zero) { 'Explorer hotkey; not implemented by Liminal' } else { '' })
if ($we -ne [IntPtr]::Zero) { Get-Process explorer -ErrorAction SilentlyContinue | Stop-Process -Force }

$mark = Get-LogLineCount $log
$N::Chord(0xAF) # VK_VOLUME_UP
$app = Wait-LogLine $log 'appcommand' -From $mark -TimeoutMs 2000
Add-Result 'keys: volume keys' unsupported $(if ($app) { 'HSHELL_APPCOMMAND received; volume change not implemented (Explorer applies it)' } else { 'no HSHELL_APPCOMMAND received' })

Add-Result 'system: Ctrl+Alt+Del -> Task Manager' 'not run' 'secure attention sequence cannot be synthesized; manual check (docs/RECOVERY.md)'
Add-Result 'system: lock / unlock' 'not run' 'manual check (locking a sandbox leaves it locked)'
Add-Result 'system: sleep / resume' unsupported 'not available in Windows Sandbox'
Add-Result 'system: multi-monitor' unsupported 'single virtual display in Windows Sandbox'
Add-Result 'system: DPI change' 'not run' 'needs sign-out or display settings UI; manual check'

# Resolution change
$orig = $N::DisplayMode()
$target = if ($orig[0] -ne 1280) { @(1280, 720) } else { @(1024, 768) }
$mark = Get-LogLineCount $log
$rc = $N::SetDisplayMode($target[0], $target[1])
Start-Sleep -Milliseconds 500
$now = $N::DisplayMode()
if ($rc -ne 0) {
    Add-Result 'system: resolution change' unsupported "ChangeDisplaySettings returned $rc"
} elseif ($now[0] -ne $target[0]) {
    Add-Result 'system: resolution change' unsupported ("the display stayed at {0}x{1} (ChangeDisplaySettings reported success; the Sandbox display ignores mode changes)" -f $now[0], $now[1])
} else {
    $placed = Wait-LogLine $log ('taskbar placed RECT \{ left: 0, top: \d+, right: ' + $target[0]) -From $mark -TimeoutMs 5000
    Start-Sleep -Milliseconds 500
    $ok1 = [bool]$placed -and (Test-WorkAreaExcludesBar) -and ($N::WorkArea().Right -eq $target[0])
    Shot 'shell-resolution'
    $mark = Get-LogLineCount $log
    [void]$N::SetDisplayMode($orig[0], $orig[1])
    $back = Wait-LogLine $log ('taskbar placed RECT \{ left: 0, top: \d+, right: ' + $orig[0]) -From $mark -TimeoutMs 5000
    Start-Sleep -Milliseconds 500
    $ok2 = [bool]$back -and (Test-WorkAreaExcludesBar)
    Add-Result 'system: resolution change' $(if ($ok1 -and $ok2) { 'passed' } else { 'failed' }) ("{0}x{1} -> {2}x{3} -> back: placed={4}/{5}" -f $orig[0], $orig[1], $target[0], $target[1], [bool]$placed, [bool]$back)
}

# Fullscreen window
$form = New-Object System.Windows.Forms.Form
$form.FormBorderStyle = 'None'; $form.StartPosition = 'Manual'
$form.Bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $form.Text = 'Liminal fullscreen probe'
$mark = Get-LogLineCount $log
$form.Show(); $form.Activate()
$sw = [Diagnostics.Stopwatch]::StartNew()
while ($sw.ElapsedMilliseconds -lt 1500) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 30 }
$fs = Wait-LogLine $log 'fullscreen app on taskbar monitor: true' -From $mark -TimeoutMs 1000
$topmost = ($N::ExStyle($bar) -band 0x8) -ne 0
$zf = $N::ZIndex($form.Handle); $zb = $N::ZIndex($bar)
if ($N::GetForegroundWindow() -ne $form.Handle) { Add-Result 'system: fullscreen window covers the taskbar' 'not run' 'probe did not get the foreground' }
else { Add-Result 'system: fullscreen window covers the taskbar' $(if ($fs -and -not $topmost -and $zf -lt $zb) { 'passed' } else { 'failed' }) "log=$([bool]$fs) topmost=$topmost z form=$zf bar=$zb" }
$form.Close(); $form.Dispose(); Start-Sleep -Milliseconds 700
Add-Result 'system: taskbar topmost again after fullscreen' $(if (($N::ExStyle($bar) -band 0x8) -ne 0) { 'passed' } else { 'failed' })

# ---------------------------------------------------------------- experiment: ShellAppRuntime
# Does ShellAppRuntime.exe (the shell-app host Windows ships for custom
# shells) make packaged apps activate without Explorer, and what happens to
# the Windows key while it runs? Run after the key tests so they are clean.
function Format-Taskman { $h = $N::TaskmanWindow(); if ($h -eq [IntPtr]::Zero) { 'none' } else { '{0} ({1})' -f $N::ClassOf($h), (Get-Process -Id $N::PidOf($h) -ErrorAction SilentlyContinue).ProcessName } }
$settingsRow = @($compat | Where-Object { $_.app -eq 'Settings (UWP)' }) | Select-Object -First 1
$sar = Join-Path $env:windir 'System32\ShellAppRuntime.exe'
if (-not $settingsRow -or $settingsRow.status -eq 'passed') {
    Add-Result 'experiment: Settings (UWP) after starting ShellAppRuntime.exe' 'not run' 'Settings did not fail without it'
} elseif (-not (Test-Path $sar)) {
    Add-Result 'experiment: Settings (UWP) after starting ShellAppRuntime.exe' unsupported 'ShellAppRuntime.exe not present in this image'
} else {
    $tmBefore = Format-Taskman
    $sarProc = Start-Process -FilePath $sar -PassThru
    Start-Sleep -Seconds 5
    $alive = -not $sarProc.HasExited
    Add-Result 'experiment: ShellAppRuntime.exe keeps running next to Liminal' $(if ($alive) { 'passed' } else { 'failed' }) $(if ($alive) { "taskman window before: $tmBefore, now: $(Format-Taskman)" } else { "exited with $($sarProc.ExitCode)" })
    [void](Test-SettingsOpens 'experiment: Settings (UWP) after starting ShellAppRuntime.exe')
    if ($alive) { Test-LauncherKey 'experiment: Win key with ShellAppRuntime.exe running' @(0x5B) }
    Shot 'shell-shellappruntime'
    Get-Process ShellAppRuntime -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
    if ($alive) { Test-LauncherKey 'experiment: Win key after ShellAppRuntime.exe was stopped' @(0x5B); Write-Host "taskman window: $(Format-Taskman)" }
}

# ================================================================ 5. idle measurement (C)
$keep = @(@(Get-LiminalProcs | Where-Object { $_.ParentPid -eq $wd.Id -or $_.Pid -eq $wd.Id } | ForEach-Object { $_.Pid }) + $PID + $pidsBeforeCompat)
$left = @(Get-ProcSnapshot -Session $session | Where-Object { $keep -notcontains $_.Pid -and $_.Name -ne 'conhost.exe' })
$left | ForEach-Object { Stop-Process -Id $_.Pid -Force -ErrorAction SilentlyContinue }
$leftNames = ($left | Group-Object Name | ForEach-Object { '{0} x{1}' -f $_.Name, $_.Count }) -join ', '
Add-Result 'cleanup: processes left by the tests stopped before measuring C' passed $(if ($leftNames) { $leftNames } else { 'none' })
if (-not $SkipMeasure) {
    & (Join-Path $PSScriptRoot 'measure.ps1') -Label 'C-liminal-shell' -OutFile (Join-Path $OutDir 'measure-C.json') -Samples $Samples -IdleSeconds $IdleSeconds -SettleSeconds 15
}
$dump = Get-Dump
$stats = @($dump | Where-Object { $_ -match 'dump: stats' }) | Select-Object -Last 1

# ================================================================ 6. recovery
if (-not $SkipCrashTests) {
    # a) crash of the shell process -> watchdog restarts it
    $c0 = Get-LiminalChild $wd.Id
    $mark = Get-LogLineCount $log
    $t = [Diagnostics.Stopwatch]::StartNew()
    Stop-Process -Id $c0.Pid -Force
    $back = Wait-LogLine $log 'startup complete' -From $mark -TimeoutMs 10000
    $timings['crash_to_ready_ms'] = $t.ElapsedMilliseconds
    $c1 = Get-LiminalChild $wd.Id
    $ok = $back -and $c1 -and $c1.Pid -ne $c0.Pid -and $N::IsWindowVisible($N::FindClass('LiminalTaskbar'))
    Add-Result 'recovery: killed shell is restarted by the watchdog' $(if ($ok) { 'passed' } else { 'failed' }) "~$($timings['crash_to_ready_ms']) ms (includes the 1.5 s restart delay)"
    # The startup-apps line follows 'startup complete' (posted message): wait for it.
    $line = Wait-LogLine $log 'startup apps: ' -From $mark -TimeoutMs 5000
    $noStartup = [bool]$line -and ($line -match 'startup apps: skipped')
    Add-Result 'recovery: restarted shell does not rerun startup apps' $(if ($noStartup) { 'passed' } else { 'failed' })

    # b) --restart -> exit code 3 -> immediate restart
    $mark = Get-LogLineCount $log
    $t = [Diagnostics.Stopwatch]::StartNew()
    Start-Process -FilePath $Exe -ArgumentList '--restart' -Wait
    $back = Wait-LogLine $log 'startup complete' -From $mark -TimeoutMs 10000
    $timings['restart_to_ready_ms'] = $t.ElapsedMilliseconds
    Add-Result 'recovery: --restart restarts the shell' $(if ($back) { 'passed' } else { 'failed' }) "~$($timings['restart_to_ready_ms']) ms"

    # c) deliberate exit: both processes end, no fallback
    Start-Process -FilePath $Exe -ArgumentList '--quit' -Wait
    $ended = Wait-Until { @(Get-LiminalProcs).Count -eq 0 } -TimeoutMs 8000
    Start-Sleep -Seconds 2
    $noFallback = @(Get-Process explorer -ErrorAction SilentlyContinue).Count -eq 0
    Add-Result 'recovery: --quit ends shell and watchdog without fallback' $(if ($ended -and $noFallback) { 'passed' } else { 'failed' }) "watchdog exit code $(if ($wd.HasExited) { $wd.ExitCode } else { 'running' })"

    # d) repeated crashes -> fallback (Explorer)
    $wd = Start-Process -FilePath $Exe -ArgumentList '--shell', '--config', "`"$cfg`"", '--log', "`"$log`"" -PassThru
$null = $wd.Handle # keep the handle so ExitCode is readable later
    [void](Wait-LogLine $log 'startup complete' -From (Get-LogLineCount $log) -TimeoutMs 15000)
    Start-Sleep -Seconds 2
    for ($i = 1; $i -le 3; $i++) {
        $c = Get-LiminalChild $wd.Id
        if (-not $c) { break }
        $mark = Get-LogLineCount $log
        Stop-Process -Id $c.Pid -Force
        if ($i -lt 3) { [void](Wait-LogLine $log 'startup complete' -From $mark -TimeoutMs 10000); Start-Sleep -Milliseconds 500 }
    }
    $fallback = Wait-Until { $N::FindClass('Shell_TrayWnd') -ne [IntPtr]::Zero } -TimeoutMs 20000
    $wdGone = Wait-Until { $wd.HasExited } -TimeoutMs 5000
    Add-Result 'recovery: 3 crashes in 60 s start the fallback shell (Explorer)' $(if ($fallback -and $wdGone) { 'passed' } else { 'failed' }) "Shell_TrayWnd=$fallback watchdog exited=$wdGone"
    Shot 'shell-fallback'
} else {
    Start-Process -FilePath $Exe -ArgumentList '--quit' -Wait
    [void](Wait-Until { @(Get-LiminalProcs).Count -eq 0 } -TimeoutMs 8000)
    Start-Process explorer.exe
}

$bugs = @(Select-String -LiteralPath $log -Pattern 'BUG|panic' -ErrorAction SilentlyContinue)
Add-Result 'log: no BUG/panic lines' $(if ($bugs.Count -eq 0) { 'passed' } else { 'failed' }) $(if ($bugs.Count) { $bugs[0].Line } else { '' })

Save-Json ([pscustomobject]@{
        environment = $env0
        pre         = $pre
        exe_bytes   = (Get-Item $Exe).Length
        timings     = [pscustomobject]$timings
        wakeups     = [string]$stats
        compat      = $compat.ToArray()
        results     = Get-Results
    }) (Join-Path $OutDir 'results.json')
$failed = @((Get-Results) | Where-Object { $_.status -eq 'failed' }).Count
Write-Host "`nresults: $OutDir\results.json ($failed failed)"
exit ([int]($failed -gt 0))
