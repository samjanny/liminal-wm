<#
.SYNOPSIS
  Fails if tracked (or staged/untracked, not ignored) text files contain
  typographic characters the project does not use: em/en dashes, curly
  quotes, ellipsis, arrows, bullets, middle dot, check marks, emoji, special
  spaces. Plain accented letters and other text are fine.
  In Rust sources write such characters as escapes ("\u{1F600}") if a test needs them.
.EXAMPLE
  .\scripts\check-text.ps1
#>
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$codes = @(0x00A0, 0x00A7, 0x00B7, 0x00D7, 0x2009, 0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2026,
    0x202F, 0x2190, 0x2192, 0x2194, 0x21D2, 0x2212, 0x2248, 0x2260, 0x2264, 0x2265, 0x2713, 0x2714, 0x2717, 0x2718)
$set = New-Object 'System.Collections.Generic.HashSet[int]'
foreach ($c in $codes) { [void]$set.Add($c) }
$files = @(git -C $repo ls-files -co --exclude-standard)
$bad = 0
foreach ($f in $files) {
    $path = Join-Path $repo $f
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { continue }
    if ($f -match '\.(png|jpg|jpeg|gif|ico|bmp)$') { continue } # binary
    $text = [IO.File]::ReadAllText($path, [Text.Encoding]::UTF8)
    $line = 1
    for ($i = 0; $i -lt $text.Length; $i++) {
        $ch = [int]$text[$i]
        if ($ch -eq 10) { $line++; continue }
        $cp = $ch
        if ([char]::IsHighSurrogate($text[$i]) -and $i + 1 -lt $text.Length) { $cp = [char]::ConvertToUtf32($text[$i], $text[$i + 1]) }
        $isEmoji = ($cp -ge 0x1F000 -and $cp -le 0x1FAFF) -or ($cp -ge 0x2600 -and $cp -le 0x27BF) -or ($cp -ge 0x2B00 -and $cp -le 0x2BFF)
        if ($set.Contains($cp) -or $isEmoji) {
            Write-Output ("{0}:{1}: U+{2:X4}" -f $f, $line, $cp)
            $bad++
            break
        }
    }
}
if ($bad) { Write-Output "$bad file(s) with disallowed characters"; exit 1 }
Write-Output "ok: $($files.Count) files checked"
