# KoStacon Windows MSI

Builds the x64, per-machine KoStacon installer with the WiX Toolset v5:

```text
kostacon-v0.8.0-x86_64-pc-windows-msvc.msi
```

The payload is a directory of the Windows release `.exe` files: the unified
`kostacon` launcher, the node daemon, the wallet GUI, and the CLI/wallet/testnet
tools. The installer is a real MSI wizard with feature selection, an install
directory choice, Start Menu shortcuts and an optional post-install launch.

## Files

| File | Purpose |
| --- | --- |
| `kostacon.wxs` | WiX v5 MSI source (per-machine x64, `WixUI_FeatureTree` wizard). |
| `build-msi.ps1` | Build script: validates inputs, stages the binaries, runs `wix build`, optionally signs. |
| `License.rtf` | License text shown by the wizard. Generated from the repository `LICENSE` plus a testnet warning. |
| `../common/assets/kostacon.ico` | Application, Start Menu, ARP and installer icon. |
| `../common/assets/wix-banner.bmp`, `wix-dialog.bmp` | Branded wizard banner and dialog background (493x58 and 493x312, 24-bit BMP). |
| `../common/assets/kostacon.icns`, `kostacon-1024.png` | macOS icon and master PNG (shared assets). |
| `../common/make_brand_assets.py` | Regenerates the icon and WiX bitmap assets with Pillow. |
| `../common/make_license_rtf.py` | Regenerates `License.rtf` from the root `LICENSE`. |

## Prerequisites

- Windows 10/11 x64 (build host and target).
- PowerShell 5.1 or PowerShell 7.
- .NET SDK 8.x for the global `wix` .NET tool (`windows-latest` provides one).
- **WiX Toolset 5.0.2** and **WixToolset.UI.wixext 5.0.2**. Other WiX versions may work but are not what this source is pinned and tested against.
- The release executables for `x86_64-pc-windows-msvc`.

### Install the exact WiX toolchain

```powershell
dotnet tool install --global wix --version 5.0.2
# If wix is not found afterwards, this shell does not have the tools folder on PATH:
$env:PATH = "$env:USERPROFILE\.dotnet\tools;$env:PATH"
wix extension add -g WixToolset.UI.wixext/5.0.2
wix --version   # expected: 5.0.2+aa65968c...
```

`build-msi.ps1` passes `-ext WixToolset.UI.wixext`, which resolves from the
extension cache created by `wix extension add -g`. For an offline or air-gapped
build, pass the extension DLL directly instead:

```powershell
-UiExtension "C:\path\to\WixToolset.UI.wixext.dll"
```

### Exact CI commands (`windows-latest`)

The release workflow packages the Windows binaries with
`scripts/package_release.py`, extracts the resulting zip into `bins`, and calls
`build-msi.ps1` with that directory. The equivalent manual sequence is:

```powershell
# 1. Build and package the release archive (produces the same binaries the
#    portable zip ships, including kostacon.exe from kostacon-dist).
python scripts/package_release.py --target x86_64-pc-windows-msvc --out dist
Expand-Archive -Path dist/kostacon-v0.8.0-x86_64-pc-windows-msvc.zip -DestinationPath bins -Force

# 2. Install the pinned WiX CLI and wizard extension.
dotnet tool install --global wix --version 5.0.2
$env:PATH = "$env:USERPROFILE\.dotnet\tools;$env:PATH"
wix extension add -g WixToolset.UI.wixext/5.0.2

# 3. Build the MSI. Unsigned unless the certificate environment variables below
#    are set; an unsigned build succeeds with an explicit warning.
pwsh -NoProfile -File packaging/windows/build-msi.ps1 `
  -Version 0.8.0 `
  -BinDir bins `
  -OutDir dist
```

Expected artifact: `dist/kostacon-v0.8.0-x86_64-pc-windows-msvc.msi`. The
script prints its size and SHA-256; it does not write `SHA256SUMS` itself.

## Build locally

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File packaging\windows\build-msi.ps1 `
  -Version 0.8.0 `
  -BinDir target\x86_64-pc-windows-msvc\release `
  -OutDir dist
```

`-ExecutionPolicy Bypass` only applies to that process and is needed on hosts
whose policy blocks unsigned local scripts. With PowerShell 7 you can use
`pwsh -NoProfile -File packaging/windows/build-msi.ps1 ...`.

### Parameters

| Parameter | Required | Description |
| --- | --- | --- |
| `-Version` | yes | Application version. Numeric `x.y.z`; a single leading `v` is accepted and stripped. It becomes the file name, ARP comments and summary text. |
| `-BinDir` | yes | Directory with the release `.exe` files (`target/x86_64-pc-windows-msvc/release` or an extracted archive). |
| `-OutDir` | yes | Output directory for the MSI; created when missing. |
| `-InstallerVersion` | no | MSI `ProductVersion` override (`x.y.z`), default `-Version`. Use it for an installer-only rebuild so that MSI upgrade ordering moves forward. |
| `-WixPath` | no | `wix` command or full path to `wix.exe`. Default: `wix` from `PATH`. |
| `-WixVersion` | no | Version the source is tested with. Default: `5.0.2`. A mismatch only warns. |
| `-UiExtension` | no | Extension reference (default `WixToolset.UI.wixext`) or a full path to `WixToolset.UI.wixext.dll`. |
| `-CertPfxPath` | no | Authenticode PFX. Defaults to `$env:KOSTACON_WINDOWS_CERT_PFX`. |
| `-CertPassword` | no | PFX password. Defaults to `$env:KOSTACON_WINDOWS_CERT_PASSWORD`. Prefer the environment variable. |
| `-TimestampUrl` | no | RFC 3161 timestamp URL for `signtool`. Default `http://timestamp.digicert.com`. |

### Input validation and staging

- Required executables (all must exist as files in `BinDir`):
  `kostacon.exe`, `kostacond.exe`, `kostacon-wallet-gui.exe`,
  `kostacon-wallet-cli.exe`, `kostacon-wallet-tui.exe`, `kostacon-devnet.exe`,
  `kostacon-doctor.exe`, `kostacon-faucet.exe`, `kostacon-explorer.exe`,
  `kostacon-testnet-health.exe`.
- `kostacon-node.exe` is the node alias. If `BinDir` has it (for example an
  extracted release archive), it is used as-is. If it is missing (for example a
  raw `cargo` release directory), the script stages a copy of `kostacond.exe`
  under that name and prints a warning. This matches what the release archive
  builder does.
- Every staged `.exe` must be a valid PE with machine type `0x8664` (x64).
  Anything else fails before WiX runs, so the MSI cannot silently package x86,
  ARM64 or non-executable files.
- The version must be numeric `x.y.z` within MSI limits (major/minor <= 255,
  build <= 65535). Pre-release suffixes such as `0.8.0-rc.1` are rejected for
  MSI `ProductVersion`; pass a numeric `-InstallerVersion` with a numeric
  `-Version` if you need to package a pre-release, or extend this script.
- Binaries are copied to a private temporary staging folder and removed after
  the build; `BinDir` is never modified.

## What the MSI installs

Per-machine install (elevation required) into `[ProgramFiles64Folder]\KoStacon`
by default. `Package/@Scope="perMachine"`, `ALLUSERS=1`, 64-bit components.

| Feature ID | Wizard title | Default | Contents |
| --- | --- | --- | --- |
| `Launcher` (root) | KoStacon | Always on (`AllowAbsent="no"`) | `kostacon.exe`, Start Menu shortcut **KoStacon**, Start Menu folder cleanup. |
| `NodeDaemon` | Node daemon | On, optional | `kostacond.exe`, `kostacon-node.exe`. |
| `WalletGui` | Wallet GUI | On, optional | `kostacon-wallet-gui.exe`, Start Menu shortcut **KoStacon Wallet**. |
| `CliTools` | CLI tools | On, optional | `kostacon-wallet-cli.exe`, `kostacon-wallet-tui.exe`, `kostacon-devnet.exe`, `kostacon-doctor.exe`, `kostacon-faucet.exe`, `kostacon-explorer.exe`, `kostacon-testnet-health.exe`. |

Additional behavior:

- Start Menu shortcuts are placed in a `KoStacon` folder for all users of the machine. The wallet shortcut is part of the `WalletGui` feature, so it is absent when that feature is not installed.
- No PATH changes, services, firewall rules, file associations or auto-start entries are created.
- The MSI never launches the app from silent installs. The checkbox on the final wizard page controls the launch.
- Uninstall from Settings > Apps, or `msiexec /x kostacon-v0.8.0-x86_64-pc-windows-msvc.msi`.
- The fixed `UpgradeCode` is `EEC20032-6C7D-49CF-8813-FECF124CEA2B`. A fresh `ProductCode` is generated on every build and `<MajorUpgrade>` replaces older versions (downgrades are blocked). Do not change the `UpgradeCode` without planning upgrade and uninstall compatibility with earlier installs.
- `ARPHELPLINK` points at `https://get.kostacon.org`; `ARPURLINFOABOUT` at the GitHub repository.

### Wizard

The MSI uses WiX's built-in `WixUI_FeatureTree` dialog set:

1. Welcome
2. License agreement (`License.rtf`; must be accepted)
3. **Customize** — feature tree with `KoStacon` (required) and the three optional
   child features. Select a feature and click **Browse...** to change the
   installation folder. Select the top-level `KoStacon` feature to move the whole
   product; changing only a child feature moves only that feature's files.
4. Ready to install
5. Progress
6. Exit — **Launch KoStacon** checkbox, checked by default on a first install.

Unattended installs can use the standard `msiexec` feature properties with the
feature IDs above:

```powershell
# Everything, no UI, no launch (launch is wired only to the Exit dialog).
msiexec /i dist\kostacon-v0.8.0-x86_64-pc-windows-msvc.msi /qn /norestart

# Launcher + wallet GUI only (parent feature plus the selected child).
msiexec /i dist\kostacon-v0.8.0-x86_64-pc-windows-msvc.msi /qn /norestart ADDLOCAL=Launcher,WalletGui

# Add a verbose log when diagnosing a failure.
msiexec /i dist\kostacon-v0.8.0-x86_64-pc-windows-msvc.msi /l*v msi-install.log
```

## Authenticode signing

Signing is **conditional on a certificate being supplied** and is never
faked:

- **No certificate** (`-CertPfxPath` unset and `KOSTACON_WINDOWS_CERT_PFX` empty):
  the MSI is built and left unsigned. The script emits a `WARNING:` saying the
  MSI is unsigned and how to provide a certificate. The build still succeeds.
- **Certificate supplied**: the script locates `signtool.exe` (PATH or the
  Windows 10 SDK under `Windows Kits\10\bin\...\x64`), runs
  `signtool sign /fd SHA256 /f <pfx> /tr <timestamp-url> /td SHA256 <msi>`
  (with `/p` too when a password is given), then verifies the result with
  `Get-AuthenticodeSignature`. The status must be `Valid`. Any failure exits
  non-zero and the output MSI is deleted so an unsigned or partially signed
  file is not left at the release path.

```powershell
$env:KOSTACON_WINDOWS_CERT_PFX = "C:\secure\kostacon-codesign.pfx"
$env:KOSTACON_WINDOWS_CERT_PASSWORD = "<pfx password>"
pwsh -NoProfile -File packaging/windows/build-msi.ps1 `
  -Version 0.8.0 -BinDir target/x86_64-pc-windows-msvc/release -OutDir dist
```

No certificate, private key, or signing secret is stored in this repository.

### CI wiring (for the release-workflow owner)

Store the PFX as a base64-encoded repository secret (for example
`WINDOWS_CERT_PFX_BASE64`) and its password as `WINDOWS_CERT_PASSWORD`. The
workflow step is conditional on the certificate secret, for example:

```yaml
- name: Build Windows MSI
  shell: pwsh
  env:
    WINDOWS_CERT_PFX_BASE64: ${{ secrets.WINDOWS_CERT_PFX_BASE64 }}
    WINDOWS_CERT_PASSWORD: ${{ secrets.WINDOWS_CERT_PASSWORD }}
  run: |
    $pfx = Join-Path $env:RUNNER_TEMP "kostacon-codesign.pfx"
    if ($env:WINDOWS_CERT_PFX_BASE64) {
      [IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:WINDOWS_CERT_PFX_BASE64))
      $env:KOSTACON_WINDOWS_CERT_PFX = $pfx
      $env:KOSTACON_WINDOWS_CERT_PASSWORD = $env:WINDOWS_CERT_PASSWORD
    }
    pwsh -NoProfile -File packaging/windows/build-msi.ps1 -Version 0.8.0 -BinDir target/x86_64-pc-windows-msvc/release -OutDir dist
    if (Test-Path $pfx) { Remove-Item $pfx -Force }
```

When the secret is absent, that snippet produces an unsigned MSI with the
warning described above. The release workflow (`.github/workflows/release.yml`)
wires these optional secrets into the Windows MSI job and states in the release
notes whether the artifact is signed or unsigned.

## Regenerating static assets

```bash
python packaging/common/make_brand_assets.py   # icons + WiX bitmaps (needs Pillow)
python packaging/common/make_license_rtf.py    # License.rtf from LICENSE
```

Regenerate `License.rtf` whenever the root `LICENSE` changes. The brand scripts
write directly into `packaging/common/assets` and `packaging/windows`.

## Verification status

Checked in this checkout: `install.ps1` and `build-msi.ps1` pass PowerShell AST
parsing, `kostacon.wxs` is well-formed XML, and the WiX source contains the four
expected features (root launcher required, three optional children), the
`WixUI_FeatureTree` UI and the exit-dialog launch action.

The following require Windows with the WiX 5.0.2 toolchain and are performed by
the `msi` job in `.github/workflows/release.yml` (run it on a tag or via manual
workflow dispatch), not by the cross-platform unit CI:

- building the MSI from the real compiled x64 release executables;
- `wix msi validate` / ICE validation against the Windows Installer service;
- interactive install, launch, upgrade, repair and uninstall on Windows;
- Authenticode signing and timestamping with a real certificate (only when the
  `WINDOWS_CERT_PFX_BASE64` / `WINDOWS_CERT_PASSWORD` secrets are configured).

Until that job passes on the target release tag, do not claim the MSI was built
or signed on another machine. No certificate, private key or signing password is
stored in this repository.
