# Windows PowerShell 5.1. Pass all script arguments to the existing Dev executable.
$ErrorActionPreference = 'Stop'
$runArgs = $args
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
    $targetDir = ($metadata | ConvertFrom-Json).target_directory
    $exe = Join-Path $targetDir 'release/OrielFolderDev.exe'
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
        throw 'Dev executable not found. Run tools/build-dev.ps1 first.'
    }
    & $exe @runArgs
    $exitCode = $LASTEXITCODE
}
finally { Pop-Location }
exit $exitCode
