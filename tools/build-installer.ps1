# Windows PowerShell 5.1
[CmdletBinding()]
param(
    [ValidateSet('Dev', 'Release')]
    [string]$Identity = 'Dev',
    [switch]$SkipBuild,
    [string]$IsccPath = 'D:\project\Orielfolder\.tools\InnoSetup\ISCC.exe',
    [string]$OutputDir
)

$ErrorActionPreference = 'Stop'
if ($Identity -eq 'Release') { throw "正式版安装包须用户明说'输出exe'" }

$root = Split-Path $PSScriptRoot -Parent
if (-not $OutputDir) { $OutputDir = Join-Path $root 'build\installer\dev\out' }
$compiler = (Get-Item -LiteralPath $IsccPath).FullName
$outDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDir)
if (-not $SkipBuild) { & (Join-Path $PSScriptRoot 'build-dev.ps1') }
$version = & (Join-Path $PSScriptRoot 'print-version.ps1')
. (Join-Path $PSScriptRoot 'build-support\identity-map.ps1')
$dev = $identityMap.Dev
Push-Location $root
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked --offline
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed.' }
}
finally { Pop-Location }
$binDir = Join-Path ($metadata | ConvertFrom-Json).target_directory 'release'

# Only replace this fixed staging directory. Never follow a junction during cleanup.
$installerRoot = Join-Path $root 'build\installer'
$payload = [IO.Path]::GetFullPath((Join-Path $installerRoot 'dev\payload'))
if ($payload -ne "$installerRoot\dev\payload") { throw "Unexpected payload path: $payload" }
foreach ($dir in @("$root\build", $installerRoot, "$installerRoot\dev", $payload)) {
    if ((Test-Path -LiteralPath $dir) -and
        ((Get-Item -LiteralPath $dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Refusing to stage through a reparse point: $dir"
    }
}
if (Test-Path -LiteralPath $payload) {
    if (Get-ChildItem -LiteralPath $payload -Force -Recurse -Attributes ReparsePoint) {
        throw 'Refusing to clean a payload containing a reparse point.'
    }
    Remove-Item -LiteralPath $payload -Recurse -Force
}
[IO.Directory]::CreateDirectory($payload) | Out-Null
foreach ($file in @($identityMap.bins.Dev) + @('pdfium.dll', 'otterzip_ffi.dll')) {
    Copy-Item -LiteralPath (Join-Path $binDir $file) -Destination $payload
}
# Use the build-dev asset list, so stale files in release subdirectories stay out too.
foreach ($line in Get-Content -LiteralPath (Join-Path $root 'assets\SHA256SUMS')) {
    if ($line -cnotmatch '^[A-Fa-f0-9]{64} \*((?:fonts|iconpacks|product-icons|licenses)/[^:\\]+)$' -or
        $Matches[1].Split('/') -contains '..') { throw 'Invalid asset path.' }
    $relative = $Matches[1] -replace '^licenses/', 'Licenses/'
    $dest = Join-Path $payload $relative
    [IO.Directory]::CreateDirectory((Split-Path $dest -Parent)) | Out-Null
    Copy-Item -LiteralPath (Join-Path $binDir $relative) -Destination $dest
}
Copy-Item -LiteralPath "$binDir\Licenses\UNRAR-LICENSE.txt" -Destination "$payload\Licenses"

foreach ($bin in $identityMap.bins) {
    $info = (Get-Item -LiteralPath (Join-Path $payload $bin.Dev)).VersionInfo
    $fileVersion = '{0}.{1}.{2}.{3}' -f $info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart
    $productVersion = '{0}.{1}.{2}.{3}' -f $info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart, $info.ProductPrivatePart
    if ($fileVersion -ne "$version.0" -or $productVersion -ne "$version.0" -or
        $info.ProductName -cne $dev.display_name -or $info.OriginalFilename -cne $bin.Dev) {
        throw "Unexpected VERSIONINFO in $($bin.Dev): $fileVersion, $productVersion, $($info.ProductName), $($info.OriginalFilename)"
    }
}

$outDir = [IO.Directory]::CreateDirectory($outDir).FullName
$defines = @(
    '/DIdentity=Dev', "/DAppVersion=$version", "/DPayload=$payload", "/DOutput=$outDir",
    "/DMainExe=$($identityMap.bins[0].Dev)", "/DDisplayName=$($dev.display_name)",
    "/DAumid=$($dev.app_user_model_id)", "/DRunValueName=$($dev.run_value_name)",
    "/DMutexName=$($dev.mutex_name)", "/DDataDirName=$($dev.data_dir_name)"
)
& $compiler --no-ide-signtools --no-signing @defines (Join-Path $PSScriptRoot 'installer\OrielFolder.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE." }
$setup = Get-Item -LiteralPath (Join-Path $outDir "$($dev.data_dir_name)-$version-x64-Setup.exe")
$hash = (Get-FileHash -LiteralPath $setup.FullName -Algorithm SHA256).Hash
Set-Content -LiteralPath "$($setup.FullName).sha256" -Value "$hash *$($setup.Name)" -Encoding ASCII
Write-Output "Installer: $($setup.FullName)"
Write-Output "Size: $($setup.Length) bytes"
Write-Output "SHA-256: $hash"
