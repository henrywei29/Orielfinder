# Windows PowerShell 5.1. Visible-set thumbnail latency benchmark (M3 budget: cold <= 150 ms,
# warm <= 60 ms for a 1080p window of ~48 thumbnails).
#
#   tools\perf\thumb-bench.ps1 [-Folder <path>] [-Count 48] [-Px 96] [-Runs 5] [-Threads 4]
#                              [-Mode both|cold|warm] [-WorkerExe <exe>] [-Profile]
#                              [-BuildRoot <workspace>]
#
# -Profile: per-item stage timings of every cold batch (`*.profile.jsonl` next to the results)
# plus a per-stage / per-extension / per-thread summary. -BuildRoot: build and run the bench from
# another copy of the workspace (e.g. build\m33b-app, a clean mirror); results stay here.
#
# Default folder: <worktree>\build\thumb-bench\photos-1080p (synthetic 1920x1080 photos made with
# oriel-tests\tools\photos\make-photos.ps1). Pass -Folder for real camera photos. Results (JSON
# lines) go to <worktree>\build\thumb-bench\results\. Per-run disk caches live in a temp folder
# under build\ and are deleted; the real ThumbCacheV2 and the legacy ThumbCache are never used.
param(
    [string]$Folder,
    [int]$Count = 48,
    [int]$Px = 96,
    [int]$Runs = 5,
    [int]$Threads = 4,
    [ValidateSet('both', 'cold', 'warm')][string]$Mode = 'both',
    [string]$WorkerExe,
    [switch]$Profile,
    [string]$BuildRoot
)
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
Push-Location $root
try {
    $env:CARGO_NET_OFFLINE = 'true'
    # Cargo reads .cargo\config.toml (target dir) from the current directory: build in place.
    if ($BuildRoot) { Push-Location ([System.IO.Path]::GetFullPath($BuildRoot)) } else { Push-Location $root }
    try {
        & cargo build --release -p oriel-shell -p oriel-thumbhost --bins --example thumb-bench
        if ($LASTEXITCODE -ne 0) { throw 'thumb-bench build failed.' }
        $metadata = & cargo metadata --format-version 1 --no-deps
        if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
        $targetDir = ($metadata | ConvertFrom-Json).target_directory
    }
    finally { Pop-Location }
    $exe = Join-Path $targetDir 'release\examples\thumb-bench.exe'
    if (-not $Folder) { $Folder = Join-Path $root 'build\thumb-bench\photos-1080p' }
    if (-not (Test-Path -LiteralPath $Folder -PathType Container)) {
        throw "Folder not found: $Folder (generate it with oriel-tests\tools\photos\make-photos.ps1)"
    }
    $results = Join-Path $root 'build\thumb-bench\results'
    New-Item -ItemType Directory -Force $results | Out-Null
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $out = Join-Path $results ("thumb-bench-{0}-{1}px-{2}.jsonl" -f (Split-Path $Folder -Leaf), $Px, $stamp)
    $cache = Join-Path $root 'build\thumb-bench\caches'
    $benchArgs = @($Folder, '--count', $Count, '--px', $Px, '--runs', $Runs, '--threads', $Threads,
        '--mode', $Mode, '--cache-dir', $cache, '--out', $out)
    if (-not $WorkerExe) { $WorkerExe = Join-Path $targetDir 'release\OrielFolderDev-Thumbs.exe' }
    $benchArgs += @('--worker-exe', $WorkerExe)
    if ($Profile) { $benchArgs += @('--profile', ($out -replace '\.jsonl$', '.profile.jsonl')) }
    & $exe @benchArgs
    if ($LASTEXITCODE -ne 0) { throw "thumb-bench failed ($LASTEXITCODE)." }
    Write-Output ('Results: {0}' -f $out)
}
finally { Pop-Location }
