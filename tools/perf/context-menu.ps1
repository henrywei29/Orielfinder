# Windows PowerShell 5.1. Context-menu latency (M4.5): opens and cancels app menus and
# native Shell menus through the Dev test hook (posted messages, EndMenu; no input),
# then reports `context_menu_app` (button up -> menu visible) and `context_menu_shell`
# (request -> menu visible; the first one is cold, the pre-warm runs after it, then the warm rest).
# No menu item is ever invoked. Fixture files are created under build/perf.
param([ValidateRange(1, 20)][int]$Rounds = 6, [string]$Exe)
$ErrorActionPreference = 'Stop'
$workspace = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
Push-Location $workspace
try {
    if (-not $Exe) {
        $metadata = & cargo metadata --format-version 1 --no-deps --locked
        if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
        $Exe = Join-Path ($metadata | ConvertFrom-Json).target_directory 'release/OrielFolderDev.exe'
    }
    if (-not (Test-Path -LiteralPath $Exe)) { throw 'Build Dev first with tools/build-dev.ps1.' }
    $directory = Join-Path $workspace ('build/perf/context-menu-{0}-{1}' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'), $PID)
    $work = Join-Path $directory 'work'
    [void][System.IO.Directory]::CreateDirectory((Join-Path $work 'docs'))
    foreach ($n in 'a.txt', 'b.txt', 'c.txt') { [System.IO.File]::WriteAllText((Join-Path $work $n), $n) }
    $steps = @()
    # App menus first; the Shell pre-warm runs after the first Shell menu closes.
    for ($i = 0; $i -lt $Rounds; $i++) { $steps += 'menu:item=a.txt', 'menuclose', 'menu:blank', 'menuclose' }
    $steps += 'select:b.txt', 'menu:key', 'menuclose'
    for ($i = 0; $i -lt $Rounds; $i++) { $steps += 'menu:shift=a.txt', 'menuclose', 'menu:shiftblank', 'menuclose' }
    for ($i = 0; $i -lt [Math]::Max(1, [int]($Rounds / 2)); $i++) {
        $steps += 'menupick:shellmenu', 'menu:item=c.txt', 'menuclose'
    }
    $steps += 'close'
    $out = Join-Path $directory 'run.jsonl'
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $Exe
    $start.WorkingDirectory = $workspace
    $start.UseShellExecute = $false
    $start.EnvironmentVariables['LOCALAPPDATA'] = Join-Path $workspace 'build/m1-localappdata'
    $start.Arguments = '--new-instance --view details --out "{0}" --test-hook "ops={1}" "{2}"' -f $out, ($steps -join '+'), $work
    $process = [System.Diagnostics.Process]::Start($start)
    try {
        if (-not $process.WaitForExit(1500 * $steps.Count + 30000)) {
            [void]$process.CloseMainWindow()
            [void]$process.WaitForExit(5000)
            throw "Timed out; evidence: $out"
        }
    }
    finally { $process.Dispose() }
    $records = @([System.IO.File]::ReadAllLines($out) | ForEach-Object { $_ | ConvertFrom-Json })
    $app = @($records | Where-Object event -eq 'context_menu_app')
    $shell = @($records | Where-Object event -eq 'context_menu_shell')
    $prewarm = $records | Where-Object event -eq 'shell_menu_prewarm' | Select-Object -First 1
    function Stats($values) {
        $v = @($values | ForEach-Object { [double]$_ } | Sort-Object)
        if ($v.Count -eq 0) { return 'n/a' }
        $median = $v[[int][Math]::Floor(($v.Count - 1) / 2)]
        '{0} runs, median {1:N1} ms, max {2:N1} ms' -f $v.Count, $median, $v[-1]
    }
    Write-Output ('Evidence: {0}' -f $out)
    Write-Output ('Pre-warm: {0}' -f $(if ($prewarm) { '{0:N1} ms, {1} menus' -f [double]$prewarm.ms, $prewarm.menus } else { 'none' }))
    Write-Output ('context_menu_app (budget 50 ms): {0}' -f (Stats ($app | ForEach-Object ms)))
    foreach ($kind in 'file', 'blank') {
        Write-Output ('  {0}: {1}' -f $kind, (Stats ($app | Where-Object kind -eq $kind | ForEach-Object ms)))
    }
    Write-Output ('  keyboard: {0}' -f (Stats ($app | Where-Object keyboard -eq 'true' | ForEach-Object ms)))
    if ($shell.Count -gt 0) {
        Write-Output ('context_menu_shell first (cold): {0:N1} ms (warm={1})' -f [double]$shell[0].ms, $shell[0].warm)
        $rest = @($shell | Select-Object -Skip 1)
        Write-Output ('context_menu_shell rest (budget 300 ms warm): {0}' -f (Stats ($rest | ForEach-Object ms)))
        Write-Output ('  items: {0}' -f (Stats ($rest | Where-Object { $_.target -like 'items*' } | ForEach-Object ms)))
        Write-Output ('  background: {0}' -f (Stats ($rest | Where-Object target -eq 'background' | ForEach-Object ms)))
    }
    else { Write-Output 'context_menu_shell: none' }
}
finally { Pop-Location }
