# Windows PowerShell 5.1. Real UI presentation, normal close, isolated Dev data.
# "Cold" = empty memory + empty ThumbCacheV2. OS file cache and Windows thumbnail
# cache are NOT flushed; the synthetic photos have no Windows-cache entries.
param(
    [string[]]$Folder = @(),
    [ValidateRange(1, 100)][int]$Count = 5,
    [ValidateSet('small', 'medium', 'large', 'xlarge')][string]$View = 'medium'
)
$ErrorActionPreference = 'Stop'
$workspace = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$directory = $null
$rows = @()
$samples = @()
$complete = $false
Push-Location $workspace
try {
    $exe = Join-Path $workspace 'build/oriel-target/release/OrielFolderDev.exe'
    $worker = Join-Path $workspace 'build/oriel-target/release/OrielFolderDev.Thumbs.exe'
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf) -or -not (Test-Path -LiteralPath $worker -PathType Leaf)) {
        throw 'Build Dev and its worker first with tools/build-dev.ps1.'
    }
    if ($Folder.Count -eq 0) {
        $Folder = @((Join-Path $workspace 'build/thumb-bench/photos-1080p'), (Join-Path $workspace 'build/thumb-bench/photos-12mp'))
    }
    $folders = @($Folder | ForEach-Object {
        if ($_.Contains('"')) { throw 'Folder names cannot contain quotes.' }
        if (-not (Test-Path -LiteralPath $_ -PathType Container)) { throw "Folder unavailable: $_" }
        [System.IO.Path]::GetFullPath($_)
    } | Select-Object -Unique)
    $directory = Join-Path $workspace ('build/perf/thumbs-visible-{0}-{1}' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'), $PID)
    [void][System.IO.Directory]::CreateDirectory($directory)
    Write-Output "Evidence: $directory"

    function Invoke-ThumbProcess([string]$Path, [string]$Profile, [string]$Out) {
        $start = New-Object System.Diagnostics.ProcessStartInfo
        $start.FileName = $exe
        $start.WorkingDirectory = $workspace
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.WindowStyle = [System.Diagnostics.ProcessWindowStyle]::Hidden
        $start.EnvironmentVariables['LOCALAPPDATA'] = $Profile
        $argument = $Path -replace '(\\+)$', '$1$1'
        $start.Arguments = '--new-instance --thumb-bench-ui "{0}" --view {1} --out "{2}"' -f $argument, $View, $Out
        $process = [System.Diagnostics.Process]::Start($start)
        try {
            if (-not $process.WaitForExit(60000)) {
                [void]$process.CloseMainWindow()
                if (-not $process.WaitForExit(5000)) { throw "UI thumbnail bench timed out; PID $($process.Id) left running. Evidence: $Out" }
                throw "UI thumbnail bench exceeded 60 seconds; normal close requested. Evidence: $Out"
            }
            $records = @([System.IO.File]::ReadAllLines($Out) | ForEach-Object { $_ | ConvertFrom-Json })
            $bench = @($records | Where-Object event -eq 'thumb_bench_ui')
            if ($process.ExitCode -ne 0 -or $bench.Count -ne 2 -or @($bench | Where-Object timeout -eq 'true').Count -ne 0) {
                throw "UI thumbnail benchmark failed or has incomplete records. Exit=$($process.ExitCode); evidence: $Out"
            }
            if ($bench[0].phase -ne 'cold' -or $bench[1].phase -ne 'warm-memory') { throw "Unexpected phase order: $Out" }
            return $bench
        }
        finally { $process.Dispose() }
    }
    function New-Sample($Record, [string]$Phase, [string]$Path, [int]$Run, [string]$Out) {
        $culture = [System.Globalization.CultureInfo]::InvariantCulture
        [pscustomobject]@{
            Folder = $Path; Run = $Run; Phase = $Phase
            NavMs = [double]::Parse([string]$Record.nav_to_ready_ms, $culture)
            BatchMs = [double]::Parse([string]$Record.batch_to_ready_ms, $culture)
            Visible = [int]$Record.visible; Bitmaps = [int]$Record.bitmaps; None = [int]$Record.none
            Sources = $Record.sources | ConvertFrom-Json
            ClientW = [int]$Record.client_w; ClientH = [int]$Record.client_h
            View = [int]$Record.view; Class = [int]$Record.class; Evidence = $Out
        }
    }
    $folderIndex = 0
    foreach ($path in $folders) {
        $folderIndex++
        for ($run = 1; $run -le $Count; $run++) {
            $runDirectory = Join-Path $directory ('folder-{0}/run-{1}' -f $folderIndex, $run)
            [void][System.IO.Directory]::CreateDirectory($runDirectory)
            $profile = Join-Path $runDirectory 'localappdata'
            $outA = Join-Path $runDirectory 'process-a.jsonl'
            $outB = Join-Path $runDirectory 'process-b.jsonl'
            $a = @(Invoke-ThumbProcess $path $profile $outA)
            $samples += New-Sample $a[0] 'cold' $path $run $outA
            $samples += New-Sample $a[1] 'warm-memory' $path $run $outA
            # Same disk cache, fresh process / empty service memory LRU.
            $b = @(Invoke-ThumbProcess $path $profile $outB)
            $samples += New-Sample $b[0] 'warm-disk' $path $run $outB
        }
    }
    function Get-Median($Values) {
        $sorted = @($Values | Sort-Object)
        $middle = [int][math]::Floor($sorted.Count / 2)
        if (($sorted.Count % 2) -eq 1) { return $sorted[$middle] }
        return ($sorted[$middle - 1] + $sorted[$middle]) / 2
    }
    function Get-P95($Values) {
        $sorted = @($Values | Sort-Object)
        return $sorted[([int][math]::Ceiling($sorted.Count * 0.95)) - 1]
    }
    foreach ($path in $folders) {
        foreach ($phase in 'cold', 'warm-memory', 'warm-disk') {
            $group = @($samples | Where-Object { $_.Folder -eq $path -and $_.Phase -eq $phase })
            $nav = @($group | ForEach-Object NavMs)
            $batch = @($group | ForEach-Object BatchMs)
            $budget = if ($phase -eq 'cold') { 150 } else { 60 }
            $navMedian = Get-Median $nav
            $batchMedian = Get-Median $batch
            $visible = Get-Median @($group | ForEach-Object Visible)
            $histogram = [ordered]@{}
            foreach ($source in 'Memory', 'Disk', 'WindowsCache', 'Wic', 'Shell', 'Worker', 'Unknown') {
                $histogram[$source] = ($group | ForEach-Object { $_.Sources.$source } | Measure-Object -Sum).Sum
            }
            $rows += [pscustomobject]@{
                Folder = $path; Phase = $phase; Samples = $group.Count
                NavMedianMs = $navMedian; NavP95Ms = Get-P95 $nav; NavMaxMs = ($nav | Measure-Object -Maximum).Maximum
                BatchMedianMs = $batchMedian; BatchP95Ms = Get-P95 $batch; BatchMaxMs = ($batch | Measure-Object -Maximum).Maximum
                Visible = $visible; Bitmaps = Get-Median @($group | ForEach-Object Bitmaps); None = Get-Median @($group | ForEach-Object None)
                Sources = [pscustomobject]$histogram
                Clients = @($group | ForEach-Object { '{0}x{1}' -f $_.ClientW, $_.ClientH } | Select-Object -Unique) -join ','
                Class = @($group.Class | Select-Object -Unique) -join ','
                BudgetMs = $budget
                BatchVerdict = $(if ($visible -eq 0) { 'NO ITEMS' } elseif ($batchMedian -le $budget) { 'PASS' } else { 'FAIL' })
                NavVerdict = $(if ($visible -eq 0) { 'NO ITEMS' } elseif ($navMedian -le $budget) { 'PASS' } else { 'FAIL' })
            }
        }
        Write-Output "Folder: $path"
        $rows | Where-Object Folder -eq $path | Format-Table Phase, Samples, NavMedianMs, NavP95Ms, NavMaxMs, BatchMedianMs, BatchP95Ms, BatchMaxMs, BudgetMs, BatchVerdict, NavVerdict -AutoSize | Out-Host
        $rows | Where-Object Folder -eq $path | Select-Object Phase, Visible, Bitmaps, None, Clients, Class, @{Name='SourcesTotal';Expression={$_.Sources | ConvertTo-Json -Compress}} | Format-Table -AutoSize | Out-Host
    }
    $complete = $true
    Write-Output 'Counts are medians; source histograms are totals across samples. Budget verdicts use medians.'
    Write-Output 'Cold = empty memory + ThumbCacheV2; OS/Windows caches are not flushed. Warm-disk uses process B open 1.'
}
finally {
    if ($directory) {
        [pscustomobject]@{ Complete = $complete; Count = $Count; View = $View; Rows = $rows; Samples = $samples } |
            ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $directory 'summary.json') -Encoding UTF8
    }
    Pop-Location
}
