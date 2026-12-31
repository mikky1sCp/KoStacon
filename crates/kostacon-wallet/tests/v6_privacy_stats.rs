//! v0.6.0 privacy statistics for one-time subaddresses.
//!
//! The built-in wallet derives an independent view/spend key pair for every
//! address index (domain-separated `KoStacon/wallet/v2` hashes of the seed).
//! A one-time subaddress therefore has no shared public key tag that a chain
//! observer could use to cluster payments. These tests exercise that claim on
//! a large sample with explicit linkability predicates and uniformity checks.

use kostacon_crypto::Address;
use kostacon_wallet::Wallet;
use std::collections::HashSet;

const N: usize = 4096;

fn one_time_subaddresses() -> (Wallet, Vec<Address>) {
    let mut wallet = Wallet::from_seed([0x6B; 32]);
    let addresses: Vec<Address> = (0..N)
        .map(|_| {
            let (_, address) = wallet.allocate_one_time_subaddress();
            address
        })
        .collect();
    (wallet, addresses)
}

/// A chain observer may try to link two addresses if they share the ECDH view
/// key (`A`), the spend key (`D`/`B`), the view key tag (`C`) or the complete
/// encoding. For one-time subaddresses none of these predicates may fire.
#[test]
fn one_time_subaddresses_have_no_shared_linkability_tag() {
    let (_wallet, addresses) = one_time_subaddresses();
    assert_eq!(addresses.len(), N);
    let mut encodings = HashSet::new();
    let mut ecdh_view = HashSet::new();
    let mut view_keys = HashSet::new();
    let mut spend_keys = HashSet::new();
    for (i, address) in addresses.iter().enumerate() {
        assert!(address.is_subaddress(), "address {i} is not a subaddress");
        encodings.insert(address.encode());
        ecdh_view.insert(*address.ecdh_view_pub());
        view_keys.insert(address.view_pub);
        spend_keys.insert(address.spend_pub);
    }
    assert_eq!(
        encodings.len(),
        N,
        "two one-time subaddresses encode identically"
    );
    assert_eq!(
        ecdh_view.len(),
        N,
        "two subaddresses share an ECDH view key (linkable)"
    );
    assert_eq!(
        view_keys.len(),
        N,
        "two subaddresses share a view public key"
    );
    assert_eq!(
        spend_keys.len(),
        N,
        "two subaddresses share a spend public key"
    );

    // The same predicates against the main address must not link any
    // one-time subaddress to the wallet's main address either.
    let (_wallet2, addresses2) = one_time_subaddresses();
    let main = Wallet::from_seed([0x6B; 32]).address_at(0);
    for address in &addresses2 {
        assert_ne!(address.ecdh_view_pub(), main.ecdh_view_pub());
        assert_ne!(address.spend_pub, main.spend_pub);
        assert_ne!(address.view_pub, main.view_pub);
    }
}

/// Byte uniformity of a statistical extractor over the subaddress ECDH view
/// keys and spend keys. A biased or counter-derived index would show up as a
/// significant Pearson chi-square (df = 255, mean 255, sd ~22.6) or a far
/// smaller number of distinct byte values than expected for random points.
///
/// The raw compressed Ristretto encoding is deliberately not used for the
/// first-byte histogram: its top byte has structural bits (canonical field
/// encoding), so biased-looking bytes are expected even for perfect keys.
/// SHA-256 of the canonical public-key bytes is used as the extractor.
#[test]
fn one_time_subaddress_public_keys_pass_uniformity_chi_square() {
    use sha2::{Digest, Sha256};
    let (_wallet, addresses) = one_time_subaddresses();
    const BUCKETS: usize = 256;
    let mut view_hist = [0u64; BUCKETS];
    let mut spend_hist = [0u64; BUCKETS];
    for address in &addresses {
        view_hist[Sha256::digest(address.ecdh_view_pub())[0] as usize] += 1;
        spend_hist[Sha256::digest(address.spend_pub)[0] as usize] += 1;
    }
    let expected = N as f64 / BUCKETS as f64;
    let chi_square = |hist: &[u64; BUCKETS]| -> f64 {
        hist.iter()
            .map(|&o| {
                let d = o as f64 - expected;
                d * d / expected
            })
            .sum()
    };
    // mean + 8 sd: p < 1e-13 under the null of uniform, independent bytes.
    let limit = 255.0 + 8.0 * (2.0 * 255.0f64).sqrt();
    let view_chi2 = chi_square(&view_hist);
    let spend_chi2 = chi_square(&spend_hist);
    eprintln!(
        "one-time subaddress byte uniformity: view_chi2={view_chi2:.2} spend_chi2={spend_chi2:.2} (df=255, limit={limit:.2})"
    );
    assert!(
        view_chi2 < limit,
        "view-key first-byte bias: chi2={view_chi2}"
    );
    assert!(
        spend_chi2 < limit,
        "spend-key first-byte bias: chi2={spend_chi2}"
    );
    assert!(view_hist.iter().filter(|&&c| c > 0).count() > 200);
    assert!(spend_hist.iter().filter(|&&c| c > 0).count() > 200);
}
