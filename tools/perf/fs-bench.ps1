param(
    [ValidateRange(5, 1000)]
    [int]$Runs = 7
)

$ErrorActionPreference = 'Stop'
$worktreeRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
Push-Location -LiteralPath $worktreeRoot
try {
    $rustInfo = & rustc -vV
    if ($LASTEXITCODE -ne 0) { throw "rustc -vV failed: $LASTEXITCODE" }
    if (-not ($rustInfo -match '^host: x86_64-pc-windows-msvc$')) {
        throw 'fs-bench requires the repository MSVC toolchain.'
    }
    & cargo build --release -p oriel-fs --example fs-bench
    if ($LASTEXITCODE -ne 0) { throw "fs-bench build failed: $LASTEXITCODE" }
    $metadataJson = & cargo metadata --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed: $LASTEXITCODE" }
    $metadata = $metadataJson | ConvertFrom-Json
    $binary = Join-Path $metadata.target_directory 'release\examples\fs-bench.exe'
    $dataRoot = Join-Path $worktreeRoot 'build\fs-bench'
    & $binary $dataRoot $Runs
    if ($LASTEXITCODE -ne 0) { throw "fs-bench run failed: $LASTEXITCODE" }
}
finally {
    Pop-Location
}
