<#
.SYNOPSIS
  Guest-side runner, started by the .wsb LogonCommand inside Windows Sandbox.

.DESCRIPTION
  Layout inside the sandbox:
    C:\Liminal  (read-only)  bin\liminal.exe, config\liminal.toml, scripts\...
    C:\Results  (writable)   everything this script produces
  Scenarios:
    baseline             measure the stock session (Explorer shell)          -> A
    preview              test-preview.ps1, then measure Explorer + preview   -> B
    shell                test-shell.ps1 (Explorer stopped, Liminal shell)    -> N, C
    shell-noshellwindow  test-shell.ps1 with set_shell_window = false (no measurement)
    manual               only prepares the session; nothing is run
    demo                 stops Explorer and leaves Liminal running as the shell
                         for hands-on use; the sandbox stays open
  At the end C:\Results\done.json is written and, unless -KeepOpen, the
  sandbox shuts itself down (which discards it).
#>
param(
    [Parameter(Mandatory)] [ValidateSet('baseline', 'preview', 'shell', 'shell-noshellwindow', 'manual', 'demo')] [string]$Scenario,
    [int]$IdleSeconds = 30,
    [int]$Samples = 3,
    [int]$SettleSeconds = 45,
    [switch]$KeepOpen
)
$ErrorActionPreference = 'Stop'
$Root = 'C:\Liminal'
$Out = 'C:\Results'
$Exe = Join-Path $Root 'bin\liminal.exe'
$Scripts = Join-Path $Root 'scripts'

if ($env:USERNAME -ne 'WDAGUtilityAccount') { throw 'Run-InSandbox.ps1 is meant for Windows Sandbox only.' }
Start-Transcript -Path (Join-Path $Out 'transcript.txt') -Append | Out-Null
$status = 'error'
$started = Get-Date
try {
    . (Join-Path $Scripts 'lib\Common.ps1')
    Save-Json (Get-EnvironmentInfo) (Join-Path $Out 'environment.json')
    Copy-Item (Join-Path $Root 'manifest.json') (Join-Path $Out 'manifest.json') -ErrorAction SilentlyContinue

    # Wait for the stock desktop, then let first-logon activity settle.
    [void](Wait-Until { [Liminal.Native]::FindClass('Shell_TrayWnd') -ne [IntPtr]::Zero } -TimeoutMs 120000)
    $settle = if ($Scenario -eq 'demo') { 3 } else { $SettleSeconds }
    Write-Host "desktop ready; settling $settle s"
    Start-Sleep -Seconds $settle

    switch ($Scenario) {
        'baseline' {
            & (Join-Path $Scripts 'measure.ps1') -Label 'A-stock' -OutFile (Join-Path $Out 'measure-A.json') -Samples $Samples -IdleSeconds $IdleSeconds -SettleSeconds 0
        }
        'preview' {
            & (Join-Path $Scripts 'test-preview.ps1') -Exe $Exe -OutDir (Join-Path $Out 'preview') -SyntheticInput -Screenshots -IdleSeconds $IdleSeconds
            $p = Start-Process -FilePath $Exe -ArgumentList '--preview' -PassThru
            Start-Sleep -Seconds 5
            & (Join-Path $Scripts 'measure.ps1') -Label 'B-explorer-plus-preview' -OutFile (Join-Path $Out 'measure-B.json') -Samples $Samples -IdleSeconds $IdleSeconds -SettleSeconds 10
            Start-Process -FilePath $Exe -ArgumentList '--quit' -Wait
            [void]$p.WaitForExit(5000)
        }
        'shell' {
            & (Join-Path $Scripts 'test-shell.ps1') -Exe $Exe -OutDir (Join-Path $Out 'shell') -IdleSeconds $IdleSeconds -Samples $Samples
        }
        'shell-noshellwindow' {
            & (Join-Path $Scripts 'test-shell.ps1') -Exe $Exe -OutDir (Join-Path $Out 'shell-noshellwindow') -NoShellWindow -SkipMeasure
        }
        'manual' {
            Write-Host 'manual session: nothing run. Try for example:'
            Write-Host '  Stop-Process -Name explorer -Force; C:\Liminal\bin\liminal.exe --shell --log C:\Results\liminal.log'
            Write-Host '  (AutoRestartShell may restart Explorer; set HKLM Winlogon AutoRestartShell=0 first.)'
        }
        'demo' {
            # Same takeover as test-shell.ps1, then nothing else: the user
            # tries Liminal by hand. Closing the Sandbox window discards it.
            $wl = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon'
            Set-ItemProperty -Path $wl -Name AutoRestartShell -Value 0 -Type DWord
            Get-Process explorer -ErrorAction SilentlyContinue | Stop-Process -Force
            [void](Wait-Until { @(Get-Process explorer -ErrorAction SilentlyContinue).Count -eq 0 } -TimeoutMs 10000)
            Start-Sleep -Seconds 2
            $demoOut = Join-Path $Out 'demo'
            New-Item -ItemType Directory -Force $demoOut | Out-Null
            $cfg = Join-Path $Root 'config\liminal.toml'
            Start-Process -FilePath $Exe -ArgumentList '--shell', '--config', "`"$cfg`"", '--log', "`"$(Join-Path $demoOut 'liminal.log')`""
            Write-Host 'demo: Liminal started as the shell'
        }
    }
    $status = 'completed'
} catch {
    $status = "error: $_"
    Write-Host $_.ScriptStackTrace
} finally {
    Save-Json ([pscustomobject]@{ scenario = $Scenario; status = $status; started = $started.ToString('o'); finished = (Get-Date).ToString('o') }) (Join-Path $Out 'done.json')
    Stop-Transcript | Out-Null
    if (-not $KeepOpen -and $Scenario -notin @('manual', 'demo')) { shutdown.exe /s /t 15 /c 'Liminal test finished' }
}
