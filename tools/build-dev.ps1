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
    $pdfiumRoot = Join-Path $PWD 'vendor/pdfium-8138'
    $pdfium = Get-Item -LiteralPath (Join-Path $pdfiumRoot 'x64/pdfium.dll')
    $dllEntry = @(Get-Content -LiteralPath (Join-Path $pdfiumRoot 'SHA256SUMS') |
        Where-Object { $_ -match '^[0-9a-fA-F]{64} [* ]x64/pdfium\.dll$' })
    if ($dllEntry.Count -ne 1 -or
        (Get-FileHash -LiteralPath $pdfium.FullName -Algorithm SHA256).Hash -ne $dllEntry[0].Substring(0, 64)) {
        throw 'Vendored PDFium DLL failed SHA256SUMS verification.'
    }
    $otterRoot = Join-Path $PWD 'vendor/otterzip'
    $otter = Get-Item -LiteralPath (Join-Path $otterRoot 'x64/otterzip_ffi.dll')
    $entry = @(Get-Content -LiteralPath (Join-Path $otterRoot 'SHA256SUMS') |
        Where-Object { $_ -match '^[0-9a-fA-F]{64} [* ]x64/otterzip_ffi\.dll$' })
    if ($entry.Count -ne 1 -or (Get-FileHash -LiteralPath $otter.FullName -Algorithm SHA256).Hash -ne $entry[0].Substring(0, 64)) {
        throw 'Vendored OtterZip DLL failed SHA256SUMS verification.'
    }
    & cargo build --release --locked --offline -p oriel-app -p oriel-thumbhost -p oriel-pdfhost -p oriel-officehost
    if ($LASTEXITCODE -ne 0) { throw 'Dev build failed.' }
    $metadata = & cargo metadata --format-version 1 --no-deps --locked --offline
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
    $targetDir = ($metadata | ConvertFrom-Json).target_directory
    $exe = Get-Item -LiteralPath (Join-Path $targetDir 'release/OrielFolderDev.exe')
    Copy-Item -LiteralPath $otter.FullName -Destination $exe.DirectoryName -Force
    $licenses = [IO.Directory]::CreateDirectory((Join-Path $exe.DirectoryName 'Licenses'))
    Copy-Item -LiteralPath (Join-Path $otterRoot 'UNRAR-LICENSE.txt') -Destination $licenses.FullName -Force
    $worker = Join-Path $targetDir 'release/OrielFolderDev.Thumbs.exe'
    Copy-Item -LiteralPath (Join-Path $targetDir 'release/OrielFolderDev-Thumbs.exe') -Destination $worker -Force
    $worker = Get-Item -LiteralPath $worker
    # M10 packaging must verify and copy PDFium beside the release host as well.
    $pdfHost = Join-Path $targetDir 'release/OrielFolderDev.PdfHost.exe'
    $pdfiumCopy = Join-Path $targetDir 'release/pdfium.dll'
    Copy-Item -LiteralPath (Join-Path $targetDir 'release/OrielFolderDev-PdfHost.exe') -Destination $pdfHost -Force
    $officeHost = Join-Path $targetDir 'release/OrielFolderDev.OfficeHost.exe'
    Copy-Item -LiteralPath (Join-Path $targetDir 'release/OrielFolderDev-OfficeHost.exe') -Destination $officeHost -Force
    Copy-Item -LiteralPath $pdfium.FullName -Destination $pdfiumCopy -Force
    Write-Output ('Dev exe: {0}' -f $exe.FullName)
    Write-Output ('Size: {0} bytes' -f $exe.Length)
    Write-Output ('Dev thumbnail worker: {0}' -f $worker.FullName)
    Write-Output ('Size: {0} bytes' -f $worker.Length)
    Write-Output ('Dev PDF worker: {0}' -f $pdfHost)
    Write-Output ('Size: {0} bytes' -f (Get-Item -LiteralPath $pdfHost).Length)
    Write-Output ('Dev Office worker: {0}' -f $officeHost)
    Write-Output ('Size: {0} bytes' -f (Get-Item -LiteralPath $officeHost).Length)
    Write-Output ('PDFium DLL: {0}' -f $pdfiumCopy)
    Write-Output ('Size: {0} bytes' -f (Get-Item -LiteralPath $pdfiumCopy).Length)
}
finally { Pop-Location }
