# KoStacon v0.8.0 packaging and local images

KoStacon v0.8.0 is **TESTNET ONLY and unaudited**; coins have no monetary value.
These packaging files live in the repository's `packaging/linux`,
package-manager and Docker areas. They do not change the frozen protocol (0.7.0), transaction
version (3), block version (3), P2P version (3), RPC API (v4), storage schema (4)
or wallet file version (3).

## Implemented here

- Linux native `.deb`, `.rpm` and x86_64 `.AppImage` builders with the unified
  `kostacon` launcher and all sibling binaries.
- A hardened, testnet-only systemd node unit, a wallet desktop entry and
  scalable/PNG wallet icons, plus the repository's Apache-2.0 license.
- [`packaging/winget/generate_manifests.py`](../winget/generate_manifests.py)
  and [`packaging/scoop/generate_manifest.py`](../scoop/generate_manifest.py),
  which turn a release `SHA256SUMS` into manifests without baking a checksum.
- Locally buildable `kostacon/node:0.8.0` and `kostacon/wallet:0.8.0` images,
  updated root Compose files, and a compatibility `docker/Dockerfile.testnet`.

See [Winget instructions](../winget/README.md) and [Scoop instructions](../scoop/README.md).

### Local checks and CI validation

Shell syntax has been checked with `sh -n`/`bash -n` (including `install.sh`
and all four scripts in this directory), the Python generators compile with
`python -m py_compile`, and the Winget/Scoop/Homebrew generators were exercised
with a temporary synthetic checksum file outside the repository (generated YAML
parsed with PyYAML, Scoop JSON parsed with `json`; malformed, missing-asset,
conflicting and all-zero checksum inputs were rejected without output). Those
temporary test hashes are **not** committed. PyYAML parsing of the Compose
files and static Dockerfile checks also pass.

Actual Linux `.deb`/`.rpm`/AppImage builds, `dpkg`/`rpm` payload inspection,
`systemd-analyze verify`, `desktop-file-validate`, Docker builds/runs/Compose,
and real package installation are performed on Linux/Docker CI and in the
release workflow (see [CI validation checklist](#ci-validation-checklist)).
They have not been published from this checkout. Treat the native Linux
artifacts and images as **not built or installed locally** until those CI jobs
pass.

### Flatpak, Snap and APT/RPM repositories

v0.8.0 ships `.deb`, `.rpm` and `.AppImage` files plus a systemd unit, but does
not publish a hosted APT or RPM repository and does not build Flatpak or Snap
packages. Install the downloaded package directly
(`sudo apt install ./kostacon_0.8.0_amd64.deb` or
`sudo dnf install ./kostacon-0.8.0-1.x86_64.rpm`), or use `install.sh`.
Repository/Flatpak/Snap publication is optional future infrastructure work and
is not a stub hidden behind these scripts.

## Linux prerequisites (Ubuntu CI)

```sh
sudo apt-get update
sudo apt-get install -y dpkg-dev rpm curl ca-certificates zip unzip
# Optional validation tools:
sudo apt-get install -y desktop-file-utils file
```

The builders use `dpkg-deb` + `dpkg-shlibdeps` (from `dpkg-dev`), `rpmbuild`
(from the `rpm` package on Ubuntu/Debian), coreutils (`install`, `od`, `sha256sum`), `awk`, and
for the AppImage either `curl` or `wget`. Python 3.9+ is needed for the Winget
and Scoop generators and is already on Ubuntu runners.

## Build the Linux release binaries

Run from the repository root. The launcher is a separate Cargo invocation so
`--bin kostacon` selects only that binary; the node alias is a copy of the
daemon, just like the release archive.

```sh
TARGET=x86_64-unknown-linux-gnu
BIN="target/${TARGET}/release"

cargo build --locked --release --target "$TARGET" -p kostacon-dist --bin kostacon
cargo build --locked --release --target "$TARGET" \
  -p kostacon-node -p kostacon-devnet -p kostacon-testnet \
  -p kostacon-wallet-cli -p kostacon-wallet-tui -p kostacon-wallet-gui

cp "$BIN/kostacond" "$BIN/kostacon-node"
ls "$BIN"/kostacon*
```

Alternatively pass a release archive's extracted directory as `--bin-dir`. The
builders accept all named executables. If `kostacon-node` is absent from
`--bin-dir`, they validate `kostacond` and install the alias as a copy of it;
if it is present it must also be an executable ELF for the requested architecture.

## Build native packages and the AppImage

The three builders take `--version`, `--bin-dir`, `--out-dir` and `--arch`
(short forms `--option=value` are accepted too). Relative paths are resolved
from the directory where you invoke the script. Missing arguments show help;
see `--help` on each builder.

```sh
bash packaging/linux/build_deb.sh \
  --version 0.8.0 --arch amd64 --bin-dir "$BIN" --out-dir dist

bash packaging/linux/build_rpm.sh \
  --version 0.8.0 --arch x86_64 --bin-dir "$BIN" --out-dir dist

bash packaging/linux/build_appimage.sh \
  --version 0.8.0 --arch x86_64 --bin-dir "$BIN" --out-dir dist
```

Expected artifacts in `dist/` (the paths are printed with a SHA-256 by each
builder):

- `dist/kostacon_0.8.0_amd64.deb`
- `dist/kostacon-0.8.0-1.x86_64.rpm`
- `dist/KoStacon_Wallet-0.8.0-x86_64.AppImage`

`--version` defaults to the workspace version, and accepts numeric
`MAJOR.MINOR.PATCH` only. `.deb` accepts `amd64`/`x86_64` and `arm64`/`aarch64`;
`.rpm` accepts `x86_64`/`amd64` and `aarch64`/`arm64`. Each checks that the
64-bit ELF machine matches `--arch`. Source binaries for aarch64 need an
appropriate prebuilt `--bin-dir`; no cross-toolchain is installed by these
scripts. The AppImage builder currently supports only x86_64/amd64 because it
pins an x86_64 appimagetool; it rejects other architectures explicitly.

### AppImage tool download and failure behavior

Without `--appimagetool PATH`, the script downloads appimagetool from the
AppImage project's current release URL:

`https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage`

and verifies its default pinned SHA-256
`e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03`
(upstream `continuous` asset built from commit
`11d54c9acc7f246df1398050a4b880314ac76862`) before running it. A different
build can be selected with `APPIMAGETOOL_SHA256` or `--appimagetool-sha256
<hex>`; the override is still verified. Because the upstream `continuous`
asset is mutable, an upstream rebuild fails closed with a checksum mismatch
until the pin is intentionally updated. Supply `--appimagetool PATH` for an
offline or pre-verified tool; if a SHA pin is present it is checked. Explicitly
clearing the pin emits a TLS-only warning. Network errors, non-ELF downloads,
checksum mismatches and appimagetool failures abort the build and never create a
stub in `--out-dir`. The tool runs with `APPIMAGE_EXTRACT_AND_RUN=1` so the
build host does not need FUSE. Obtaining the tool requires network access to
GitHub unless you supply a local executable.

## Installed layout and behavior

### .deb and .rpm

Real binaries are installed together under `/usr/lib/kostacon/`, preserving the
sibling layout the launcher's `current_exe().parent()` lookup requires:
`kostacon`, `kostacond`, `kostacon-node` (alias copy of `kostacond`),
`kostacon-wallet-gui`, `kostacon-wallet-cli`, `kostacon-wallet-tui`,
`kostacon-devnet`, `kostacon-doctor`, `kostacon-faucet`, `kostacon-explorer` and
`kostacon-testnet-health`.

`/usr/bin/<name>` for every one of those names is a small POSIX shell wrapper
that sets `KOSTACON_NO_AUTO_UPDATE=1` and `exec`s `/usr/lib/kostacon/<name> "$@"`.
The wrappers expose the launcher on PATH without breaking sibling lookup. They
also make package-managed installs update through apt/dnf/zypper rather than
the launcher's self-replacement path, which does not own dpkg/rpm metadata.
Do not run `kostacon update apply` against a package-managed install; install a
newer package instead. (Invoking the real binary directly is unsupported and its
updater will still normally fail with a write-permission error in `/usr/lib`.)

Other files:

- `/usr/lib/systemd/system/kostacond.service`
- `/usr/share/applications/kostacon-wallet.desktop` (runs `kostacon gui`)
- `/usr/share/icons/hicolor/{64x64,128x128,256x256,512x512}/apps/kostacon-wallet.png`
  and `.../scalable/apps/kostacon-wallet.svg`
- `/usr/share/doc/kostacon/LICENSE` (the root LICENSE, Apache-2.0); the `.deb`
  also has a Debian-format `copyright` file with the full license text.

The `.deb` dependency list adds `ca-certificates`, `curl` and the runtime
libraries discovered by `dpkg-shlibdeps` at build time, and `Recommends:
xdg-utils`. The `.rpm` relies on rpmbuild's automatic ELF dependency generation
(no glibc floor is hard-coded), requires `ca-certificates` and `curl`, and
recommends `xdg-utils`. The desktop GUI is a local web UI; a browser (or the
`xdg-open` helper from `xdg-utils`) is needed for automatic browser opening.
`kostacon-wallet-gui --no-open ...` prints the URL if auto-open is unavailable.

### AppImage

The `KoStacon_Wallet.AppDir` mounts a read-only filesystem with real binaries in
`usr/lib/kostacon/`, relative symlinks in `usr/bin/` to those real files, and an
`AppRun` that prepends `usr/bin` to `PATH`, sets `KOSTACON_NO_AUTO_UPDATE=1` and
executes the launcher. Thus `kostacon` still sees its siblings, while updates
are delivered by replacing the AppImage file rather than in-place self-update.
The AppDir also holds the desktop entry, top-level `kostacon-wallet.png` +
`.DirIcon` links, hicolor icons and the Apache-2.0 `LICENSE`.

```sh
chmod +x dist/KoStacon_Wallet-0.8.0-x86_64.AppImage
./dist/KoStacon_Wallet-0.8.0-x86_64.AppImage
# Or, on hosts without FUSE:
APPIMAGE_EXTRACT_AND_RUN=1 ./dist/KoStacon_Wallet-0.8.0-x86_64.AppImage
```

## Install and run on Linux

```sh
sudo apt install ./dist/kostacon_0.8.0_amd64.deb
# Fedora/RHEL-family with dnf:
sudo dnf install ./dist/kostacon-0.8.0-1.x86_64.rpm

kostacon --version
kostacon doctor
# Desktop menu: KoStacon Wallet; or from a shell:
kostacon gui
```

### Enable the systemd testnet node

Installing a package creates the `kostacon` system account and the directories
`/var/lib/kostacon` (node state) and `/etc/kostacon` (configuration), but does
**not** enable or start the service automatically. Create an environment file
first; it is read by systemd. `KOSTACOND_WALLET_PASSWORD` is required by the
daemon, and an RPC bearer token is recommended (it protects RPC methods beyond
the unauthenticated `/health` probe).

```sh
sudo install -d -m 0750 -o root -g kostacon /etc/kostacon
sudoedit /etc/kostacon/kostacond.env
```

Put only real secrets there (do not copy literal angle-bracket placeholders):

```text
# /etc/kostacon/kostacond.env
KOSTACOND_WALLET_PASSWORD=<the wallet encryption password you choose>
KOSTACOND_RPC_TOKEN=<an independently generated bearer token, recommended>
```

Keep the wallet password for as long as you need to reopen that wallet state;
changing it on an existing data directory will not decrypt the existing wallet.
Then:

```sh
sudo chown root:root /etc/kostacon/kostacond.env
sudo chmod 0600 /etc/kostacon/kostacond.env
sudo systemctl enable --now kostacond.service
systemctl status kostacond.service
journalctl -u kostacond.service -f
curl http://127.0.0.1:18081/health
```

The unit runs:

`/usr/lib/kostacon/kostacond --network testnet --datadir /var/lib/kostacon --listen 0.0.0.0:18080 --rpc 127.0.0.1:18081`

as user/group `kostacon`. It defaults to the public testnet preset and a
dedicated `/var/lib/kostacon` state directory. P2P binds `0.0.0.0:18080` so the
node can accept peers; JSON-RPC listens only on loopback and is **not** exposed
publicly. The unit does not modify ufw/firewalld; configure your host firewall
for your P2P policy. If you need remote RPC, put an authenticated TLS reverse
proxy in front of the loopback listener; do not change the unit to bind RPC on
a public interface. Hardening includes a dedicated unprivileged user, empty
capability bounding set, `NoNewPrivileges`, `ProtectSystem=strict`,
`ProtectHome`, `PrivateTmp`, `PrivateDevices`, kernel/control-group/clock/log
protection, restricted address families and namespaces, `MemoryDenyWriteExecute`
and a `@system-service` system-call allowlist. See
[`kostacond.service`](kostacond.service) for the complete unit.

If `/etc/kostacon/kostacond.env` is missing the service refuses to start; create
it as above and retry. `kostacond` only talks to the testnet preset; no mainnet
mode is supported by this release.

Package removal/purge deliberately does not delete `/var/lib/kostacon` or
`/etc/kostacon` because they contain wallet/state data and operator secrets.
After uninstalling, remove them yourself only if you no longer need the wallet
seed recovery or state, for example `sudo rm -rf /var/lib/kostacon /etc/kostacon`
and then `sudo userdel kostacon` if desired. Uninstallation also does not remove
the systemd enablement symlink; use `sudo systemctl disable kostacond.service`
before removal if it had been enabled.

## Docker images and Compose

Build the official image names locally from the repository root (no registry
credentials are used and nothing is pushed):

```sh
docker build -f docker/Dockerfile.node -t kostacon/node:0.8.0 .
docker build -f docker/Dockerfile.wallet -t kostacon/wallet:0.8.0 .
docker run --rm --entrypoint kostacon kostacon/node:0.8.0 --version
docker run --rm --entrypoint kostacon kostacon/wallet:0.8.0 --version
```

Both final images contain `kostacon` and all sibling binaries in
`/usr/local/bin` (with `kostacon-node` as a copied alias), run as `USER
10001:10001`, set `KOSTACON_NO_AUTO_UPDATE=1`, and install only
`ca-certificates` beyond the Debian slim runtime. No password is baked into
either image. `kostacon/node:0.8.0` defaults to `kostacon node --network testnet
--datadir /data --listen 0.0.0.0:18080 --rpc 127.0.0.1:18081` (RPC loopback-only
inside the container). `kostacon/wallet:0.8.0` defaults to `kostacon cli --home
/wallet`. For a standalone node, pass `KOSTACOND_WALLET_PASSWORD` at runtime and
mount a volume at `/data`; a standalone wallet needs a reachable node passed via
`--node` or wallet settings.

Local devnet plus wallet tools and faucet:

```sh
docker compose up -d --build
docker compose exec wallet kostacon cli --home /wallet --node http://node:18081 repl
docker compose exec wallet kostacon tui --home /wallet --node http://node:18081
docker compose exec faucet kostacon-devnet --dir /devnet/devnet faucet <kst1-address> --amount 10
docker compose down -v
```

`docker-compose.yml` uses `kostacon/node:0.8.0` and `kostacon/wallet:0.8.0`.
Every host port in both Compose files is bound with a `127.0.0.1:` prefix. The
local node runs `--network testnet --seed 127.0.0.1:9` so it stays in explicit
testnet mode while an unreachable loopback seed keeps the devnet faucet isolated
from public peers. Password defaults in these disposable lab Compose files are
documented throwaways; override the corresponding `KOSTACOND_*` variables for
retained deployments. The wallet GUI binds loopback inside a container and is
not published by either Compose file; run the GUI natively against the loopback
node port `127.0.0.1:18081` instead.

Three-seed rehearsal:

```sh
docker compose -f docker-compose.testnet.yml up -d --build
curl http://127.0.0.1:28183/status
curl http://127.0.0.1:28185/api/status
docker compose -f docker-compose.testnet.yml down -v
```

All five services in `docker-compose.testnet.yml` use the locally built
`kostacon/node:0.8.0` image. Faucet and explorer override the entrypoint to
`kostacon-faucet` / `kostacon-explorer` from that image. Inside the private
Compose bridge, RPC binds `0.0.0.0:18081` so sibling services can reach it;
every published host port (node P2P, node RPC, faucet and explorer) is
`127.0.0.1`-only. For a real public deployment publish only intended P2P ports,
put TLS in front of faucet/explorer, and never publish node RPC directly.

[`docker/Dockerfile.testnet`](../../docker/Dockerfile.testnet) is now a thin
compatibility image (`FROM kostacon/node:0.8.0`) for older automation. Build
the node image first if you still need that local tag:

```sh
docker build -f docker/Dockerfile.node -t kostacon/node:0.8.0 .
docker build -f docker/Dockerfile.testnet -t kostacon/testnet:0.8.0 .
```

No image is pushed by these files. Publishing to Docker Hub would require
separate credentials, tagging and a `docker push` outside this repository.

## Winget and Scoop

Both generators consume the Windows zip digest from `SHA256SUMS`:

```sh
python3 packaging/winget/generate_manifests.py --version 0.8.0 \
  --checksums dist/SHA256SUMS --out-dir dist/winget
python3 packaging/scoop/generate_manifest.py --version 0.8.0 \
  --checksums dist/SHA256SUMS --out-dir dist/scoop
```

Winget emits three YAML manifests; Scoop emits `kostacon.json`. Submitting to
`microsoft/winget-pkgs` or a Scoop bucket is an external PR requiring the
maintainer's GitHub account/token and is **not performed by this repository**.
See the two READMEs linked at the top for generated filenames, local install
tests, validation and external submission details.

## CI validation checklist

These are the checks to run on real Linux and Docker infrastructure before
calling the artifacts verified:

```sh
# 1. Shell syntax; then run the native builders against real release ELFs.
for script in packaging/linux/*.sh; do bash -n "$script"; done
bash packaging/linux/build_deb.sh --version 0.8.0 --arch amd64 --bin-dir "$BIN" --out-dir dist
bash packaging/linux/build_rpm.sh --version 0.8.0 --arch x86_64 --bin-dir "$BIN" --out-dir dist
bash packaging/linux/build_appimage.sh --version 0.8.0 --arch x86_64 --bin-dir "$BIN" --out-dir dist

# 2. Inspect package metadata and payloads.
dpkg-deb --info dist/kostacon_0.8.0_amd64.deb
dpkg-deb --contents dist/kostacon_0.8.0_amd64.deb | grep -E 'usr/(bin|lib/kostacon)/'
rpm -qpi dist/kostacon-0.8.0-1.x86_64.rpm
rpm -qpl dist/kostacon-0.8.0-1.x86_64.rpm
desktop-file-validate packaging/linux/kostacon-wallet.desktop
# On a systemd host, after installing/extracting the unit:
systemd-analyze verify /usr/lib/systemd/system/kostacond.service

# 3. Install in a disposable Linux VM/container and smoke-test:
kostacon --version
kostacon doctor --help
kostacon gui --no-open  # check the printed loopback URL, then stop it

# 4. Real Docker daemon (requires Docker in CI or on a Linux host):
docker build -f docker/Dockerfile.node -t kostacon/node:0.8.0 .
docker build -f docker/Dockerfile.wallet -t kostacon/wallet:0.8.0 .
docker run --rm --entrypoint kostacon kostacon/node:0.8.0 --version
docker run --rm --entrypoint kostacon kostacon/wallet:0.8.0 --version
docker run --rm --entrypoint id kostacon/node:0.8.0
docker compose config
docker compose -f docker-compose.testnet.yml config
docker compose up -d --build   # smoke-test the local devnet
docker compose down -v

# 5. Python generator checks (no third-party dependencies required).
python3 -m py_compile packaging/linux/generate_icons.py \
  packaging/winget/generate_manifests.py packaging/scoop/generate_manifest.py
```


A successful build of these packages still does not publish them. Tagging and
uploading release assets, pushing Docker images, signing packages/AppImages with
project-owned keys, and opening Winget/Scoop pull requests are separate release
steps that require infrastructure or credentials outside this repository.
