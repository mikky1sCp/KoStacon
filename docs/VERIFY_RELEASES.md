# Verifying KoStacon Releases (v0.8.0)

KoStacon releases are signed with minisign-compatible Ed25519 signatures. The
release public key is committed at [`../keys/release-key.pub`](../keys/release-key.pub)
and pinned in the installers and `kostacon` client:

```text
untrusted comment: minisign public key 1B0AB5CC79516745
RWQbCrXMeVFnRUEHJAEKCKbFTJqndVYqQu1AjFAr+tNWAxCQgHkHXiI4
```

Key id: `1B0AB5CC79516745`. The matching 64-hex-character Ed25519 seed is never
stored in the repository; the release workflow receives it as the encrypted
secret `KOSTACON_RELEASE_KEY`. Rotating the key requires a new client release
containing the new pinned public key and updates to the installer constants.

KoStacon **v0.8.0 is UNAUDITED TESTNET ONLY** software. Signature verification
protects integrity and authenticity of the files; it is not a security audit.

## What is signed

Every tagged release publishes:

- `SHA256SUMS` - SHA-256 of each release archive, installer/package and, where
  produced, individual binaries and update assets.
- `SHA256SUMS.minisig` - detached minisign signature over `SHA256SUMS` with the
  release key. Installers verify this **before** trusting any digest.
- `update-manifest.json` and `update-manifest.json.minisig` - the signed
  manifest is required for the updater; the manifest signature authenticates
  each listed binary's SHA-256 and size (individual update binaries are not
  separately signed).
- Optional platform signatures from the release pipeline: Authenticode on the
  Windows MSI only when `KOSTACON_WINDOWS_CERT_PFX`/password secrets exist;
  Apple Developer ID/notarization on the macOS DMG only when Apple credentials
  exist. Without those credentials the artifacts are explicitly unsigned.

The updater does **not** rely on TLS alone: it verifies
`update-manifest.json.minisig` with the public key compiled into `kostacon`,
validates the manifest schema and protocol identity, then checks the SHA-256 and
size of every downloaded binary before staging it.

## Verify with minisign (recommended)

If `minisign` is not installed, the official minisign v2.0.1 binaries are
available from <https://github.com/jedisct1/minisign/releases>. The install
scripts bootstrap minisign only when missing and verify the pinned SHA-256 of
the bootstrap archive (Linux
`a6e6f0eb5affcd13b730fcd04acc0537c9260ef03eee0b510af2c35255c4273d`,
macOS `ee31659a00637be255009ebfe056a3cd99d7fce08bc4e48dfdabf7e89c95aea6`,
Windows `c96dba875b7b8ad9c0e5f1341182ee1854f03f8b0315dfd7faa39a9770297bf9`).

```sh
# 1. Verify the checksum file signature with the pinned key.
minisign -V -m SHA256SUMS -x SHA256SUMS.minisig \
  -P RWQbCrXMeVFnRUEHJAEKCKbFTJqndVYqQu1AjFAr+tNWAxCQgHkHXiI4

# 2. Verify the archive/package checksum.
sha256sum -c SHA256SUMS --ignore-missing --strict
# macOS: shasum -a 256 -c SHA256SUMS --ignore-missing
# Windows PowerShell:
#   $want = (Select-String -Path SHA256SUMS -Pattern 'kostacon-v0.8.0-x86_64-pc-windows-msvc.zip').Line.Split()[0]
#   (Get-FileHash -Algorithm SHA256 kostacon-v0.8.0-x86_64-pc-windows-msvc.zip).Hash.ToLower() -eq $want
```

`minisign` prints `Signature and comment signature verified` on success. Any
other result means do not install the file.

Release archives contain `kostacon-release`, which can verify a detached
signature the same way:

```sh
kostacon-release verify --key release-key.pub --signature FILE.minisig FILE
kostacon verify FILE   # uses the key compiled into kostacon
```

Use `kostacon-release` from an archive whose `SHA256SUMS` signature you have
already verified; do not use a binary from an unverified archive to bootstrap
trust.

## Verify with OpenSSL (fallback, no minisign installed)

minisign `ED` signatures use Ed25519 over the Blake2b-512 prehash of the file.
The public key file's base64 line starts with `RW` followed by the key id and
the 32-byte Ed25519 public key. With OpenSSL 1.1.1+/3.x:

```sh
# 1. Extract raw public key (bytes 10..42 of the base64 body) into DER SPKI.
python3 - <<'PY'
import base64
raw = base64.b64decode("RWQbCrXMeVFnRUEHJAEKCKbFTJqndVYqQu1AjFAr+tNWAxCQgHkHXiI4")
assert raw[:2] == b"RW" and raw[2:10].hex() == "1b0ab5cc79516745"
open("release-key.der", "wb").write(bytes.fromhex("302a300506032b6570032100") + raw[10:])
PY

# 2. Verify SHA256SUMS.minisig over SHA256SUMS.
python3 - <<'PY'
import base64
lines = open("SHA256SUMS.minisig", encoding="utf-8").read().splitlines()
raw = base64.b64decode(lines[1])
assert raw[:2] in (b"ED", b"Ed"), raw[:2]
assert raw[2:10].hex() == "1b0ab5cc79516745", raw[2:10].hex()
open("sig.bin", "wb").write(raw[10:])
PY
openssl dgst -blake2b512 -binary -out hash.bin SHA256SUMS
openssl pkeyutl -verify -pubin -inkey release-key.der -keyform DER \
  -rawin -in hash.bin -sigfile sig.bin

# 3. Check the archive digest from the now-verified SHA256SUMS.
sha256sum -c SHA256SUMS --ignore-missing --strict
```

`openssl pkeyutl` must print `Signature Verified Successfully` and exit 0. If
your OpenSSL lacks `-blake2b512`, use the minisign verifier or the installer's
pinned bootstrap instead. For legacy `Ed` signatures (non-prehashed), replace
the hash step with the file bytes themselves.

## Verify the update manifest

```sh
# Uses the public key compiled into kostacon and validates schema/URLs/protocol.
kostacon update verify-manifest --manifest update-manifest.json \
  --signature update-manifest.json.minisig

# Or with minisign:
minisign -V -m update-manifest.json -x update-manifest.json.minisig \
  -P RWQbCrXMeVFnRUEHJAEKCKbFTJqndVYqQu1AjFAr+tNWAxCQgHkHXiI4
```

The manifest's `protocol_version` must be `0.7.0`; `min_compatible_version` is
the oldest installed version allowed to update in place. Artifact URLs must be
HTTPS (loopback/file only for local testing). Manifest schema is `1`.

## Key rotation and incident response

- Key rotation: generate a new Ed25519 seed with
  `kostacon-release keygen --secret-out release.key --public-out keys/release-key.pub`,
  commit only the public key, update installer constants and `kostacon-dist`,
  publish a client release signed with the old key (and/or communicate the new
  fingerprint), then switch the CI secret `KOSTACON_RELEASE_KEY`.
- If the secret key is suspected compromised, do not publish new releases with
  it. Rotate the key, publish a security advisory, and instruct users to verify
  the new pinned key in the new client release.
- Never commit `*.key`/`*.secret` files; `.gitignore` excludes `keys/*.key` and
  `keys/*.secret`.
