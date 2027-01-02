# KoStacon macOS packaging and Homebrew

KoStacon v0.8.0 is **UNAUDITED TESTNET ONLY** software. Coins have no value.

## Local/CI build

`build-dmg.sh` runs on macOS and produces `kostacon-v<version>-<rust-target>.dmg`
containing two application bundles:

- `KoStacon Wallet.app` - launches `kostacon-wallet-gui` with its sibling
  binaries in `Contents/MacOS` (first run opens onboarding).
- `KoStacon Node.app` - launches the testnet-only `kostacond --network testnet`
  through `kostacon-node-launcher`.

```sh
cargo build --locked --release --target aarch64-apple-darwin \
  -p kostacon-node -p kostacon-dist -p kostacon-devnet -p kostacon-testnet \
  -p kostacon-wallet-cli -p kostacon-wallet-tui -p kostacon-wallet-gui
packaging/macos/build-dmg.sh --version 0.8.0 --arch arm64 \
  --bin-dir target/aarch64-apple-darwin/release --out-dir dist
```

`build-apps.sh` builds just the `.app` bundles (useful for local inspection on
any macOS host). `codesign --sign -` (ad-hoc) is applied when available; if
`KOSTACON_MACOS_SIGN_IDENTITY` is set, it signs with that Developer ID identity
using the hardened runtime instead.

### Signing and notarization

Notarization/Developer ID signing happens only if Apple credentials are
configured in the release pipeline (certificate in the login keychain,
`KOSTACON_MACOS_SIGN_IDENTITY` for `codesign`, and
`KOSTACON_MACOS_NOTARY_PROFILE` for `xcrun notarytool`). Without credentials
the release workflow leaves the DMG and app bundles **unsigned and not
notarized** and prints an explicit warning. Do not claim otherwise in release
notes.

If Gatekeeper blocks a first launch:

1. Open System Settings -> Privacy & Security and choose **Open Anyway** for the
   blocked app, or right-click the app in Finder and choose **Open**.
2. Prefer the CLI binaries installed by `install.sh` or Homebrew if you do not
   want to approve a GUI bundle.
3. Do **not** disable Gatekeeper globally.

## Homebrew tap

`packaging/homebrew/update_formula.py` renders `Formula/kostacon.rb` from the
release `SHA256SUMS` (Apple Silicon, Intel and Linux x86_64):

```sh
python3 packaging/homebrew/update_formula.py \
  --version 0.8.0 --sums dist/SHA256SUMS --out Formula/kostacon.rb
```

Publishing the tap (`brew tap mikky1sCp/kostacon && brew install kostacon`) is
an external repository step that is not performed by this repository. The
formula disables the in-app updater (`KOSTACON_NO_AUTO_UPDATE=1`) because
Homebrew must own upgrades.
