# Windows PowerShell 5.1. Waits for list/error presentation AND first GPU frame
# (or reported software fallback), with a 5 s cap, then normal teardown.
param([ValidateRange(1, 100)][int]$Count = 5, [string]$Folder)
$ErrorActionPreference = 'Stop'
$workspace = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
Push-Location $workspace
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
    $target = ($metadata | ConvertFrom-Json).target_directory
    $exe = Join-Path $target 'release/OrielFolderDev.exe'
    if (-not (Test-Path -LiteralPath $exe)) { throw 'Build Dev first with tools/build-dev.ps1.' }
    $directory = Join-Path $workspace ('build/perf/startup-{0}-{1}' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'), $PID)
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
        $start.EnvironmentVariables['LOCALAPPDATA'] = Join-Path $workspace 'build/m1-localappdata'
        $start.Arguments = '--new-instance --out "{0}" --exit-after-first-frame' -f $out
        if ($Folder) {
            if ($Folder.Contains('"')) { throw 'Folder cannot contain a quote.' }
            $start.Arguments += ' "{0}"' -f ($Folder -replace '(\\+)$', '$1$1')
        }
        $process = [System.Diagnostics.Process]::Start($start)
        try {
            $created = $process.StartTime.ToUniversalTime()
            $deadline = [System.Diagnostics.Stopwatch]::StartNew()
            $closeObserved = $null
            while (-not $process.HasExited -and $deadline.ElapsedMilliseconds -lt 30000) {
                if (-not $closeObserved -and (Test-Path -LiteralPath $out)) {
                    try {
                        if ([System.IO.File]::ReadAllText($out).Contains('"event":"close_requested"')) {
                            $closeObserved = [System.Diagnostics.Stopwatch]::StartNew()
                        }
                    } catch [System.IO.IOException] { }
                }
                Start-Sleep -Milliseconds 2
            }
            if (-not $process.HasExited) {
                # Normal window close only; never forcibly terminate a driver-blocked process.
                [void]$process.CloseMainWindow()
                if (-not $process.WaitForExit(5000)) {
                    throw "Run $run timed out; PID $($process.Id) left running. Evidence: $out"
                }
                throw "Run $run exceeded 30 seconds; normal close requested. Evidence: $out"
            }
            $process.WaitForExit()
            if ($closeObserved) { $closeObserved.Stop() }
            $records = @([System.IO.File]::ReadAllLines($out) | ForEach-Object { $_ | ConvertFrom-Json })
            $first = $records | Where-Object event -eq 'first_frame' | Select-Object -First 1
            $gpu = $records | Where-Object event -eq 'gpu_ready' | Select-Object -First 1
            $edit = $records | Where-Object event -eq 'edit_ready' | Select-Object -First 1
            $data = $records | Where-Object event -eq 'list_data_ready' | Select-Object -First 1
            $list = $records | Where-Object event -eq 'first_list_frame' | Select-Object -First 1
            $memory = $records | Where-Object event -eq 'working_set' | Select-Object -First 1
            $shutdown = $records | Where-Object event -eq 'shutdown_done' | Select-Object -Last 1
            $close = $records | Where-Object event -eq 'close_requested' | Select-Object -First 1
            if (-not $first -or -not $shutdown -or -not $close) { throw "Run $run missing lifecycle events. Exit=$($process.ExitCode); evidence: $out" }
            $lifetime = ($process.ExitTime.ToUniversalTime() - $created).TotalMilliseconds
            $rows += [pscustomobject]@{
                Run = $run
                FirstFrameMs = $first.t_ms
                EditReadyMs = $(if ($edit) { $edit.t_ms } else { $null })
                GpuReadyMs = $(if ($gpu) { $gpu.t_ms } else { $null })
                ListDataReadyMs = $(if ($data) { $data.t_ms } else { $null })
                FirstListFrameMs = $(if ($list) { $list.t_ms } else { $null })
                WorkingSetMB = $(if ($memory) { [math]::Round([double]$memory.bytes / 1MB, 3) } else { $null })
                ShutdownDoneMs = $shutdown.t_ms
                CloseToExitMs = [math]::Round($lifetime - $close.t_ms, 3)
                ObservedWaitMs = $(if ($closeObserved) { [math]::Round($closeObserved.Elapsed.TotalMilliseconds, 3) } else { $null })
                ExitCode = $process.ExitCode
            }
        }
        finally { $process.Dispose() }
    }
    $rows | Format-Table -AutoSize | Out-Host
    function Get-Median($values) {
        $sorted = @($values | Where-Object { $null -ne $_ } | Sort-Object)
        if ($sorted.Count -eq 0) { return $null }
        $middle = [int][math]::Floor($sorted.Count / 2)
        if (($sorted.Count % 2) -eq 1) { return $sorted[$middle] }
        return ($sorted[$middle - 1] + $sorted[$middle]) / 2
    }
    foreach ($name in 'FirstFrameMs', 'EditReadyMs', 'GpuReadyMs', 'ListDataReadyMs', 'FirstListFrameMs', 'ShutdownDoneMs', 'CloseToExitMs') {
        $values = @($rows | ForEach-Object { $_.$name } | Where-Object { $null -ne $_ })
        [pscustomobject]@{
            Metric = $name
            MedianMs = Get-Median $values
            MinMs = ($values | Measure-Object -Minimum).Minimum
            MaxMs = ($values | Measure-Object -Maximum).Maximum
        }
    }
    $memoryValues = @($rows | ForEach-Object { $_.WorkingSetMB } | Where-Object { $null -ne $_ })
    [pscustomobject]@{
        Metric = 'WorkingSetMB'
        MedianMB = Get-Median $memoryValues
        MinMB = ($memoryValues | Measure-Object -Minimum).Minimum
        MaxMB = ($memoryValues | Measure-Object -Maximum).Maximum
    } | Format-List | Out-Host
    $rows | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $directory 'summary.json') -Encoding UTF8
    Write-Output "Evidence: $directory"
    Write-Output 'CloseToExitMs uses OS-observed process lifetime minus close_requested (same process-creation origin).'
    Write-Output 'ObservedWaitMs starts when polling sees close_requested; blank means exit won the polling race.'
    if (@($rows | Where-Object ExitCode -ne 0).Count -ne 0) { throw 'A Dev process exited nonzero.' }
}
finally { Pop-Location }
