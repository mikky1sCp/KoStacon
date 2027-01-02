# Scoop manifest

[`generate_manifest.py`](generate_manifest.py) generates `kostacon.json` for the
x64 Windows release zip `kostacon-v<version>-x86_64-pc-windows-msvc.zip`.

No manifest with a fixed checksum is committed: the digest must come from
`SHA256SUMS` produced alongside the final Windows release asset. The generator
needs only Python's standard library.

## Generate

From the repository root (use `py -3` on Windows if `python3` is not on PATH):

```sh
python3 packaging/scoop/generate_manifest.py \
  --version 0.8.0 \
  --checksums dist/SHA256SUMS \
  --out-dir dist/scoop
```

This writes `dist/scoop/kostacon.json`. It requires a checksum entry for exactly
`kostacon-v0.8.0-x86_64-pc-windows-msvc.zip` in the usual
`<digest>  <filename>` or `<digest> *<filename>` SHA256SUMS format, rejects
malformed/conflicting entries, and refuses an all-zero placeholder digest.
`--manifest-name` changes the output basename (default `kostacon`).

The manifest uses the `64bit` architecture bucket, verifies the zip with
`architecture.64bit.hash`, exposes a single `kostacon` shim that points at the
`kostacon.exe` entry point, and keeps the rest of the zip next to it so the
launcher can find its sibling binaries. `checkver.github` and `autoupdate`
point at the same release asset URL for future versions. There is no fixed
prerelease or fake hash. The Scoop `license` field mirrors the repository root
`LICENSE` (Apache-2.0).

## Test and install

On Windows with network access and Scoop already installed:

```powershell
scoop install .\dist\scoop\kostacon.json
kostacon --version
```

This installs from the generated manifest into the local Scoop installation and
checks the real archive hash; it does not publish the manifest anywhere.
Removing it later is `scoop uninstall kostacon`.

## Bucket publication is external

There is no official KoStacon Scoop bucket in this repository, and these
scripts do not push a manifest to GitHub. To distribute via Scoop, a maintainer
must create or fork a bucket (for example under their own GitHub account),
copy the generated `kostacon.json` into its `bucket/` directory, commit and
push. That requires the maintainer's GitHub account and token or SSH key and
the bucket's own review/CI. Those credentials and actions are outside this
repository and are not required for local build, generation, or installation
from a generated manifest.
