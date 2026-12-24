# M10.2 Inno Setup reads the application version from the workspace.
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked --offline
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
    $app = @(($metadata | ConvertFrom-Json).packages | Where-Object { $_.name -eq 'oriel-app' })
    if ($app.Count -ne 1) { throw 'Expected one oriel-app workspace package.' }
    Write-Output $app[0].version
}
finally { Pop-Location }
