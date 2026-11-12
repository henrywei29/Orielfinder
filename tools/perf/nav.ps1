# Windows PowerShell 5.1. Isolated Dev navigation benchmark; normal close only.
param(
    [string[]]$Extra = @(),
    [ValidateRange(1, 100)][int]$Count = 3
)
$ErrorActionPreference = 'Stop'
$workspace = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
Push-Location $workspace
try {
    $small = Join-Path $workspace 'build/fs-bench/5000'
    $large = Join-Path $workspace 'build/fs-bench/25000'
    foreach ($fixture in @($small, $large)) {
        if (-not (Test-Path -LiteralPath $fixture -PathType Container)) {
            throw 'Missing build/fs-bench fixtures. Create them with tools/perf/fs-bench.ps1 first.'
        }
    }
    $folders = @($small, $large, 'C:\Windows\System32', 'C:\Windows\WinSxS') + $Extra
    $folders = @($folders | ForEach-Object {
        if ($_.Contains('"') -or $_.Contains(';')) { throw 'Folder names cannot contain quotes or semicolons in --nav-bench.' }
        if (-not (Test-Path -LiteralPath $_ -PathType Container)) { throw "Folder unavailable: $_" }
        [System.IO.Path]::GetFullPath($_)
    } | Select-Object -Unique)
    $compiler = & rustc -vV
    if ($LASTEXITCODE -ne 0 -or $compiler -notcontains 'host: x86_64-pc-windows-msvc') { throw 'MSVC host required.' }
    $metadata = & cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
    $target = ($metadata | ConvertFrom-Json).target_directory
    $exe = Join-Path $target 'release/OrielFolderDev.exe'
    if (-not (Test-Path -LiteralPath $exe)) { throw 'Build Dev first with tools/build-dev.ps1.' }
    $directory = Join-Path $workspace ('build/perf/nav-{0}-{1}' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'), $PID)
    [void][System.IO.Directory]::CreateDirectory($directory)
    $samples = @()
    for ($run = 1; $run -le $Count; $run++) {
        $out = Join-Path $directory ('run-{0}.jsonl' -f $run)
        $start = New-Object System.Diagnostics.ProcessStartInfo
        $start.FileName = $exe
        $start.WorkingDirectory = $workspace
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.WindowStyle = [System.Diagnostics.ProcessWindowStyle]::Hidden
        $start.EnvironmentVariables['LOCALAPPDATA'] = Join-Path $directory ('profile-{0}' -f $run)
        $argument = ($folders -join ';') -replace '(\\+)$', '$1$1'
        $start.Arguments = '--new-instance --nav-bench "{0}" --out "{1}"' -f $argument, $out
        $process = [System.Diagnostics.Process]::Start($start)
        try {
            if (-not $process.WaitForExit(120000)) {
                [void]$process.CloseMainWindow()
                if (-not $process.WaitForExit(5000)) { throw "Navigation timed out; PID $($process.Id) left running. Evidence: $out" }
                throw "Navigation exceeded 120 seconds; normal close requested. Evidence: $out"
            }
            $records = @([System.IO.File]::ReadAllLines($out) | ForEach-Object { $_ | ConvertFrom-Json })
            $bench = @($records | Where-Object event -eq 'nav_bench')
            $summary = @($records | Where-Object event -eq 'nav_bench_summary')
            if ($process.ExitCode -ne 0 -or $bench.Count -ne (6 * $folders.Count) -or $summary.Count -ne (2 * $folders.Count)) {
                throw "Run $run failed or has incomplete navigation samples. Exit=$($process.ExitCode); evidence: $out"
            }
            $samples += $bench
        }
        finally { $process.Dispose() }
    }
    function Get-Median($values) {
        $sorted = @($values | Sort-Object)
        $middle = [int][math]::Floor($sorted.Count / 2)
        if (($sorted.Count % 2) -eq 1) { return $sorted[$middle] }
        return ($sorted[$middle - 1] + $sorted[$middle]) / 2
    }
    function Get-P95($values) {
        $sorted = @($values | Sort-Object)
        return $sorted[([int][math]::Ceiling($sorted.Count * 0.95)) - 1]
    }
    $rows = @()
    foreach ($folder in $folders) {
        foreach ($pass in @('cold', 'warm')) {
            $group = @($samples | Where-Object { $_.folder -eq $folder -and $_.pass -eq $pass })
            $data = @($group | ForEach-Object { [double]$_.data_ms })
            $frame = @($group | ForEach-Object { [double]$_.frame_ms })
            $budget = if ($folder -eq $small) { 16 } elseif ($folder -eq $large) { 80 } else { $null }
            $median = Get-Median $frame
            $p95 = Get-P95 $frame
            $verdict = if ($pass -ne 'warm' -or $null -eq $budget) { '-' } elseif ($p95 -le $budget) { 'PASS' } else { 'FAIL' }
            $rows += [pscustomobject]@{
                Folder = $folder; Pass = $pass; Samples = $group.Count
                DataMedianMs = Get-Median $data; DataP95Ms = Get-P95 $data
                FrameMedianMs = $median; FrameP95Ms = $p95
                BudgetMs = $budget; Verdict = $verdict
                Mode = (@($group.mode | Select-Object -Unique) -join ',')
            }
        }
    }
    $rows | Format-Table Folder, Pass, Samples, DataMedianMs, DataP95Ms, FrameMedianMs, FrameP95Ms, BudgetMs, Verdict, Mode -AutoSize | Out-Host
    $rows | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $directory 'summary.json') -Encoding UTF8
    Write-Output "Evidence: $directory"
    Write-Output 'Cold = first measured visit in each process; OS file cache is not flushed. Warm = five round-robin passes.'
    Write-Output 'Frame time ends at successful presentation, matching first_list_frame. Budget verdict uses warm frame p95.'
}
finally { Pop-Location }
