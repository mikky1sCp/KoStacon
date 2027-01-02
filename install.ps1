# KoStacon Windows installer (PowerShell 5+ / PowerShell 7).
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File install.ps1
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Version 0.8.0 -BinDir "$env:LOCALAPPDATA\KoStacon\bin"
#
# Downloads the Windows x86_64 release zip, verifies SHA256SUMS.minisig and
# the archive SHA-256, extracts the binaries, adds the directory to the user
# PATH and prints the next command. No admin rights are required.
# KoStacon is TESTNET ONLY. No telemetry. Updates are always signature-verified.
param(
    [string]$Version = $(if ($env:KOSTACON_VERSION) { $env:KOSTACON_VERSION } else { "0.8.0" }),
    [string]$BinDir = $(if ($env:KOSTACON_INSTALL_DIR) { $env:KOSTACON_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "KoStacon\bin" }),
    [string]$BaseUrl = $(if ($env:KOSTACON_BASE_URL) { $env:KOSTACON_BASE_URL } else { "https://github.com/mikky1sCp/KoStacon/releases/download" }),
    [ValidateSet("node", "wallet", "cli", "all")]
    [string]$Component = $(if ($env:KOSTACON_COMPONENT) { $env:KOSTACON_COMPONENT } else { "all" }),
    [switch]$NoModifyPath,
    [switch]$DryRun
)

$ErrorActionPreference = "Stop"
$Version = $Version.TrimStart("v")
$Target = "x86_64-pc-windows-msvc"
$ReleaseBase = "$($BaseUrl.TrimEnd('/'))/v$Version"
$Archive = "kostacon-v$Version-$Target.zip"
$ArchiveUrl = "$ReleaseBase/$Archive"
$SumsUrl = "$ReleaseBase/SHA256SUMS"
$SumsSigUrl = "$SumsUrl.minisig"
$DefaultReleasePublicKey = "RWQbCrXMeVFnRUEHJAEKCKbFTJqndVYqQu1AjFAr+tNWAxCQgHkHXiI4"
$ReleasePublicKey = $(if ($env:KOSTACON_RELEASE_PUBLIC_KEY) { $env:KOSTACON_RELEASE_PUBLIC_KEY } else { $DefaultReleasePublicKey })
$MinisignVersion = "2.0.1"
$MinisignWin64Sha256 = "c96dba875b7b8ad9c0e5f1341182ee1854f03f8b0315dfd7faa39a9770297bf9"

Write-Host "KoStacon installer (TESTNET ONLY - never use with real funds)"
Write-Host "  version:  $Version"
Write-Host "  target:   $Target"
Write-Host "  component: $Component"
Write-Host "  bin dir:  $BinDir"
Write-Host "  download: $ArchiveUrl"

if ($DryRun) { exit 0 }

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("kostacon-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

function Get-Sha256([string]$Path) {
    return (Get-FileHash -Algorithm SHA256 -Path $Path).Hash.ToLowerInvariant()
}

function Resolve-Minisign {
    $existing = Get-Command minisign -ErrorAction SilentlyContinue
    if ($existing) { return $existing.Source }
    Write-Host "minisign was not found; downloading the pinned minisign v$MinisignVersion verifier ..."
    $archive = Join-Path $tmp "minisign-win64.zip"
    Invoke-WebRequest -UseBasicParsing -Uri "https://github.com/jedisct1/minisign/releases/download/$MinisignVersion/minisign-$MinisignVersion-win64.zip" -OutFile $archive
    $actual = Get-Sha256 $archive
    if ($actual -ne $MinisignWin64Sha256) {
        throw "pinned minisign bootstrap archive checksum mismatch (expected $MinisignWin64Sha256, got $actual)"
    }
    $dest = Join-Path $tmp "minisign"
    Expand-Archive -Path $archive -DestinationPath $dest -Force
    $arch = "x86_64"
    try {
        if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq [System.Runtime.InteropServices.Architecture]::Arm64) { $arch = "aarch64" }
    } catch { $arch = "x86_64" }
    $exe = Join-Path $dest "minisign-win64\$arch\minisign.exe"
    if (-not (Test-Path $exe)) { throw "pinned minisign bootstrap did not contain minisign.exe for $arch" }
    return $exe
}

try {
    if ($ReleasePublicKey -ne $DefaultReleasePublicKey) {
        Write-Warning "using non-default KOSTACON_RELEASE_PUBLIC_KEY override for signature verification"
    }
    Write-Host "Downloading SHA256SUMS ..."
    $sumsPath = Join-Path $tmp "SHA256SUMS"
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $SumsUrl -OutFile $sumsPath
    } catch {
        throw "SHA256SUMS could not be downloaded; refusing to install an unverified binary. ($($_.Exception.Message))"
    }
    $sigPath = Join-Path $tmp "SHA256SUMS.minisig"
    Write-Host "Downloading SHA256SUMS.minisig ..."
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $SumsSigUrl -OutFile $sigPath
    } catch {
        throw "SHA256SUMS.minisig could not be downloaded; refusing to install without a verified signature. ($($_.Exception.Message))"
    }
    $minisignExe = Resolve-Minisign
    & $minisignExe -V -m $sumsPath -x $sigPath -P $ReleasePublicKey
    if ($LASTEXITCODE -ne 0) { throw "minisign signature verification failed for SHA256SUMS; refusing to install" }
    Write-Host "minisign signature verified: SHA256SUMS"

    Write-Host "Downloading $Archive ..."
    $archivePath = Join-Path $tmp $Archive
    Invoke-WebRequest -UseBasicParsing -Uri $ArchiveUrl -OutFile $archivePath
    $expected = $null
    foreach ($line in Get-Content -Path $sumsPath) {
        $parts = ($line.Trim() -split '\s+', 2)
        if ($parts.Count -eq 2) {
            $name = $parts[1].TrimStart('*').TrimStart('.', '/', '\')
            if ($name -eq $Archive) { $expected = $parts[0].ToLowerInvariant(); break }
        }
    }
    if (-not $expected) { throw "$Archive is missing from SHA256SUMS" }
    $actual = Get-Sha256 $archivePath
    if ($actual -ne $expected) {
        throw "SHA-256 mismatch for $Archive (expected $expected, got $actual)"
    }
    Write-Host "SHA-256 verified: $Archive"

    $extractDir = Join-Path $tmp "extract"
    Expand-Archive -Path $archivePath -DestinationPath $extractDir -Force
    $srcDir = $extractDir
    if (-not (Test-Path (Join-Path $srcDir "kostacond.exe")) -and -not (Test-Path (Join-Path $srcDir "kostacon-node.exe"))) {
        $sub = Get-ChildItem -Path $srcDir -Directory | Select-Object -First 1
        if ($sub) { $srcDir = $sub.FullName }
    }
    New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
    $allNames = @("kostacon.exe", "kostacond.exe", "kostacon-node.exe", "kostacon-wallet-gui.exe", "kostacon-wallet-cli.exe", "kostacon-wallet-tui.exe", "kostacon-devnet.exe", "kostacon-doctor.exe", "kostacon-faucet.exe", "kostacon-explorer.exe", "kostacon-testnet-health.exe", "kostacon-release.exe")
    switch ($Component) {
        "node" { $names = @("kostacon.exe", "kostacond.exe", "kostacon-node.exe", "kostacon-doctor.exe") }
        "wallet" { $names = @("kostacon.exe", "kostacon-wallet-gui.exe", "kostacon-wallet-cli.exe", "kostacon-wallet-tui.exe", "kostacon-devnet.exe", "kostacon-doctor.exe") }
        "cli" { $names = @("kostacon.exe", "kostacon-wallet-cli.exe", "kostacon-wallet-tui.exe", "kostacon-devnet.exe", "kostacon-doctor.exe", "kostacon-faucet.exe", "kostacon-explorer.exe", "kostacon-testnet-health.exe", "kostacon-release.exe") }
        default { $names = $allNames }
    }
    $installed = @()
    foreach ($name in $names) {
        $src = Join-Path $srcDir $name
        if (Test-Path $src) {
            Copy-Item -Path $src -Destination (Join-Path $BinDir $name) -Force
            $installed += $name
        }
    }
    if ($installed.Count -eq 0) { throw "the archive did not contain KoStacon binaries" }
    Write-Host "Installed: $($installed -join ', ')"
    Write-Host "  into: $BinDir"

    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $entries = @()
    if ($userPath) { $entries = $userPath -split ';' | Where-Object { $_ -ne "" } }
    if (-not ($entries | Where-Object { $_.TrimEnd('\') -ieq $BinDir.TrimEnd('\') })) {
        if (-not $NoModifyPath) {
            $newPath = (@($entries) + $BinDir) -join ';'
            [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
            Write-Host "Added $BinDir to the user PATH (open a new terminal to use it)."
        } else {
            Write-Host "Add this directory to PATH manually: $BinDir"
        }
    }
    $env:Path = "$BinDir;$env:Path"

    Write-Host ""
    Write-Host "Next step: open the wallet with 'kostacon' (first run starts onboarding)."
    Write-Host "For a throwaway local test network, run 'kostacon-devnet up', then 'kostacon'."
    Write-Host "Diagnostics: kostacon-doctor"
    Write-Host "KoStacon is TESTNET ONLY - coins have no real value."
} finally {
    Remove-Item -Recurse -Force -Path $tmp -ErrorAction SilentlyContinue
}
