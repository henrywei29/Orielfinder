# Windows PowerShell 5.1
# Generate and self-validate an OrielFolder update.json manifest from an installer file.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$InstallerPath,

    [Parameter(Mandatory = $true)]
    [string]$Version,

    [Parameter(Mandatory = $true)]
    [string]$Url,

    [Parameter(Mandatory = $true)]
    [string]$NotesPath,

    [Parameter(Mandatory = $true)]
    [string]$OutputPath,

    [string]$Released = (Get-Date -Format 'yyyy-MM-dd'),

    [switch]$DevLoopback
)

$ErrorActionPreference = 'Stop'

$MaxManifestBytes = 65536
$MinInstallerBytes = 1
$MaxInstallerBytes = 200 * 1024 * 1024
$MaxNotesChars = 4000
$ReleaseAllowedHosts = @(
    'github.com',
    'objects.githubusercontent.com',
    'release-assets.githubusercontent.com'
)

function Test-VersionTriplet([string]$Value) {
    if ($Value -notmatch '^[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}$') {
        throw "Invalid version '$Value'. Expected major.minor.patch (0..65535)."
    }
    foreach ($part in $Value.Split('.')) {
        if ([int]$part -lt 0 -or [int]$part -gt 65535) {
            throw "Version segment out of range in '$Value'."
        }
    }
}

function Test-UpdateUrl([string]$Value, [bool]$Loopback) {
    if ([string]::IsNullOrEmpty($Value)) {
        throw 'URL must not be empty.'
    }
    if ($Value -match '[\x00-\x20\x7f\\#]') {
        throw "URL contains disallowed characters: $Value"
    }
    $sep = $Value.IndexOf('://')
    if ($sep -le 0) {
        throw "URL missing scheme: $Value"
    }
    $scheme = $Value.Substring(0, $sep).ToLowerInvariant()
    $rest = $Value.Substring($sep + 3)
    $slash = $rest.IndexOf('/')
    if ($slash -le 0) {
        throw "URL missing path: $Value"
    }
    $authority = $rest.Substring(0, $slash)
    if ($authority.Contains('@') -or $authority.Contains('?') -or $authority.Contains('[') -or $authority.Contains(']')) {
        throw "URL authority is invalid or contains userinfo: $Value"
    }
    $parts = $authority.Split(':')
    if ($parts.Length -gt 2) {
        throw "URL authority has invalid port syntax: $Value"
    }
    $hostName = $parts[0].ToLowerInvariant()
    $portStr = if ($parts.Length -eq 2) { $parts[1] } else { $null }

    if ($Loopback) {
        if ($scheme -ne 'http') {
            throw "Dev loopback URL must use http://: $Value"
        }
        if ($hostName -ne '127.0.0.1') {
            throw "Dev loopback URL host must be 127.0.0.1: $Value"
        }
        $port = 0
        if ([string]::IsNullOrEmpty($portStr) -or $portStr -notmatch '^[0-9]{1,5}$' -or
            -not [int]::TryParse($portStr, [ref]$port) -or $port -lt 1 -or $port -gt 65535) {
            throw "Dev loopback URL must include an explicit port 1..65535: $Value"
        }
    } else {
        if ($scheme -ne 'https') {
            throw "Release URL must use https://: $Value"
        }
        if ($ReleaseAllowedHosts -notcontains $hostName) {
            throw "Release URL host '$hostName' is not in the allowlist."
        }
        if ($null -ne $portStr) {
            if ($portStr -ne '443') {
                throw "Release URL must not specify a non-443 port: $Value"
            }
        }
    }
}

function Sanitize-NoteText([string]$Text) {
    $normalized = $Text -replace "`r`n", "`n" -replace "`r", "`n"
    $sb = New-Object System.Text.StringBuilder
    $count = 0
    foreach ($ch in $normalized.ToCharArray()) {
        $code = [int]$ch
        if ($ch -eq "`n" -or $ch -eq "`t") {
            # Allowed whitespace controls.
        } elseif ([char]::IsControl($ch) -or
            ($code -ge 0x202A -and $code -le 0x202E) -or
            ($code -ge 0x2066 -and $code -le 0x2069) -or
            $code -eq 0x200E -or $code -eq 0x200F) {
            continue
        }
        if ($count -ge $MaxNotesChars) { break }
        [void]$sb.Append($ch)
        $count++
    }
    return $sb.ToString()
}

Test-VersionTriplet $Version
Test-UpdateUrl $Url ([bool]$DevLoopback)

if ([string]::IsNullOrWhiteSpace($Released) -or $Released.Trim().Length -gt 64) {
    throw "Invalid released date: '$Released'."
}
$Released = (Sanitize-NoteText $Released).Trim()

if (-not (Test-Path -LiteralPath $InstallerPath -PathType Leaf)) {
    throw "Installer file not found: $InstallerPath"
}
$installerItem = Get-Item -LiteralPath $InstallerPath
$size = [int64]$installerItem.Length
if ($size -lt $MinInstallerBytes -or $size -gt $MaxInstallerBytes) {
    throw "Installer size $size bytes is outside allowed range ($MinInstallerBytes..$MaxInstallerBytes)."
}
$sha256 = (Get-FileHash -LiteralPath $installerItem.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
if ($sha256 -notmatch '^[0-9a-f]{64}$') {
    throw "Unexpected SHA-256 hash: $sha256"
}

if (-not (Test-Path -LiteralPath $NotesPath -PathType Leaf)) {
    throw "Notes JSON file not found: $NotesPath"
}
$notesRaw = [IO.File]::ReadAllText((Get-Item -LiteralPath $NotesPath).FullName, [Text.UTF8Encoding]::new($false))
$notesObj = $notesRaw | ConvertFrom-Json
if ($null -eq $notesObj -or $notesObj -is [Array] -or $notesObj -is [string] -or $notesObj -is [ValueType]) {
    throw 'Notes file must be a JSON object mapping language codes to strings.'
}

$notesMap = [ordered]@{}
foreach ($prop in $notesObj.PSObject.Properties) {
    if ($prop.Value -isnot [string]) {
        throw "Notes entry '$($prop.Name)' must be a string."
    }
    $notesMap[$prop.Name] = Sanitize-NoteText $prop.Value
}
if (-not $notesMap.Contains('en') -or [string]::IsNullOrWhiteSpace($notesMap['en'])) {
    throw "Notes JSON must contain a non-empty 'en' entry."
}

$manifest = [ordered]@{
    schema    = 1
    version   = $Version
    released  = $Released
    notes     = $notesMap
    installer = [ordered]@{
        url    = $Url
        size   = $size
        sha256 = $sha256
    }
}

$jsonText = ($manifest | ConvertTo-Json -Depth 4) + "`n"
$utf8NoBom = [Text.UTF8Encoding]::new($false)
$jsonBytes = $utf8NoBom.GetBytes($jsonText)

# Self-check before writing output.
if ($jsonBytes.Length -gt $MaxManifestBytes) {
    throw "Generated manifest is $($jsonBytes.Length) bytes, exceeding limit of $MaxManifestBytes bytes."
}
$parsed = $utf8NoBom.GetString($jsonBytes) | ConvertFrom-Json
if ([int]$parsed.schema -ne 1 -or
    $parsed.version -cne $Version -or
    [string]::IsNullOrWhiteSpace($parsed.notes.en) -or
    $parsed.installer.url -cne $Url -or
    [int64]$parsed.installer.size -ne $size -or
    $parsed.installer.sha256 -cne $sha256) {
    throw 'Manifest self-validation failed.'
}

$outFull = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputPath)
$outParent = Split-Path -Path $outFull -Parent
if ($outParent -and -not (Test-Path -LiteralPath $outParent)) {
    [IO.Directory]::CreateDirectory($outParent) | Out-Null
}
$tmpPath = "$outFull.tmp"
[IO.File]::WriteAllBytes($tmpPath, $jsonBytes)
Move-Item -LiteralPath $tmpPath -Destination $outFull -Force

Write-Output "Manifest: $outFull"
Write-Output "Version:  $Version"
Write-Output "Size:     $size bytes"
Write-Output "SHA-256:  $sha256"
