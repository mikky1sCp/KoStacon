# Hardware wallet interface (planned, not shipped in v0.7.0)

Status: **design only**. v0.7.0 does not implement a Ledger/Trezor
transport or a signing app. No hardware-wallet claim is made by the testnet
release. This document fixes the interface and the threat boundary so a
later release can implement a device backend without changing the wallet
file format or transaction format.

## Why deferred

* A CLSAG signer needs the one-time spend key of the real ring member and the
  commitment re-randomisation scalar `delta`. A device must derive both from
  its own seed, the output's address index, the transaction's ephemeral key
  `R = rG` and the output index, then return `key_image`, `D`, `c1`, `s[]`.
* The host must never receive the seed, the one-time spend key, `delta` or
  the output blinding. A malicious host must not be able to make the device
  sign a value transfer it did not display (the device must parse and show
  amount, fee and recipient).
* That requires a device-side transaction parser, address book/display and
  audited firmware. None of these are part of the v0.7.0 testnet scope.

## Interface (proposed)

```rust
/// Stable, transport-independent hardware signer boundary.
pub trait HardwareSigner {
    /// Device model, firmware and protocol version for diagnostics.
    fn device_info(&mut self) -> Result<HardwareDeviceInfo, HardwareError>;

    /// Export only public material for one wallet address index. The device
    /// returns (view public key A, spend public key B, optional subaddress
    /// tuple) and never the underlying secrets.
    fn export_public_address(&mut self, index: u32)
        -> Result<HardwareAddress, HardwareError>;

    /// Sign one CLSAG input entirely on-device. The host supplies the
    /// transaction digest, the ring's public keys/commitments, the index of
    /// the real member, the output's address index and the input commitment.
    /// The device recomputes the key image, D, delta and every response.
    fn sign_clsag(&mut self, request: &HardwareClsagRequest)
        -> Result<HardwareClsagSignature, HardwareError>;

    /// Optional: prove a Pedersen opening on-device if the host is not
    /// trusted with the blinding. A watch-only host may use a software
    /// Bulletproof prover instead; this is a device-policy choice.
    fn prove_range(&mut self, request: &HardwareRangeRequest)
        -> Result<HardwareRangeProof, HardwareError>;
}

pub struct HardwareClsagRequest {
    pub message: [u8; 32],
    pub ring_pubkeys: Vec<[u8; 32]>,
    pub ring_commitments: Vec<[u8; 32]>,
    pub real_index: u8,
    pub address_index: u32,
    pub input_commitment: [u8; 32],
    pub fee: u64,
    pub recipient: String,
}

pub struct HardwareClsagSignature {
    pub key_image: [u8; 32],
    pub d: [u8; 32],
    pub c1: [u8; 32],
    pub s: Vec<[u8; 32]>,
}
```

`Wallet` (spending) stays the software reference implementation. A future
`HardwareWallet` adapter would implement the same transaction-building steps
but replace only the closure that produces `(key_image, signature)` and, if
required, the range proof. The resulting `Transaction` and its validation are
byte-identical to a software wallet's, so no consensus, P2P, RPC, storage or
wallet-file version bump is needed.

## Security requirements for an implementation

1. The host never sees a spend secret, view secret, seed or `delta`. Key
   derivation happens in device firmware; the host receives public keys, the
   key image, `D`, CLSAG response scalars and (optionally) range proofs.
2. The device parses `Transaction` fields independently and displays the
   recipient, amount, fee and fee tier. Signing is gated by an explicit user
   confirmation on the device.
3. The device must check `ring_pubkeys[real_index] == x*G`, reject non-canonical
   scalars/points and refuse an `input_commitment` inconsistent with its own
   output opening (the same checks as `ring::sign`).
4. Host-supplied values are untrusted: every challenge (`mu_P`, `mu_C`, round
   challenge) must be recomputed on the device from the signed message and
   ring, not accepted from the host.
5. Transport encryption/authentication is required even on USB; a compromised
   host may drop, delay or censor, but must not learn secrets or obtain an
   unintended signature.

## Test plan for the future implementation

* Differential: device signatures verify with `ring::verify` and match the
  software signer's key image for the same input; the key image is identical
  across different rings/host-chosen decoys.
* Negative: wrong address index, swapped real index, modified recipient/amount,
  modified ring or input commitment, and non-canonical response data are all
  rejected before a signature is emitted.
* Watch-only interop: a view-key-only export from the device is accepted by
  `createwatchwallet`, and `watchonlysend` remains impossible.
* No secret leakage: host traces, crash dumps and RPC logs contain no seed,
  view/spend secret, one-time key or delta.

Tracking: v0.7.0 ships the interface/plan only; no hardware device is
required for any v0.7.0 acceptance test.
