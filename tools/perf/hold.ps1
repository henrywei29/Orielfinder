# Windows PowerShell 5.1. Run on a visible desktop with a Dev build.
param(
    [Parameter(Mandatory = $true)][string]$Folder,
    [ValidateSet('miller', 'details', 'list', 'small', 'medium', 'large', 'xlarge')][string]$View = 'details',
    [ValidateRange(1, 100)][int]$Count = 5,
    [ValidateRange(1, 2147483647)][int]$Steps = 300,
    [ValidateRange(1, 2147483647)][int]$IntervalMs = 33,
    [string]$Extra = ''
)
$ErrorActionPreference = 'Stop'
$workspace = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
Push-Location $workspace
try {
    $compiler = & rustc -vV
    if ($LASTEXITCODE -ne 0 -or $compiler -notcontains 'host: x86_64-pc-windows-msvc') { throw 'MSVC host required.' }
    $metadata = & cargo metadata --offline --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
    $exe = Join-Path ($metadata | ConvertFrom-Json).target_directory 'release/OrielFolderDev.exe'
    if (-not (Test-Path -LiteralPath $exe)) { throw 'Build Dev first with tools/build-dev.ps1.' }
    if ($Folder.Contains('"')) { throw 'Folder cannot contain a quote.' }

    $directory = Join-Path $workspace ('build/perf/hold-{0}-{1}' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'), $PID)
    $localAppData = Join-Path $directory 'localappdata'
    [void][System.IO.Directory]::CreateDirectory($localAppData)
    # Allow for Win32 timer granularity and leave time for listing and warmup.
    $expectedMs = [long]$Steps * [math]::Max(16, $IntervalMs)
    $timeoutMs = [int][math]::Min([int]::MaxValue, [math]::Max(60000L, $expectedMs + 15000L))
    $rows = for ($run = 1; $run -le $Count; $run++) {
        $out = Join-Path $directory ('run-{0}.jsonl' -f $run)
        $start = New-Object System.Diagnostics.ProcessStartInfo
        $start.FileName = $exe
        $start.WorkingDirectory = $workspace
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.EnvironmentVariables['LOCALAPPDATA'] = $localAppData
        # Oriel's raw command-line tokenizer keeps backslashes literally.
        $start.Arguments = '--new-instance --hold-bench "{0}" --out "{1}" --view {2} --hold-steps {3} --hold-interval-ms {4}' -f $Folder, $out, $View, $Steps, $IntervalMs
        if ($Extra) { $start.Arguments += ' ' + $Extra }
        $process = [System.Diagnostics.Process]::Start($start)
        try {
            if (-not $process.WaitForExit($timeoutMs)) {
                [void]$process.CloseMainWindow()
                if (-not $process.WaitForExit(5000)) {
                    throw "Run $run timed out; PID $($process.Id) left running. Evidence: $out"
                }
                throw "Run $run timed out; normal close requested. Evidence: $out"
            }
            if ($process.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $out)) {
                throw "Run $run failed. Exit=$($process.ExitCode); evidence: $out"
            }
            $events = @([System.IO.File]::ReadAllLines($out) | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object event -eq 'hold_bench')
            if ($events.Count -ne 1 -or [int]$events[0].steps -ne $Steps -or [int]$events[0].frames -lt 1) {
                throw "Run $run lacks one completed hold_bench event. Evidence: $out"
            }
            $bench = $events[0]
            $readyMs = if ($bench.preview_ready_ms) { [double]$bench.preview_ready_ms }
            $finalIndex = if ($bench.final_selected_index) { [int]$bench.final_selected_index }
            [pscustomobject]@{
                Run = $run
                View = $View
                Steps = [int]$bench.steps
                Frames = [int]$bench.frames
                P50Ms = [double]$bench.p50_ms
                P99Ms = [double]$bench.p99_ms
                MaxMs = [double]$bench.max_ms
                PrepareP99Ms = [double]$bench.prepare_p99_ms
                DrawP99Ms = [double]$bench.draw_p99_ms
                Missed = [int]$bench.missed
                RequestsDuring = [int]$bench.preview_requests_during_hold
                RequestsAfter = [int]$bench.preview_requests_after
                ReadyType = $bench.preview_ready_type
                ReadyMs = $readyMs
                FinalIndex = $finalIndex
            }
        }
        finally { $process.Dispose() }
    }
    $rows | Format-Table Run, View, Steps, Frames, P50Ms, P99Ms, MaxMs, PrepareP99Ms, DrawP99Ms, Missed -AutoSize | Out-Host
    $rows | Format-Table Run, RequestsDuring, RequestsAfter, ReadyType, ReadyMs, FinalIndex -AutoSize | Out-Host
    function Get-Median($values) {
        $sorted = @($values | Sort-Object)
        $middle = [int][math]::Floor($sorted.Count / 2)
        if (($sorted.Count % 2) -eq 1) { return $sorted[$middle] }
        return ($sorted[$middle - 1] + $sorted[$middle]) / 2
    }
    foreach ($name in 'P50Ms', 'P99Ms', 'MaxMs', 'RequestsDuring', 'RequestsAfter') {
        [pscustomobject]@{ Metric = $name; Median = Get-Median @($rows | ForEach-Object { $_.$name }) }
    }
    ConvertTo-Json -InputObject @($rows) | Set-Content -LiteralPath (Join-Path $directory 'summary.json') -Encoding UTF8
    Write-Output "Evidence: $directory"
}
finally { Pop-Location }
