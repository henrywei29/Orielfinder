# Windows PowerShell 5.1. Builds only the default Dev identity.
$ErrorActionPreference = 'Stop'
if ($args.Count -ne 0) {
    throw 'Dev-only build accepts no arguments; release features are forbidden.'
}

Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    $compiler = & rustc -vV
    if ($LASTEXITCODE -ne 0) { throw 'rustc -vV failed.' }
    if ($compiler -notcontains 'host: x86_64-pc-windows-msvc') {
        throw 'The Dev build requires the x86_64-pc-windows-msvc host.'
    }
    & cargo build --release --locked -p oriel-app -p oriel-thumbhost
    if ($LASTEXITCODE -ne 0) { throw 'Dev build failed.' }
    $metadata = & cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
    $targetDir = ($metadata | ConvertFrom-Json).target_directory
    $exe = Get-Item -LiteralPath (Join-Path $targetDir 'release/OrielFolderDev.exe')
    $worker = Join-Path $targetDir 'release/OrielFolderDev.Thumbs.exe'
    Copy-Item -LiteralPath (Join-Path $targetDir 'release/OrielFolderDev-Thumbs.exe') -Destination $worker -Force
    $worker = Get-Item -LiteralPath $worker
    Write-Output ('Dev exe: {0}' -f $exe.FullName)
    Write-Output ('Size: {0} bytes' -f $exe.Length)
    Write-Output ('Dev thumbnail worker: {0}' -f $worker.FullName)
    Write-Output ('Size: {0} bytes' -f $worker.Length)
}
finally { Pop-Location }
