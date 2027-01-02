#Requires -Version 5.1
<#
.SYNOPSIS
    Build the KoStacon Windows installer (.msi) with WiX Toolset v5.

.DESCRIPTION
    Validates the release executables, stages them (including the
    kostacon-node.exe alias when BinDir does not already contain it), compiles
    packaging/windows/kostacon.wxs with the WixUI_FeatureTree wizard and writes
    kostacon-v<Version>-x86_64-pc-windows-msvc.msi.

    Signing is opt-in: supply -CertPfxPath (or KOSTACON_WINDOWS_CERT_PFX) and
    -CertPassword (or KOSTACON_WINDOWS_CERT_PASSWORD). When no certificate is
    supplied the MSI is left UNSIGNED and the script emits an explicit warning.
    A supplied certificate that fails to sign or verify is a hard error.

.PARAMETER Version
    Application version, x.y.z (a single leading "v" is accepted). Used in the
    output file name, ARP comments and summary information.

.PARAMETER BinDir
    Directory containing the Windows release .exe files (for example
    target/x86_64-pc-windows-msvc/release or an extracted release archive).

.PARAMETER OutDir
    Directory that receives the MSI. Created when missing.

.PARAMETER InstallerVersion
    Optional MSI ProductVersion override (x.y.z). Defaults to Version.

.PARAMETER WixPath
    WiX CLI command or full path to wix.exe. Default: wix (from PATH).

.PARAMETER WixVersion
    WiX version this source is tested with. Default and CI pin: 5.0.2.

.PARAMETER UiExtension
    WixToolset.UI.wixext extension reference (default) or a full path to
    WixToolset.UI.wixext.dll for offline builds.

.PARAMETER CertPfxPath
    Optional Authenticode PFX. Defaults to $env:KOSTACON_WINDOWS_CERT_PFX.

.PARAMETER CertPassword
    Optional PFX password. Defaults to $env:KOSTACON_WINDOWS_CERT_PASSWORD.
    Prefer the environment variable so the password is not in shell history.

.PARAMETER TimestampUrl
    RFC 3161 timestamp URL used with signtool. Default: http://timestamp.digicert.com.

.EXAMPLE
    pwsh -File packaging/windows/build-msi.ps1 -Version 0.8.0 `
        -BinDir target/x86_64-pc-windows-msvc/release -OutDir dist
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateNotNullOrEmpty()]
    [string]$Version,

    [Parameter(Mandatory = $true)]
    [ValidateNotNullOrEmpty()]
    [string]$BinDir,

    [Parameter(Mandatory = $true)]
    [ValidateNotNullOrEmpty()]
    [string]$OutDir,

    [string]$InstallerVersion,

    [string]$WixPath = 'wix',

    [string]$WixVersion = '5.0.2',

    [string]$UiExtension = 'WixToolset.UI.wixext',

    [string]$CertPfxPath = $env:KOSTACON_WINDOWS_CERT_PFX,

    [string]$CertPassword = $env:KOSTACON_WINDOWS_CERT_PASSWORD,

    [string]$TimestampUrl = 'http://timestamp.digicert.com'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Resolve-NumericVersion {
    param(
        [Parameter(Mandatory = $true)][string]$Value,
        [Parameter(Mandatory = $true)][string]$Label
    )

    $clean = $Value.Trim()
    if ($clean -match '^[vV]') { $clean = $clean.Substring(1) }
    if ($clean -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') {
        throw "$Label '$Value' must be a numeric x.y.z version (for example 0.8.0). MSI ProductVersion cannot contain a pre-release suffix."
    }
    $parts = $clean.Split('.')
    if ([int]$parts[0] -gt 255 -or [int]$parts[1] -gt 255 -or [int]$parts[2] -gt 65535) {
        throw "$Label '$Value' is outside the MSI ProductVersion range (major <= 255, minor <= 255, build <= 65535)."
    }
    return $clean
}

function Assert-X64Pe {
    param([Parameter(Mandatory = $true)][string]$Path)

    $stream = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
    try {
        if ($stream.Length -lt 0x40) { throw "not a PE executable (file too short)" }
        $reader = New-Object System.IO.BinaryReader($stream)
        $stream.Position = 0x3C
        $peOffset = $reader.ReadInt32()
        if ($peOffset -lt 0 -or ($peOffset + 6) -gt $stream.Length) { throw "not a PE executable (invalid header offset)" }
        $stream.Position = $peOffset
        if ($reader.ReadUInt32() -ne 0x00004550) { throw "not a PE executable (missing PE signature)" }
        $machine = $reader.ReadUInt16()
        if ($machine -ne 0x8664) {
            throw ("PE machine is 0x{0:X4}; the KoStacon MSI is x64-only and requires x86_64 PE files (0x8664)." -f $machine)
        }
    }
    finally {
        $stream.Dispose()
    }
}

function Find-SignTool {
    $cmd = Get-Command 'signtool.exe' -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }

    $roots = New-Object System.Collections.Generic.List[string]
    if (${env:ProgramFiles(x86)} ) { $roots.Add((Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin')) }
    if ($env:ProgramFiles) { $roots.Add((Join-Path $env:ProgramFiles 'Windows Kits\10\bin')) }
    foreach ($root in $roots) {
        if (-not (Test-Path -LiteralPath $root)) { continue }
        $candidate = Get-ChildItem -LiteralPath $root -Recurse -Filter 'signtool.exe' -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\signtool\.exe$' } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($candidate) { return $candidate.FullName }
    }
    return $null
}

$scriptDir = $PSScriptRoot
$repoRoot = Split-Path -Parent (Split-Path -Parent $scriptDir)
$wxsPath = Join-Path $scriptDir 'kostacon.wxs'
$assetDir = Join-Path (Join-Path $repoRoot 'packaging') 'common\assets'
$licensePath = Join-Path $scriptDir 'License.rtf'

$Version = Resolve-NumericVersion -Value $Version -Label 'Version'
if ([string]::IsNullOrWhiteSpace($InstallerVersion)) {
    $InstallerVersion = $Version
}
else {
    $InstallerVersion = Resolve-NumericVersion -Value $InstallerVersion -Label 'InstallerVersion'
}

if (-not (Test-Path -LiteralPath $wxsPath -PathType Leaf)) { throw "WiX source not found: $wxsPath" }
foreach ($asset in @('kostacon.ico', 'wix-banner.bmp', 'wix-dialog.bmp')) {
    $assetPath = Join-Path $assetDir $asset
    if (-not (Test-Path -LiteralPath $assetPath -PathType Leaf)) {
        throw "Missing installer asset: $assetPath. Regenerate with: python packaging/common/make_brand_assets.py"
    }
}
if (-not (Test-Path -LiteralPath $licensePath -PathType Leaf)) {
    throw "Missing license RTF: $licensePath. Regenerate with: python packaging/common/make_license_rtf.py"
}
if (-not (Test-Path -LiteralPath $BinDir -PathType Container)) { throw "BinDir is not a directory: $BinDir" }
$binFull = (Resolve-Path -LiteralPath $BinDir).Path
if (-not (Test-Path -LiteralPath $OutDir)) { New-Item -ItemType Directory -Force -Path $OutDir | Out-Null }
$outFull = (Resolve-Path -LiteralPath $OutDir).Path

# Resolve the WiX CLI (PATH command or explicit file path).
$wixExe = $null
if (Test-Path -LiteralPath $WixPath -PathType Leaf) {
    $wixExe = (Resolve-Path -LiteralPath $WixPath).Path
}
else {
    $wixCommand = Get-Command $WixPath -ErrorAction SilentlyContinue
    if ($wixCommand) { $wixExe = $wixCommand.Source }
}
if (-not $wixExe) {
    throw ("WiX CLI '$WixPath' was not found. Install WiX Toolset $WixVersion and the UI extension, then rerun:" + [Environment]::NewLine +
        "  dotnet tool install --global wix --version $WixVersion" + [Environment]::NewLine +
        "  wix extension add -g WixToolset.UI.wixext/$WixVersion")
}
$wixVersionText = (& $wixExe --version 2>&1 | Out-String).Trim()
if ($LASTEXITCODE -ne 0) { throw "Failed to run '$wixExe --version' (exit code $LASTEXITCODE)." }
Write-Host "WiX: $wixVersionText ($wixExe)"
if ($wixVersionText -notmatch ("^" + [regex]::Escape($WixVersion))) {
    Write-Warning "This MSI source is tested with WiX $WixVersion but '$wixExe' reports '$wixVersionText'. Continuing; verify failures against $WixVersion."
}
if (Test-Path -LiteralPath $UiExtension -PathType Leaf) {
    $UiExtension = (Resolve-Path -LiteralPath $UiExtension).Path
}
if ([string]::IsNullOrWhiteSpace($TimestampUrl)) { throw "TimestampUrl must not be empty when signing is requested." }

$stageRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("kostacon-msi-" + [guid]::NewGuid().ToString('N'))
$stageBin = Join-Path $stageRoot 'bin'
New-Item -ItemType Directory -Force -Path $stageBin | Out-Null

try {
    $required = @(
        'kostacon.exe', 'kostacond.exe', 'kostacon-wallet-gui.exe', 'kostacon-wallet-cli.exe',
        'kostacon-wallet-tui.exe', 'kostacon-devnet.exe', 'kostacon-doctor.exe',
        'kostacon-faucet.exe', 'kostacon-explorer.exe', 'kostacon-testnet-health.exe'
    )
    $missing = @($required | Where-Object { -not (Test-Path -LiteralPath (Join-Path $binFull $_) -PathType Leaf) })
    if ($missing.Count -gt 0) { throw ("BinDir is missing required executable(s): " + ($missing -join ', ')) }
    foreach ($name in $required) {
        Copy-Item -LiteralPath (Join-Path $binFull $name) -Destination (Join-Path $stageBin $name) -Force
    }

    $aliasSource = Join-Path $binFull 'kostacon-node.exe'
    $aliasDestination = Join-Path $stageBin 'kostacon-node.exe'
    if (Test-Path -LiteralPath $aliasSource -PathType Leaf) {
        Copy-Item -LiteralPath $aliasSource -Destination $aliasDestination -Force
    }
    else {
        Copy-Item -LiteralPath (Join-Path $binFull 'kostacond.exe') -Destination $aliasDestination -Force
        Write-Warning "kostacon-node.exe is not in BinDir; staged it as a copy of kostacond.exe (the same alias the release archive ships)."
    }

    foreach ($exe in (Get-ChildItem -LiteralPath $stageBin -Filter '*.exe' | Sort-Object Name)) {
        try { Assert-X64Pe -Path $exe.FullName }
        catch { throw ("{0}: {1}" -f $exe.Name, $_.Exception.Message) }
    }

    $msiName = "kostacon-v$Version-x86_64-pc-windows-msvc.msi"
    $msiPath = Join-Path $outFull $msiName
    if (Test-Path -LiteralPath $msiPath) { Remove-Item -LiteralPath $msiPath -Force }

    $buildArgs = @(
        'build', $wxsPath,
        '-arch', 'x64',
        '-ext', $UiExtension,
        '-culture', 'en-us',
        '-d', "Version=$Version",
        '-d', "InstallerVersion=$InstallerVersion",
        '-d', "BinDir=$stageBin",
        '-d', ("IconPath=" + (Join-Path $assetDir 'kostacon.ico')),
        '-d', ("BannerPath=" + (Join-Path $assetDir 'wix-banner.bmp')),
        '-d', ("DialogPath=" + (Join-Path $assetDir 'wix-dialog.bmp')),
        '-d', ("LicensePath=" + $licensePath),
        '-o', $msiPath,
        '-pdbtype', 'none'
    )
    Write-Host "Building $msiName (application $Version, MSI ProductVersion $InstallerVersion)"
    & $wixExe @buildArgs
    if ($LASTEXITCODE -ne 0) { throw "wix build failed with exit code $LASTEXITCODE." }
    if (-not (Test-Path -LiteralPath $msiPath -PathType Leaf)) { throw "wix build reported success but $msiPath was not created." }

    if ([string]::IsNullOrWhiteSpace($CertPfxPath)) {
        Write-Warning ("Authenticode signing skipped: no certificate supplied. {0} is UNSIGNED. Provide -CertPfxPath or KOSTACON_WINDOWS_CERT_PFX (plus KOSTACON_WINDOWS_CERT_PASSWORD / -CertPassword) to sign." -f $msiPath)
    }
    else {
        try {
            if (-not (Test-Path -LiteralPath $CertPfxPath -PathType Leaf)) { throw "Certificate file not found: $CertPfxPath" }
            $pfxFull = (Resolve-Path -LiteralPath $CertPfxPath).Path
            $signTool = Find-SignTool
            if (-not $signTool) { throw "A certificate was supplied but signtool.exe was not found. Install the Windows SDK signing tools and rerun." }
            $signArgs = @('sign', '/fd', 'SHA256', '/f', $pfxFull, '/tr', $TimestampUrl, '/td', 'SHA256')
            if (-not [string]::IsNullOrEmpty($CertPassword)) { $signArgs += @('/p', $CertPassword) }
            $signArgs += $msiPath
            Write-Host "Signing $msiPath with signtool (certificate: $pfxFull, timestamp: $TimestampUrl)"
            & $signTool @signArgs
            if ($LASTEXITCODE -ne 0) { throw "signtool failed with exit code $LASTEXITCODE. The MSI must not be shipped as signed." }
            $signature = Get-AuthenticodeSignature -LiteralPath $msiPath
            if ($signature.Status -ne 'Valid') {
                throw "Authenticode signature verification failed: status=$($signature.Status), message=$($signature.StatusMessage). The MSI must not be shipped as signed."
            }
            Write-Host ("Authenticode signature valid: " + $signature.SignerCertificate.Subject)
        }
        catch {
            # Never leave an unsigned or partially signed MSI at the release path.
            if (Test-Path -LiteralPath $msiPath) { Remove-Item -LiteralPath $msiPath -Force -ErrorAction SilentlyContinue }
            throw
        }
    }

    $size = (Get-Item -LiteralPath $msiPath).Length
    $hash = (Get-FileHash -LiteralPath $msiPath -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host ("Built {0} ({1:N0} bytes)" -f $msiPath, $size)
    Write-Host ("SHA-256: {0}" -f $hash)
}
finally {
    if (Test-Path -LiteralPath $stageRoot) { Remove-Item -LiteralPath $stageRoot -Recurse -Force -ErrorAction SilentlyContinue }
}
