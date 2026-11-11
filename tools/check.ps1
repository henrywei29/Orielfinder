# Windows PowerShell 5.1. Native failures must stop the check and exit nonzero.
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    & cargo fmt --all --check
    if ($LASTEXITCODE -ne 0) { throw 'cargo fmt failed.' }
    & cargo clippy --workspace --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw 'cargo clippy failed.' }
    & cargo test --workspace
    if ($LASTEXITCODE -ne 0) { throw 'cargo test failed.' }
    & cargo check -p oriel-app --features release
    if ($LASTEXITCODE -ne 0) { throw 'release feature compilation check failed.' }
    Write-Output 'All workspace checks passed.'
}
finally { Pop-Location }
