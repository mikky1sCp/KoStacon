# Third-party notices — `kostacon-wallet-core`

## QR Code encoder port

`src/qr.rs` and `src/qr_tables.rs` are a Rust port of **QRCode for JavaScript**:

* Copyright (c) 2009 Kazuhiko Arase
* URL: <http://www.d-project.com/>
* Licensed under the MIT License: <http://www.opensource.org/licenses/mit-license.php>
* Port source consulted: the copy vendored in `qrcode-terminal` 0.12.0
  (`vendor/QRCode`), itself distributed under Apache-2.0 as part of that
  package; the underlying QRCode library is MIT-licensed as stated above.

"QR Code" is a registered trademark of DENSO WAVE INCORPORATED.

The port retains the reference encoder's Model 2 byte mode, error-correction
level M tables, masking and lost-point selection, but exposes only the subset
needed by the wallet (UTF-8 byte mode, versions 1–40, automatic version and mask
selection). It is covered by reference-matrix SHA-256 vectors generated with
the original JavaScript encoder. No code from the reference implementation is
executed at runtime, and QR generation never sends wallet data to a third party.

## Other dependencies

The remaining runtime dependencies (`clap`, `dialoguer`, `console`, `zeroize`,
`fluent-bundle`, `unic-langid`, `serde`, `serde_json`, `sha2`, `thiserror`) are
used under their respective MIT/Apache-2.0 licenses; see `Cargo.lock` and each
crate's published license for details.
