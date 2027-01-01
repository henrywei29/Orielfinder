# Windows PowerShell 5.1. Manual, offline generator; never called by a build.
# Normal edges of the four shipped binaries only. A proc-macro's code executes
# in rustc, so its entire subtree is excluded unless reached by a normal edge.
param()
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$assetRoot = Join-Path $root 'assets'
$destination = Join-Path $assetRoot 'licenses'
$utf8 = New-Object Text.UTF8Encoding($false)
[IO.Directory]::CreateDirectory((Join-Path $destination 'texts')) | Out-Null
function Write-Utf8($path, $value) {
    [IO.File]::WriteAllText($path, ($value.Replace("`r`n", "`n").TrimEnd() + "`n"), $utf8)
}
# Exact source bytes, deduplicated by content (including copyright notices).
$texts = @{}
foreach ($existing in Get-ChildItem -LiteralPath (Join-Path $destination 'texts') -File | Sort-Object Name) {
    $texts[(Get-FileHash -LiteralPath $existing.FullName -Algorithm SHA256).Hash.ToLowerInvariant()] = 'texts/' + $existing.Name
}
function Add-Text($path) {
    $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
    if (-not $texts.ContainsKey($hash)) {
        $relative = 'texts/' + $hash + '.txt'
        [IO.File]::WriteAllBytes((Join-Path $destination $relative), [IO.File]::ReadAllBytes($path))
        $texts[$hash] = $relative
    }
    return $texts[$hash]
}
Push-Location $root
try {
    $raw = & cargo metadata --format-version 1 --locked --offline --filter-platform x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'Offline cargo metadata failed.' }
    $metadata = ($raw -join "`n") | ConvertFrom-Json
    $packages = @{}; $nodes = @{}
    foreach ($p in $metadata.packages) { $packages[$p.id] = $p }
    foreach ($n in $metadata.resolve.nodes) { $nodes[$n.id] = $n }
    $queue = New-Object 'Collections.Generic.Queue[string]'
    foreach ($p in $metadata.packages) {
        if ($p.name -in @('oriel-app', 'oriel-thumbhost', 'oriel-browserhost', 'oriel-pdfhost', 'oriel-officehost')) { $queue.Enqueue($p.id) }
    }
    $seen = @{}
    while ($queue.Count) {
        $id = $queue.Dequeue()
        if ($seen.ContainsKey($id)) { continue }
        $seen[$id] = $true
        foreach ($d in $nodes[$id].deps) {
            if (@($d.dep_kinds | Where-Object { $null -eq $_.kind }).Count -and
                -not @($packages[$d.pkg].targets | Where-Object { $_.kind -contains 'proc-macro' }).Count) {
                $queue.Enqueue($d.pkg)
            }
        }
    }
    # Canonical licence bodies for the few crates whose published package omits
    # licence files. Their Cargo.toml SPDX declaration is recorded in the entry.
    $mit = $metadata.packages | Where-Object { $_.name -eq 'crypto-common' } | Select-Object -First 1
    $fallback = @{
        MIT = Join-Path $destination 'texts/MIT.txt'
        'Apache-2.0' = Join-Path (Split-Path $mit.manifest_path) 'LICENSE-APACHE'
    }
    $crates = @($seen.Keys | ForEach-Object { $packages[$_] } |
        Where-Object { $metadata.workspace_members -notcontains $_.id } | Sort-Object name, version |
        ForEach-Object {
            $p = $_
            if (-not $p.license) { throw ('Missing SPDX declaration: ' + $p.name) }
            $files = @(Get-ChildItem -LiteralPath (Split-Path $p.manifest_path) -File |
                Where-Object { $_.Name -match '^(licen[cs]e|copying|unlicense|copyright|notice)' } | Sort-Object Name)
            $refs = @($files | ForEach-Object { Add-Text $_.FullName } | Select-Object -Unique)
            $spdx = $p.license.Replace('/', ' OR ')
            if (-not $refs.Count) {
                $refs = @($spdx -split '\s+OR\s+' | ForEach-Object {
                    if (-not $fallback.ContainsKey($_)) { throw ('No offline licence body for ' + $p.name) }
                    Add-Text $fallback[$_]
                })
            }
            [ordered]@{ component = $p.name; version = $p.version; license = $spdx; category = 'crate'
                texts = $refs; homepage = [string]$p.homepage; repository = [string]$p.repository }
        })
    # Non-crate provenance is deliberately maintained by hand, separately from
    # Cargo's graph. Never infer OtterZip's statically linked dependencies here.
    $components = @()
    $manifestPath = Join-Path $destination 'third-party.json'
    if (Test-Path -LiteralPath $manifestPath) {
        $components = @((Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json).entries |
            Where-Object { $_.category -ne 'crate' })
    }
    if (-not $components.Count) { throw 'Hand-maintained non-crate section is required.' }
    $manifest = [ordered]@{ format = 1; entries = @($crates) + @($components) }
    Write-Utf8 $manifestPath ($manifest | ConvertTo-Json -Depth 12)
    $checksums = @(Get-Content -LiteralPath (Join-Path $assetRoot 'SHA256SUMS') |
        Where-Object { $_ -notmatch ' \*licenses/' })
    $checksums += @(Get-ChildItem -LiteralPath $destination -File -Recurse | Sort-Object FullName | ForEach-Object {
        (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant() +
            ' *' + $_.FullName.Substring($assetRoot.Length + 1).Replace('\', '/')
    })
    Write-Utf8 (Join-Path $assetRoot 'SHA256SUMS') ($checksums -join "`n")
    Write-Output ('Third parties: {0} crates + {1} non-crate components. Review before shipping.' -f $crates.Count, $components.Count)
} finally { Pop-Location }
