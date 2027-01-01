# Windows PowerShell 5.1
[CmdletBinding()]
param(
    [ValidateSet('Dev', 'Release')]
    [string]$Identity = 'Dev',
    [switch]$SkipBuild,
    [string]$IsccPath = 'D:\project\Orielfolder\.tools\InnoSetup\ISCC.exe',
    [string]$VersionOverride,
    [string]$TestExtraFile,
    [string]$DataRoot = 'D:\project\Orielfolder\oriel-tests\runs\installer\lad',
    [string]$TempRoot = 'D:\project\Orielfolder\oriel-tests\runs\installer\tmp',
    [string]$OutputDir
)

$ErrorActionPreference = 'Stop'
if ($Identity -eq 'Release') { throw "正式版安装包须用户明说'输出exe'" }

$root = Split-Path $PSScriptRoot -Parent
if (-not $OutputDir) { $OutputDir = Join-Path $root 'build\installer\dev\out' }
$compiler = (Get-Item -LiteralPath $IsccPath).FullName
$outDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDir)
function Resolve-TestDirectory([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path).TrimEnd('\')
    $allowed = $full.StartsWith('D:\project\Orielfolder\oriel-tests\runs\', [StringComparison]::OrdinalIgnoreCase)
    if (-not $allowed -or
        $full -match "['{}\r\n]" -or $full -match '[. ](\\|$)') {
        throw 'Dev test paths must be under D:\project\Orielfolder\oriel-tests\runs\.'
    }
    for ($dir = $full; $dir; $dir = Split-Path $dir -Parent) {
        if ((Test-Path -LiteralPath $dir) -and
            ((Get-Item -LiteralPath $dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing test path through a reparse point: $dir"
        }
    }
    return $full
}
$DataRoot = Resolve-TestDirectory $DataRoot
$TempRoot = Resolve-TestDirectory $TempRoot
if ($PSBoundParameters.ContainsKey('TestExtraFile') -or $PSBoundParameters.ContainsKey('VersionOverride')) {
    $outDir = Resolve-TestDirectory $outDir
}
if ($PSBoundParameters.ContainsKey('TestExtraFile') -and -not (Test-Path -LiteralPath $TestExtraFile -PathType Leaf)) {
    throw 'TestExtraFile must be a file.'
}
if ($PSBoundParameters.ContainsKey('VersionOverride')) {
    if ($VersionOverride -notmatch '^[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}$' -or
        ($VersionOverride.Split('.') | Where-Object { [int]$_ -gt 65535 })) { throw 'Invalid VersionOverride.' }
    Write-Warning 'Test installer version override: reusing existing Dev binaries without VERSIONINFO checks.'
    $SkipBuild = $true
}
if (-not $SkipBuild) { & (Join-Path $PSScriptRoot 'build-dev.ps1') }
$version = if ($VersionOverride) { $VersionOverride } else { & (Join-Path $PSScriptRoot 'print-version.ps1') }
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
foreach ($file in @($identityMap.bins.Dev) + @($identityMap.keyHelper.Dev, $identityMap.proxy.Dev, 'pdfium.dll', 'otterzip_ffi.dll')) {
    Copy-Item -LiteralPath (Join-Path $binDir $file) -Destination $payload
}
$proxy32 = Join-Path $binDir $identityMap.proxy32.Dev
if (Test-Path -LiteralPath $proxy32 -PathType Leaf) {
    Copy-Item -LiteralPath $proxy32 -Destination $payload
} else {
    Write-Warning "Skipping missing x86 Dev file dialog proxy: $proxy32"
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

if ($TestExtraFile) {
    Copy-Item -LiteralPath $TestExtraFile -Destination "$payload\m10-3-stale.txt"
}
$manifest = 'install-manifest.txt'
[string[]]$files = @($manifest) + @(Get-ChildItem -LiteralPath $payload -File -Recurse -Force |
    ForEach-Object { $_.FullName.Substring($payload.Length + 1) })
[Array]::Sort($files, [StringComparer]::OrdinalIgnoreCase)
[IO.File]::WriteAllLines("$payload\$manifest", $files, [Text.UTF8Encoding]::new($true))

if (-not $VersionOverride) {
    foreach ($bin in $identityMap.bins) {
        $info = (Get-Item -LiteralPath (Join-Path $payload $bin.Dev)).VersionInfo
        $fileVersion = '{0}.{1}.{2}.{3}' -f $info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart
        $productVersion = '{0}.{1}.{2}.{3}' -f $info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart, $info.ProductPrivatePart
        if ($fileVersion -ne "$version.0" -or $productVersion -ne "$version.0" -or
            $info.ProductName -cne $dev.display_name -or $info.OriginalFilename -cne $bin.Dev) {
            throw "Unexpected VERSIONINFO in $($bin.Dev): $fileVersion, $productVersion, $($info.ProductName), $($info.OriginalFilename)"
        }
    }
}

$outDir = [IO.Directory]::CreateDirectory($outDir).FullName
$defines = @(
    '/DIdentity=Dev', "/DAppVersion=$version", "/DPayload=$payload", "/DOutput=$outDir",
    "/DMainExe=$($identityMap.bins[0].Dev)", "/DDisplayName=$($dev.display_name)",
    "/DAumid=$($dev.app_user_model_id)", "/DRunValueName=$($dev.run_value_name)",
    "/DMutexName=$($dev.mutex_name)", "/DDataDirName=$($dev.data_dir_name)",
    "/DHubClass=$($dev.hub_class)", "/DExitMessage=$($dev.exit_for_update)",
    "/DThumbsExe=$($identityMap.bins[1].Dev)", "/DPdfExe=$($identityMap.bins[2].Dev)",
    "/DOfficeExe=$($identityMap.bins[3].Dev)", "/DDataRoot=$DataRoot", "/DTempRoot=$TempRoot",
    "/DBrowserExe=$($identityMap.bins[4].Dev)",
    "/DArchivePrefix=$($dev.archive_staging_prefix)", "/DArchiveOpen=$($dev.archive_open_dir)",
    "/DArchivePreview=$($dev.archive_preview_dir)"
)
& $compiler --no-ide-signtools --no-signing @defines (Join-Path $PSScriptRoot 'installer\OrielFolder.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE." }
$setup = Get-Item -LiteralPath (Join-Path $outDir "$($dev.data_dir_name)-$version-x64-Setup.exe")
$hash = (Get-FileHash -LiteralPath $setup.FullName -Algorithm SHA256).Hash
Set-Content -LiteralPath "$($setup.FullName).sha256" -Value "$hash *$($setup.Name)" -Encoding ASCII
Write-Output "Installer: $($setup.FullName)"
Write-Output "Size: $($setup.Length) bytes"
Write-Output "SHA-256: $hash"
