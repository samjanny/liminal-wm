<#
.SYNOPSIS
  Automated functional test of `liminal.exe --preview` on the interactive
  desktop (Explorer stays the shell; no system or registry changes).

.DESCRIPTION
  Starts Liminal with a log file, then drives a test application (Notepad by
  default) and checks Liminal's reaction through its log and through Win32
  queries: task appears, title updates, activation marker, minimize/restore,
  maximize inside the work area, close, launcher toggle, desktop z-order,
  fullscreen handling, clean exit (appbar released), idle CPU and memory.

  It moves focus and opens/closes windows: do not type while it runs (~40 s).

.EXAMPLE
  .\scripts\test-preview.ps1 -Exe .\target\release\liminal.exe -OutDir .\benchmarks\tmp\preview
#>
param(
    [string]$Exe = (Join-Path $PSScriptRoot '..\target\release\liminal.exe'),
    [string]$OutDir = (Join-Path $PSScriptRoot ('..\benchmarks\tmp\preview-' + (Get-Date -Format 'yyyyMMdd-HHmmss'))),
    [string]$TestApp = 'notepad.exe',
    [int]$IdleSeconds = 20,
    [switch]$Screenshots,
    # Press Alt+F1 with synthetic input to test the real hotkey path. Off by
    # default on a host: synthetic input interferes with the user's typing and
    # is what antivirus heuristics watch. The Sandbox runner turns it on.
    [switch]$SyntheticInput
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\Common.ps1')
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

$Exe = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$log = Join-Path $OutDir 'liminal.log'
$N = [Liminal.Native]

function Shot([string]$name) {
    if ($Screenshots) { & (Join-Path $PSScriptRoot 'screenshot.ps1') -Path (Join-Path $OutDir "$name.png") | Out-Null }
}

if (Get-Process liminal -ErrorAction SilentlyContinue) { throw 'liminal.exe is already running; quit it first (liminal --quit).' }

$workBefore = $N::WorkArea()
$env0 = Get-EnvironmentInfo

# ---------------------------------------------------------------- start
$sw = [Diagnostics.Stopwatch]::StartNew()
$proc = Start-Process -FilePath $Exe -ArgumentList '--preview', '--log', "`"$log`"" -PassThru
$ready = Wait-LogLine $log 'startup complete' -TimeoutMs 10000
$startMs = $sw.ElapsedMilliseconds
$taskbar = $N::FindClass('LiminalTaskbar')
$desktop = $N::FindClass('LiminalDesktop')
if ($ready -and $taskbar -ne [IntPtr]::Zero -and $N::IsWindowVisible($taskbar)) {
    Add-Result 'start: taskbar visible' passed "startup-complete after ~$startMs ms (includes polling granularity 100 ms)"
} else {
    Add-Result 'start: taskbar visible' failed 'no taskbar window or no startup line'
    & $Exe --quit; exit 1
}
if ($desktop -ne [IntPtr]::Zero -and $N::IsWindowVisible($desktop)) { Add-Result 'start: desktop window visible' passed } else { Add-Result 'start: desktop window visible' failed }
$tb = $N::WindowRect($taskbar)
$wa = $N::WorkArea()
if ($wa.Bottom -le $tb.Top -or $wa.Top -ge $tb.Bottom -or $wa.Right -le $tb.Left -or $wa.Left -ge $tb.Right) {
    Add-Result 'appbar: work area excludes the taskbar' passed ("work area {0},{1}-{2},{3}; bar {4},{5}-{6},{7}" -f $wa.Left, $wa.Top, $wa.Right, $wa.Bottom, $tb.Left, $tb.Top, $tb.Right, $tb.Bottom)
} else {
    Add-Result 'appbar: work area excludes the taskbar' failed ("work area {0},{1}-{2},{3}; bar {4},{5}-{6},{7}" -f $wa.Left, $wa.Top, $wa.Right, $wa.Bottom, $tb.Left, $tb.Top, $tb.Right, $tb.Bottom)
}
Shot 'start'

# ---------------------------------------------------------------- desktop z-order
$order = $N::TopLevelWindows()
$progman = $N::GetShellWindow()
$iDesk = $order.IndexOf($desktop); $iProg = $order.IndexOf($progman)
if ($progman -ne [IntPtr]::Zero -and $iDesk -ge 0 -and $iDesk -lt $iProg) {
    Add-Result 'desktop: above Explorer desktop (Progman)' passed "z $iDesk < $iProg"
} else {
    Add-Result 'desktop: above Explorer desktop (Progman)' failed "z desktop=$iDesk progman=$iProg"
}

# ---------------------------------------------------------------- test app appears
$before = @($N::TopLevelWindows())
$mark = Get-LogLineCount $log
if (Get-Command $TestApp -ErrorAction SilentlyContinue) {
    $app = Start-Process $TestApp -PassThru
} else {
    # Windows Sandbox images may lack Notepad: use a plain window owned by a
    # separate process instead (a WinForms form hosted by Windows PowerShell).
    # The first ShowWindow of a process started hidden is forced hidden
    # (STARTUPINFO), hence show / hide / show.
    Write-Host "$TestApp not found; using a WinForms test window"
    $code = "Add-Type -AssemblyName System.Windows.Forms; `$f = New-Object System.Windows.Forms.Form; `$f.Text = 'Liminal test window'; `$f.Show(); `$f.Hide(); [System.Windows.Forms.Application]::Run(`$f)"
    $app = Start-Process powershell.exe -ArgumentList '-NoProfile', '-Command', $code -WindowStyle Hidden -PassThru
}
$win = [IntPtr]::Zero
[void](Wait-Until {
    foreach ($h in $N::TopLevelWindows()) {
        if ($before -notcontains $h -and $N::IsWindowVisible($h) -and $N::TitleOf($h) -ne '' -and $N::PidOf($h) -ne $proc.Id) {
            $script:win = $h; return $true
        }
    }
    return $false
} -TimeoutMs 10000)
if ($win -eq [IntPtr]::Zero) {
    Add-Result 'task: test app window appears' failed "no new window from $TestApp"
} else {
    $hx = Format-Hwnd $win
    $title = $N::TitleOf($win)
    $line = Wait-LogLine $log ("tasks: .*" + [regex]::Escape($hx)) -From $mark -TimeoutMs 3000
    if ($line) { Add-Result 'task: new window listed' passed "$hx `"$title`" ($($N::ClassOf($win)))" } else { Add-Result 'task: new window listed' failed "$hx not in task list" }
    $line = Wait-LogLine $log ("active " + [regex]::Escape($hx)) -From $mark -TimeoutMs 3000
    if ($line) { Add-Result 'task: active marker follows foreground' passed } else { Add-Result 'task: active marker follows foreground' failed }
    Shot 'app-open'

    # ------------------------------------------------------------ minimize / restore
    $mark = Get-LogLineCount $log
    [void]$N::ShowWindow($win, 6) # SW_MINIMIZE
    if (Wait-LogLine $log ("minimized " + [regex]::Escape($hx) + " true") -From $mark -TimeoutMs 3000) { Add-Result 'window: minimize reflected' passed } else { Add-Result 'window: minimize reflected' failed }
    $mark = Get-LogLineCount $log
    [void]$N::ShowWindow($win, 9) # SW_RESTORE
    if (Wait-LogLine $log ("minimized " + [regex]::Escape($hx) + " false") -From $mark -TimeoutMs 3000) { Add-Result 'window: restore reflected' passed } else { Add-Result 'window: restore reflected' failed }

    # ------------------------------------------------------------ maximize within work area
    [void]$N::ShowWindow($win, 3) # SW_MAXIMIZE
    Start-Sleep -Milliseconds 600
    $r = $N::WindowRect($win)
    $wa = $N::WorkArea()
    # Maximized windows extend a few pixels past the work area (invisible borders): allow 16 px.
    $ok = $N::IsZoomed($win) -and ($r.Bottom -le $wa.Bottom + 16) -and ($r.Top -ge $wa.Top - 16)
    $detail = "window {0},{1}-{2},{3}; work area {4},{5}-{6},{7}" -f $r.Left, $r.Top, $r.Right, $r.Bottom, $wa.Left, $wa.Top, $wa.Right, $wa.Bottom
    if ($ok) { Add-Result 'window: maximize stays inside the work area' passed $detail } else { Add-Result 'window: maximize stays inside the work area' failed $detail }
    Shot 'app-maximized'
    [void]$N::ShowWindow($win, 9)

    # ------------------------------------------------------------ title change (own probe window)
    $probe = New-Object System.Windows.Forms.Form
    $probe.Text = 'Liminal title probe'
    $probe.StartPosition = 'Manual'; $probe.Bounds = New-Object System.Drawing.Rectangle 100, 100, 400, 200
    $probe.Show()
    for ($i = 0; $i -lt 20; $i++) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 25 }
    $px = Format-Hwnd $probe.Handle
    $mark = Get-LogLineCount $log
    # Non-ASCII built from code points so the script stays ASCII (PowerShell 5.1 reads BOM-less files as ANSI).
    $uni = -join ([char[]](0x00E0, 0x00E8, 0x00EC, 0x00F2, 0x00F9, 0x0020, 0x65E5, 0x672C, 0x0020, 0x00AB, 0x00BB))
    $newTitle = "Liminal title $uni " + (Get-Random)
    $probe.Text = $newTitle
    for ($i = 0; $i -lt 20; $i++) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 25 }
    if (Wait-LogLine $log ('title ' + [regex]::Escape($px) + '.*' + [regex]::Escape($uni)) -From $mark -TimeoutMs 3000) {
        Add-Result 'task: title change (Unicode) reflected' passed
    } else {
        Add-Result 'task: title change (Unicode) reflected' failed "probe $px"
    }
    $probe.Close(); $probe.Dispose()

    # ------------------------------------------------------------ fullscreen
    $form = New-Object System.Windows.Forms.Form
    $form.Text = 'Liminal fullscreen probe'
    $form.FormBorderStyle = 'None'
    $form.StartPosition = 'Manual'
    $scr = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $form.Bounds = $scr
    $form.BackColor = [System.Drawing.Color]::DarkSlateGray
    $form.ShowInTaskbar = $true
    $form.TopMost = $false
    $mark = Get-LogLineCount $log
    $form.Show(); $form.Activate()
    $sw2 = [Diagnostics.Stopwatch]::StartNew()
    while ($sw2.ElapsedMilliseconds -lt 1500) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 30 }
    $fsLine = Wait-LogLine $log 'fullscreen app on taskbar monitor: true' -From $mark -TimeoutMs 2000
    $topmost = ($N::ExStyle($taskbar) -band 0x8) -ne 0
    $zForm = $N::ZIndex($form.Handle); $zBar = $N::ZIndex($taskbar)
    $formFg = $N::GetForegroundWindow() -eq $form.Handle
    if (-not $formFg) {
        Add-Result 'fullscreen: taskbar steps behind a fullscreen window' 'not run' 'Windows did not give the probe window the foreground (foreground lock)'
    } elseif ($fsLine -and -not $topmost -and $zForm -lt $zBar) {
        Add-Result 'fullscreen: taskbar steps behind a fullscreen window' passed "z form=$zForm bar=$zBar"
    } else {
        Add-Result 'fullscreen: taskbar steps behind a fullscreen window' failed "log=$([bool]$fsLine) topmost=$topmost z form=$zForm bar=$zBar"
    }
    Shot 'fullscreen'
    $mark = Get-LogLineCount $log
    $form.Close(); $form.Dispose()
    [void]$N::SetForegroundWindow($win)
    Start-Sleep -Milliseconds 500
    $topmost = ($N::ExStyle($taskbar) -band 0x8) -ne 0
    if ($topmost) { Add-Result 'fullscreen: taskbar topmost again afterwards' passed } else { Add-Result 'fullscreen: taskbar topmost again afterwards' failed "topmost=$topmost" }

    # ------------------------------------------------------------ close
    $mark = Get-LogLineCount $log
    [void]$N::PostMessageW($win, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) # WM_CLOSE
    $gone = Wait-Until { -not $N::IsWindow($win) } -TimeoutMs 5000
    if (-not $gone) {
        Add-Result 'task: closed window removed' 'not run' 'the app did not close (unsaved-changes prompt?)'
        try { Stop-Process -Id $app.Id -ErrorAction SilentlyContinue } catch {}
    } else {
        Start-Sleep -Milliseconds 500
        & $Exe --dump; Start-Sleep -Milliseconds 400
        $dumpLines = @(Get-Content -LiteralPath $log -Encoding UTF8 | Select-Object -Skip $mark | Where-Object { $_ -match 'dump: task ' })
        if (-not ($dumpLines -match [regex]::Escape($hx))) { Add-Result 'task: closed window removed' passed } else { Add-Result 'task: closed window removed' failed }
    }
}

# ---------------------------------------------------------------- launcher
$launcher = $N::FindClass('LiminalLauncher')
& $Exe --toggle-launcher
$shown = Wait-Until { $N::IsWindowVisible($launcher) } -TimeoutMs 2000
Start-Sleep -Milliseconds 300
$fg = $N::GetForegroundWindow()
# Focus depends on the caller's foreground right (passed on with
# AllowSetForegroundWindow): a background test runner has none, so only
# visibility is asserted here; focus is asserted by the hotkey test.
if ($shown) { Add-Result 'launcher: --toggle-launcher opens it' passed ("foreground=" + ($fg -eq $launcher)) }
else { Add-Result 'launcher: --toggle-launcher opens it' failed }
Shot 'launcher'
& $Exe --toggle-launcher
if (Wait-Until { -not $N::IsWindowVisible($launcher) } -TimeoutMs 2000) { Add-Result 'launcher: closes' passed } else { Add-Result 'launcher: closes' failed }
if ($SyntheticInput) {
    $N::Chord(0x12, 0x70) # Alt+F1
    $shown = Wait-Until { $N::IsWindowVisible($launcher) } -TimeoutMs 2000
    Start-Sleep -Milliseconds 300
    if ($shown -and $N::GetForegroundWindow() -eq $launcher) { Add-Result 'launcher: Alt+F1 hotkey opens it with focus' passed } else { Add-Result 'launcher: Alt+F1 hotkey opens it with focus' failed "visible=$shown" }
    $N::Chord(0x1B) # Esc
    if (Wait-Until { -not $N::IsWindowVisible($launcher) } -TimeoutMs 2000) { Add-Result 'launcher: Esc closes it' passed } else { Add-Result 'launcher: Esc closes it' failed }
} else {
    Add-Result 'launcher: Alt+F1 hotkey opens it with focus' 'not run' 'needs -SyntheticInput'
}

# ---------------------------------------------------------------- idle cost
# A refused SetForegroundWindow makes Windows flash the window ~7 times
# (user32 system timer 0xFFF8): let that finish before measuring.
Start-Sleep -Seconds 8
$mark = Get-LogLineCount $log
& $Exe --dump; Start-Sleep -Milliseconds 300
$s0 = Get-ProcSnapshot -Gui | Where-Object { $_.Pid -eq $proc.Id }
Start-Sleep -Seconds $IdleSeconds
$s1 = Get-ProcSnapshot -Gui | Where-Object { $_.Pid -eq $proc.Id }
& $Exe --dump; Start-Sleep -Milliseconds 300
$statLines = @(Get-Content -LiteralPath $log -Encoding UTF8 | Select-Object -Skip $mark | Where-Object { $_ -match 'dump: stats' } | ForEach-Object { $_ -replace '^.*dump: stats ', '' })
$d = Get-ProcDelta @($s0) @($s1) $IdleSeconds
$idle = [pscustomobject]@{
    seconds = $IdleSeconds
    cpu_ms = $d.cpu_ms
    cycles = $d.cycles
    context_switches = $d.context_switches
    private_ws_mib = ConvertTo-MiB $s1.PrivateWorkingSet
    working_set_mib = ConvertTo-MiB $s1.WorkingSet
    private_bytes_mib = ConvertTo-MiB $s1.PrivateBytes
    threads = $s1.Threads
    handles = $s1.Handles
    gdi = $s1.GdiObjects
    user = $s1.UserObjects
    # Cumulative wakeup sources before/after the idle window (see app.rs Stats).
    sources_before = if ($statLines.Count -ge 1) { [string]$statLines[0] } else { $null }
    sources_after = if ($statLines.Count -ge 2) { [string]$statLines[1] } else { $null }
}
# Without user activity only the per-minute clock tick wakes Liminal. On a
# desktop in use, other windows' title/focus changes are legitimate events,
# so the threshold is generous (1/s); the Sandbox/VM runs measure true idle.
$detail = "$($d.context_switches) context switches, $($d.cpu_ms) ms CPU in $IdleSeconds s"
if ($d.context_switches -le $IdleSeconds) { Add-Result 'idle: no polling' passed $detail } else { Add-Result 'idle: no polling' failed $detail }

# ---------------------------------------------------------------- quit
$mark = Get-LogLineCount $log
& $Exe --quit
$exited = $proc.WaitForExit(5000)
$code = if ($exited) { $proc.ExitCode } else { 'still running' }
if ($exited -and $proc.ExitCode -eq 0) { Add-Result 'exit: --quit exits with 0' passed } else { Add-Result 'exit: --quit exits with 0' failed "$code" }
Start-Sleep -Milliseconds 500
$workAfter = $N::WorkArea()
if ($workAfter.Bottom -eq $workBefore.Bottom -and $workAfter.Top -eq $workBefore.Top -and $workAfter.Left -eq $workBefore.Left -and $workAfter.Right -eq $workBefore.Right) {
    Add-Result 'exit: work area restored' passed
} else {
    Add-Result 'exit: work area restored' failed ("before {0},{1}-{2},{3} after {4},{5}-{6},{7}" -f $workBefore.Left, $workBefore.Top, $workBefore.Right, $workBefore.Bottom, $workAfter.Left, $workAfter.Top, $workAfter.Right, $workAfter.Bottom)
}
$bugs = @(Select-String -LiteralPath $log -Pattern 'BUG|panic' -ErrorAction SilentlyContinue)
if ($bugs.Count -eq 0) { Add-Result 'log: no BUG/panic lines' passed } else { Add-Result 'log: no BUG/panic lines' failed ($bugs[0].Line) }

$summary = [pscustomobject]@{
    environment = $env0
    exe = $Exe
    exe_bytes = (Get-Item $Exe).Length
    startup_ms_upper_bound = $startMs
    idle = $idle
    results = Get-Results
}
Save-Json $summary (Join-Path $OutDir 'results.json')
$failed = @((Get-Results) | Where-Object { $_.status -eq 'failed' }).Count
Write-Host "`nresults: $OutDir\results.json ($failed failed)"
exit ([int]($failed -gt 0))
