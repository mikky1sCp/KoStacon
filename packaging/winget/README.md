# Winget manifests

[`generate_manifests.py`](generate_manifests.py) generates the three-file Winget
manifest set for the x64 Windows release zip:
`kostacon-v<version>-x86_64-pc-windows-msvc.zip`.

The repository deliberately contains **no fixed manifest and no invented
checksum**. Winget needs the final archive's SHA-256, which exists only after
the Windows zip has been built and added to the release's `SHA256SUMS`.

## Generate

Run from the repository root on Linux, macOS or Windows with Python 3.9+ (no
third-party packages are required):

```sh
python3 packaging/winget/generate_manifests.py \
  --version 0.8.0 \
  --checksums dist/SHA256SUMS \
  --out-dir dist/winget
```

On Windows use `py -3` in place of `python3` if that is how Python is installed.
The command requires a `SHA256SUMS` entry for exactly
`kostacon-v0.8.0-x86_64-pc-windows-msvc.zip`; it accepts the normal
`<digest>  <filename>` and `<digest> *<filename>` forms, rejects malformed or
conflicting entries, and refuses an all-zero digest.

The output directory receives:

- `KoStacon.KoStacon.yaml` — version manifest
- `KoStacon.KoStacon.installer.yaml` — x64 zip installer, with a portable
  `kostacon.exe` nested entry point and the real `InstallerSha256`
- `KoStacon.KoStacon.locale.en-US.yaml` — publisher, license, description and tags

`--package-identifier Publisher.Package` can override the default identifier
`KoStacon.KoStacon`. `--release-date YYYY-MM-DD` is optional; when omitted the
field is not emitted rather than filled with a guessed date. The manifest uses
schema version `1.6.0`. Installation is per-user (`Scope: user`). Winget extracts
the entire zip and exposes only the unified `kostacon.exe` entry point; the
launcher finds the sibling binaries next to itself in that extracted directory.

## Validate

On a Windows machine with a current App Installer/Winget and network access:

```powershell
winget validate --manifest .\dist\winget
winget install --manifest .\dist\winget
kostacon --version
```

The schema/YAML checks do not publish anything. Packaging CI can add
`winget validate` on a Windows job; this Linux-packaging change verifies the
generator and YAML syntax only where Winget is unavailable or the service is
offline. Report those as unverified rather than claiming a Winget installation.

## Submission is external

This repository does not submit to `microsoft/winget-pkgs` and does not ship a
Winget token. A maintainer must, with their own GitHub account and network:

1. Fork `microsoft/winget-pkgs`.
2. Copy the three generated files to
   `manifests/k/KoStacon/KoStacon/<version>/` in that fork (the directory uses
   the lower-case first letter of the publisher).
3. Open a pull request and address the repository's validation bot/reviewer.

An alternative is `wingetcreate update KoStacon.KoStacon --version <version>
--urls <release-zip-url>` from `microsoft/winget-create`, which also needs
GitHub authentication. None of those steps is performed by the scripts here,
and no manifest in this directory implies that a Winget package has been
published. Until publication, use the release zip or the official one-liner
installer. KoStacon is testnet-only and unaudited for real funds.
