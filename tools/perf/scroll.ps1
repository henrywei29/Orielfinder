# Windows PowerShell 5.1. Normal-close-only isolated Dev scroll benchmark.
param(
    [Parameter(Mandatory = $true)][string]$Folder,
    [ValidateRange(1, 100)][int]$Count = 5,
    [ValidateRange(1, 1000000000)][double]$Speed = 6000,
    [ValidateSet('miller', 'details', 'list', 'small', 'medium', 'large', 'xlarge')][string]$View = 'details',
    # Extra Dev arguments, e.g. '--test-hook expand_all' (inline tree runs).
    [string]$Extra = ''
)
$ErrorActionPreference = 'Stop'
$workspace = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
Push-Location $workspace
try {
    $compiler = & rustc -vV
    if ($LASTEXITCODE -ne 0 -or $compiler -notcontains 'host: x86_64-pc-windows-msvc') { throw 'MSVC host required.' }
    $metadata = & cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
    $target = ($metadata | ConvertFrom-Json).target_directory
    $exe = Join-Path $target 'release/OrielFolderDev.exe'
    if (-not (Test-Path -LiteralPath $exe)) { throw 'Build Dev first with tools/build-dev.ps1.' }
    if ($Folder.Contains('"')) { throw 'Folder cannot contain a quote.' }
    $folderArgument = $Folder -replace '(\\+)$', '$1$1'
    $directory = Join-Path $workspace ('build/perf/scroll-{0}-{1}' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'), $PID)
    [void][System.IO.Directory]::CreateDirectory($directory)
    $rows = @()
    for ($run = 1; $run -le $Count; $run++) {
        $out = Join-Path $directory ('run-{0}.jsonl' -f $run)
        $start = New-Object System.Diagnostics.ProcessStartInfo
        $start.FileName = $exe
        $start.WorkingDirectory = $workspace
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.WindowStyle = [System.Diagnostics.ProcessWindowStyle]::Hidden
        $start.EnvironmentVariables['LOCALAPPDATA'] = Join-Path $workspace 'build/m23-localappdata'
        $start.Arguments = '--new-instance --scroll-bench "{0}" --out "{1}"' -f $folderArgument, $out
        $start.Arguments += ' --scroll-speed {0}' -f $Speed.ToString([System.Globalization.CultureInfo]::InvariantCulture)
        $start.Arguments += ' --view {0}' -f $View
        if ($Extra) { $start.Arguments += ' ' + $Extra }
        $process = [System.Diagnostics.Process]::Start($start)
        try {
            if (-not $process.WaitForExit(60000)) {
                [void]$process.CloseMainWindow()
                if (-not $process.WaitForExit(5000)) {
                    throw "Run $run timed out; PID $($process.Id) left running. Evidence: $out"
                }
                throw "Run $run exceeded 60 seconds; normal close requested. Evidence: $out"
            }
            $records = @([System.IO.File]::ReadAllLines($out) | ForEach-Object { $_ | ConvertFrom-Json })
            $bench = @($records | Where-Object event -eq 'scroll_bench')
            if ($process.ExitCode -ne 0 -or $bench.Count -ne 1) { throw "Run $run failed or lacks exactly one scroll_bench event. Exit=$($process.ExitCode); evidence: $out" }
            $rows += [pscustomobject]@{
                Run = $run
                View = [int]$bench[0].view
                Frames = [int]$bench[0].frames
                P50Ms = [double]$bench[0].p50_ms
                P99Ms = [double]$bench[0].p99_ms
                MaxMs = [double]$bench[0].max_ms
                Missed = [int]$bench[0].missed
                Mode = $bench[0].mode
                PrepareP99Ms = [double]$bench[0].prepare_p99_ms
                DrawP99Ms = [double]$bench[0].draw_p99_ms
                MaxLayouts = [int]$bench[0].max_layouts_created
                RefreshMs = [double]$bench[0].refresh_ms
                TinyCpuMissed = [int]$bench[0].missed_tiny_cpu
                PriorOverRefresh = [int]$bench[0].missed_prior_over_refresh
                Speed = [double]$bench[0].speed_dip_per_s
                ExitCode = $process.ExitCode
            }
        }
        finally { $process.Dispose() }
    }
    $rows | Format-Table Run, View, Frames, P50Ms, P99Ms, MaxMs, Missed, Mode, ExitCode -AutoSize | Out-Host
    $rows | Format-Table Run, Speed, RefreshMs, PrepareP99Ms, DrawP99Ms, MaxLayouts, TinyCpuMissed, PriorOverRefresh -AutoSize | Out-Host
    function Get-Median($values) {
        $sorted = @($values | Sort-Object)
        $middle = [int][math]::Floor($sorted.Count / 2)
        if (($sorted.Count % 2) -eq 1) { return $sorted[$middle] }
        return ($sorted[$middle - 1] + $sorted[$middle]) / 2
    }
    foreach ($name in 'P50Ms', 'P99Ms', 'MaxMs', 'Missed', 'PrepareP99Ms', 'DrawP99Ms', 'MaxLayouts', 'TinyCpuMissed', 'PriorOverRefresh') {
        [pscustomobject]@{ Metric = $name; Median = Get-Median @($rows | ForEach-Object { $_.$name }) }
    }
    $rows | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $directory 'summary.json') -Encoding UTF8
    Write-Output "Evidence: $directory"
    Write-Output '32 warmup frame intervals measure refresh; CPU ends at draw submission, before Present vsync.'
    Write-Output 'Missed intervals retain preceding/current CPU attribution in scroll_bench_missed records, emitted after measurement.'
}
finally { Pop-Location }
