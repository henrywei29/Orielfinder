#Requires -Version 5.1
# Windows PowerShell 5.1. Only build the Release identity. Never launch the artifacts.
[CmdletBinding()]
param(
    [string]$OutputDir,
    [string]$IsccPath = 'D:\project\Orielfolder\.tools\InnoSetup\ISCC.exe',
    [switch]$Rehearsal
)

$ErrorActionPreference = 'Stop'
if ($Rehearsal) { Write-Warning '*** 演练包，不可发布 ***' }
$root = Split-Path $PSScriptRoot -Parent

function Assert-NoReparsePoint([string]$Path) {
    $parent = [IO.Path]::GetDirectoryName($Path)
    if ($parent) { Assert-NoReparsePoint $parent }
    try { $attributes = [IO.File]::GetAttributes($Path) }
    catch [IO.FileNotFoundException] { return }
    catch [IO.DirectoryNotFoundException] { return }
    if ($attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Refusing reparse point: $Path"
    }
}

function Resolve-ReleaseDirectory([string]$Path) {
    $path = $Path.Replace('/', '\').TrimEnd('\')
    if ($path -notmatch '^D:\\project\\Orielfolder\\work\\releases\\[^:<>"|?*\x00-\x1f]+$' -or $path -match '[. ](\\|$)') {
        throw 'OutputDir must be an absolute directory under D:\project\Orielfolder\work\releases\ without dot segments.'
    }
    $full = [IO.Path]::GetFullPath($path)
    if (-not $full.StartsWith('D:\project\Orielfolder\work\releases\', [StringComparison]::OrdinalIgnoreCase)) {
        throw "Unsafe output directory: $full"
    }
    Assert-NoReparsePoint $full
    return $full
}

function Assert-BuildInputs {
    $changes = & git status --porcelain --untracked-files=all -- Cargo.toml Cargo.lock .cargo rust-toolchain.toml crates tools assets vendor build.rs
    if ($LASTEXITCODE -ne 0) { throw 'git status failed.' }
    if ($changes -and -not $Rehearsal) {
        throw "构建输入不干净，拒绝正式构建。$([Environment]::NewLine)$($changes -join [Environment]::NewLine)"
    }
}

function Copy-CheckedFile([string]$Source, [string]$Destination, [string]$Expected) {
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Destination)) | Out-Null
    Copy-Item -LiteralPath $Source -Destination $Destination
    if ((Get-FileHash -LiteralPath $Destination -Algorithm SHA256).Hash -ne $Expected) {
        throw "SHA-256 mismatch: $Source"
    }
}

# A DLL loaded by other apps must not need the VC++ redistributable.
function Assert-StaticCrt([string]$Path) {
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Path))
    if ($text -match '(?i)(vcruntime|msvcp)140[^\x00]*\.dll') { throw "$([IO.Path]::GetFileName($Path)) depends on $($Matches[0])" }
}

Push-Location $root
$oldTemp = $env:TEMP
$oldTmp = $env:TMP
$oldFlagsX64 = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
$oldFlagsX86 = $env:CARGO_TARGET_I686_PC_WINDOWS_MSVC_RUSTFLAGS
$oldHelperHash = $env:ORIEL_KEYHELPER_SHA256
try {
    $toml = Get-Content -LiteralPath "$root\Cargo.toml" -Raw -Encoding UTF8
    if ($toml -cnotmatch '(?m)^\[workspace\.package\]\s*$([^\[]*)' -or
        $Matches[1] -cnotmatch '(?m)^version\s*=\s*"([0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5})"\s*$') {
        throw 'Expected workspace.package version X.Y.Z.'
    }
    $version = $Matches[1]
    if ($version.Split('.') | Where-Object { [int]$_ -gt 65535 }) {
        throw "Version segment exceeds 65535: $version"
    }
    $work = "D:\project\Orielfolder\work\releases\release-$version"
    if (-not $OutputDir) { $OutputDir = "$work\out" }
    $outDir = Resolve-ReleaseDirectory $OutputDir
    if ([IO.Path]::GetFileName($outDir) -eq 'rehearsal') {
        throw 'Specify the normal output directory. Its rehearsal sibling is reserved.'
    }
    if ($Rehearsal) {
        $outDir = Resolve-ReleaseDirectory (Join-Path (Split-Path $outDir -Parent) 'rehearsal')
    }
    Assert-BuildInputs
    $head = & git rev-parse HEAD
    if ($LASTEXITCODE -ne 0 -or $head -notmatch '^[0-9a-f]{40,64}$') { throw 'git rev-parse HEAD failed.' }
    Write-Output "HEAD: $head"

    $scratch = Resolve-ReleaseDirectory "$work\tmp"
    $target = Join-Path $scratch 'release-target'
    Assert-NoReparsePoint "$target\release"
    [IO.Directory]::CreateDirectory($scratch) | Out-Null
    $env:TEMP = $scratch
    $env:TMP = $scratch
    $printed = & "$PSScriptRoot\print-version.ps1"
    if ($printed -isnot [string] -or $printed -cne $version) { throw "Version mismatch: $printed vs $version" }
    $infoSource = Get-Content -LiteralPath "$root\crates\oriel-core\src\build_info.rs" -Raw -Encoding UTF8
    if ($infoSource -cmatch 'RELEASE_SIGNER_FINGERPRINTS\s*:\s*&\[&str\]\s*=\s*&\[\s*\]') {
        Write-Warning '本版本不签名；一键更新只靠 GitHub HTTPS + update.json 的 SHA-256'
    }

    $compiler = (Get-Item -LiteralPath $IsccPath).FullName
    . "$PSScriptRoot\build-support\identity-map.ps1"
    $release = $identityMap.Release
    $setupPath = Join-Path $outDir "$($release.data_dir_name)-$version-x64-Setup.exe"
    $log = Join-Path $outDir 'iscc.log'
    foreach ($path in @($setupPath, "$setupPath.sha256", $log)) { Assert-NoReparsePoint $path }

    # These variables replace the flags in .cargo/config.toml, so crt-static is repeated here.
    # The remap keeps the user's profile path out of panic messages.
    $flags = "-C target-feature=+crt-static --remap-path-prefix=$env:USERPROFILE\.cargo=cargo"
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $flags
    # The x86 standard library is unpacked next to the repository; without it, use the toolchain's own.
    $x86Sysroot = 'D:/project/Orielfolder/work/s2-1219/rust-std-1.99.1-i686-pc-windows-msvc/rust-std-i686-pc-windows-msvc'
    $env:CARGO_TARGET_I686_PC_WINDOWS_MSVC_RUSTFLAGS = if (Test-Path -LiteralPath $x86Sysroot) { "$flags --sysroot=$x86Sysroot" } else { $flags }

    # Dedicated Cargo directory: Release and Dev have identical Cargo filenames.
    & cargo build --release --locked --offline -p oriel-keyhelper --features release --target-dir $target
    if ($LASTEXITCODE -ne 0) { throw 'Release keyboard helper build failed.' }
    $helper = "$target\release\$($identityMap.keyHelper.Cargo)"
    Assert-StaticCrt $helper
    $helperHash = (Get-FileHash -LiteralPath $helper -Algorithm SHA256).Hash
    $env:ORIEL_KEYHELPER_SHA256 = $helperHash
    & cargo build --release --locked --offline -j 6 -p oriel-app -p oriel-thumbhost -p oriel-browserhost -p oriel-pdfhost -p oriel-officehost -p oriel-filedlg-proxy --features release --target-dir $target
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }
    & cargo build --release --locked --offline -p oriel-filedlg-proxy --features release --target i686-pc-windows-msvc --target-dir $target
    if ($LASTEXITCODE -ne 0) { throw 'Release x86 file dialog proxy build failed.' }
    Assert-StaticCrt "$target\i686-pc-windows-msvc\release\oriel_filedlg_proxy.dll"

    $payload = [IO.Path]::GetFullPath("$root\build\installer\release\payload")
    if ($payload -ne "$root\build\installer\release\payload") { throw "Unexpected staging path: $payload" }
    Assert-NoReparsePoint $payload
    if (Test-Path -LiteralPath $payload) {
        if (Get-ChildItem -LiteralPath $payload -Force -Recurse -Attributes ReparsePoint) {
            throw 'Refusing to clean a payload containing a reparse point.'
        }
        if (Get-ChildItem -LiteralPath $payload -Force -Recurse -Filter 'OrielFolderDev*') {
            throw 'Dev file in existing Release payload.'
        }
        Remove-Item -LiteralPath $payload -Recurse -Force
    }
    [IO.Directory]::CreateDirectory($payload) | Out-Null
    $summaries = foreach ($bin in $identityMap.bins) {
        $dest = Join-Path $payload $bin.Release
        Copy-Item -LiteralPath "$target\release\$($bin.Cargo)" -Destination $dest
        $info = (Get-Item -LiteralPath $dest).VersionInfo
        $fileVersion = '{0}.{1}.{2}.{3}' -f $info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart
        $productVersion = '{0}.{1}.{2}.{3}' -f $info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart, $info.ProductPrivatePart
        $summary = "OriginalFilename=$($info.OriginalFilename) FileVersion=$fileVersion ProductVersion=$productVersion ProductName=$($info.ProductName)"
        if ($fileVersion -ne "$version.0" -or $productVersion -ne "$version.0" -or
            $info.FileVersion -ne $fileVersion -or $info.ProductVersion -ne $productVersion -or
            $info.ProductName -cne $release.display_name -or $info.OriginalFilename -cne $bin.Release) {
            throw "Unexpected VERSIONINFO in $dest ($summary, strings $($info.FileVersion) / $($info.ProductVersion))"
        }
        $summary
    }
    Copy-Item -LiteralPath "$target\release\$($identityMap.proxy.Cargo)" -Destination (Join-Path $payload $identityMap.proxy.Release)
    Copy-Item -LiteralPath "$target\$($identityMap.proxy32.Cargo)" -Destination (Join-Path $payload $identityMap.proxy32.Release)
    $main = Join-Path $payload $identityMap.bins[0].Release
    $helperDest = Join-Path $payload $identityMap.keyHelper.Release
    Copy-CheckedFile $helper $helperDest $helperHash
    Assert-KeyHelperPair $main $helperDest $helperHash
    $short = $head.Substring(0, 9)
    if (-not [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($main)).Contains($short)) {
        if (-not $Rehearsal) { throw "Embedded git hash does not match HEAD: $short" }
        Write-Warning "HEAD prefix $short not found in $main"
        $short = 'unverified'
    }

    foreach ($item in @(
        @('pdfium-8138', 'x64/pdfium.dll', 'pdfium.dll'),
        @('otterzip', 'x64/otterzip_ffi.dll', 'otterzip_ffi.dll'),
        @('otterzip', 'UNRAR-LICENSE.txt', 'Licenses\UNRAR-LICENSE.txt')
    )) {
        $vendor = Join-Path "$root\vendor" $item[0]
        $pattern = '^([0-9a-fA-F]{64}) [* ]' + [regex]::Escape($item[1]) + '$'
        $entry = @(Get-Content -LiteralPath "$vendor\SHA256SUMS" | Where-Object { $_ -cmatch $pattern })
        if ($entry.Count -ne 1) { throw "Missing or duplicate vendor checksum: $($item[1])" }
        Copy-CheckedFile (Join-Path $vendor $item[1]) (Join-Path $payload $item[2]) $entry[0].Substring(0, 64)
    }
    foreach ($line in Get-Content -LiteralPath "$root\assets\SHA256SUMS" -Encoding UTF8) {
        if ($line -cnotmatch '^([A-Fa-f0-9]{64}) \*((?:fonts|iconpacks|product-icons|licenses)/[^:\\]+)$' -or
            $Matches[2].Split('/') -contains '..') { throw 'Invalid asset path.' }
        $relative = $Matches[2] -replace '^licenses/', 'Licenses/'
        Copy-CheckedFile (Join-Path "$root\assets" $Matches[2]) (Join-Path $payload $relative) $Matches[1]
    }

    $manifest = 'install-manifest.txt'
    [string[]]$files = @($manifest) + @(Get-ChildItem -LiteralPath $payload -File -Recurse -Force |
        ForEach-Object {
            if ($_.Name -like 'OrielFolderDev*') { throw "Dev file in Release payload: $($_.Name)" }
            $_.FullName.Substring($payload.Length + 1)
        })
    [Array]::Sort($files, [StringComparer]::OrdinalIgnoreCase)
    [IO.File]::WriteAllLines("$payload\$manifest", $files, [Text.UTF8Encoding]::new($true))

    Assert-BuildInputs
    $current = & git rev-parse HEAD
    if ($LASTEXITCODE -ne 0 -or $current -cne $head) { throw 'HEAD changed during build.' }
    [IO.Directory]::CreateDirectory($outDir) | Out-Null
    $defines = @(
        '/DIdentity=Release', "/DAppVersion=$version", "/DPayload=$payload", "/DOutput=$outDir",
        "/DMainExe=$($identityMap.bins[0].Release)", "/DDisplayName=$($release.display_name)",
        "/DAumid=$($release.app_user_model_id)", "/DRunValueName=$($release.run_value_name)",
        "/DMutexName=$($release.mutex_name)", "/DDataDirName=$($release.data_dir_name)",
        "/DHubClass=$($release.hub_class)", "/DExitMessage=$($release.exit_for_update)",
        "/DThumbsExe=$($identityMap.bins[1].Release)", "/DPdfExe=$($identityMap.bins[2].Release)",
        "/DOfficeExe=$($identityMap.bins[3].Release)",
        "/DBrowserExe=$($identityMap.bins[4].Release)",
        "/DArchivePrefix=$($release.archive_staging_prefix)", "/DArchiveOpen=$($release.archive_open_dir)",
        "/DArchivePreview=$($release.archive_preview_dir)"
    )
    # Windows PowerShell 5.1 wraps even ISCC hints on stderr as NativeCommandError.
    try {
        $ErrorActionPreference = 'Continue'
        $messages = & $compiler --no-ide-signtools --no-signing @defines "$PSScriptRoot\installer\OrielFolder.iss" 2>&1
        $isccExit = $LASTEXITCODE
    }
    finally { $ErrorActionPreference = 'Stop' }
    $messages | ForEach-Object { $_.ToString() } | Set-Content -LiteralPath $log -Encoding UTF8
    if ($isccExit -ne 0) { throw "ISCC failed with exit code $isccExit. See $log" }
    $setup = Get-Item -LiteralPath $setupPath
    $hash = (Get-FileHash -LiteralPath $setupPath -Algorithm SHA256).Hash
    Set-Content -LiteralPath "$setupPath.sha256" -Value "$hash *$($setup.Name)" -Encoding ASCII
    Write-Output "Installer: $setupPath"
    Write-Output "Size: $($setup.Length) bytes"
    Write-Output "SHA-256: $hash"
    Write-Output "Embedded git hash: $short"
    Write-Output $summaries
}
finally {
    $env:TEMP = $oldTemp
    $env:TMP = $oldTmp
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $oldFlagsX64
    $env:CARGO_TARGET_I686_PC_WINDOWS_MSVC_RUSTFLAGS = $oldFlagsX86
    $env:ORIEL_KEYHELPER_SHA256 = $oldHelperHash
    Pop-Location
    if ($Rehearsal) { Write-Warning '*** 演练包，不可发布 ***' }
}
