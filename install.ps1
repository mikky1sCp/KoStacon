# KoStacon Windows installer (PowerShell 5+ / PowerShell 7).
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File install.ps1
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Version 0.7.0 -BinDir "$env:LOCALAPPDATA\KoStacon\bin"
#
# Downloads the Windows x86_64 release zip, verifies SHA-256 against the
# published SHA256SUMS, extracts the binaries, adds the directory to the user
# PATH and prints the next command. No admin rights are required.
# KoStacon is TESTNET ONLY. No telemetry, no auto-update.
param(
    [string]$Version = $(if ($env:KOSTACON_VERSION) { $env:KOSTACON_VERSION } else { "0.7.0" }),
    [string]$BinDir = $(if ($env:KOSTACON_INSTALL_DIR) { $env:KOSTACON_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "KoStacon\bin" }),
    [string]$BaseUrl = $(if ($env:KOSTACON_BASE_URL) { $env:KOSTACON_BASE_URL } else { "https://github.com/mikky1sCp/KoStacon/releases/download" }),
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

Write-Host "KoStacon installer (TESTNET ONLY - never use with real funds)"
Write-Host "  version:  $Version"
Write-Host "  target:   $Target"
Write-Host "  bin dir:  $BinDir"
Write-Host "  download: $ArchiveUrl"

if ($DryRun) { exit 0 }

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("kostacon-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

function Get-Sha256([string]$Path) {
    return (Get-FileHash -Algorithm SHA256 -Path $Path).Hash.ToLowerInvariant()
}

try {
    Write-Host "Downloading $Archive ..."
    Invoke-WebRequest -UseBasicParsing -Uri $ArchiveUrl -OutFile (Join-Path $tmp $Archive)
    $sumsPath = Join-Path $tmp "SHA256SUMS"
    Write-Host "Downloading SHA256SUMS ..."
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $SumsUrl -OutFile $sumsPath
    } catch {
        throw "SHA256SUMS could not be downloaded; refusing to install an unverified binary. ($($_.Exception.Message))"
    }
    $expected = $null
    foreach ($line in Get-Content -Path $sumsPath) {
        $parts = ($line.Trim() -split '\s+', 2)
        if ($parts.Count -eq 2) {
            $name = $parts[1].TrimStart('*').TrimStart('.', '/', '\')
            if ($name -eq $Archive) { $expected = $parts[0].ToLowerInvariant(); break }
        }
    }
    if (-not $expected) { throw "$Archive is missing from SHA256SUMS" }
    $archivePath = Join-Path $tmp $Archive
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
    $names = @("kostacond.exe", "kostacon-node.exe", "kostacon-wallet-cli.exe", "kostacon-wallet-tui.exe", "kostacon-wallet-gui.exe", "kostacon-devnet.exe", "kostacon-doctor.exe", "kostacon-faucet.exe", "kostacon-explorer.exe", "kostacon-testnet-health.exe")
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
    Write-Host "Next step: start a local test devnet and create your first wallet:"
    Write-Host "  kostacon-devnet up"
    Write-Host "Then open the GUI with the printed --home path, or read QUICKSTART.md."
    Write-Host "Diagnostics: kostacon-doctor"
    Write-Host "KoStacon is TESTNET ONLY - coins have no real value."
} finally {
    Remove-Item -Recurse -Force -Path $tmp -ErrorAction SilentlyContinue
}
