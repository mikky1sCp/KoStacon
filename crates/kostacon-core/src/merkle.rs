//! Merkle tree over transaction ids.
//!
//! Leaves and internal nodes use different hash domains. An odd number of nodes
//! at a level duplicates the last node, as in Bitcoin. Blocks always contain at
//! least the coinbase transaction, but an empty input has a well-defined root.
//!
//! v0.3.0 adds [`merkle_branch`] and [`verify_merkle_branch`] used by the
//! `GetTxProof`/`TxProof` P2P messages for SPV clients.

use crate::types::Hash32;
use kostacon_crypto::hash::hash256;

pub fn merkle_root(txids: &[Hash32]) -> Hash32 {
    if txids.is_empty() {
        return hash256("KoStacon/merkle-empty/v1", &[]);
    }
    let mut level: Vec<Hash32> = txids
        .iter()
        .map(|id| hash256("KoStacon/merkle-leaf/v1", &[id.as_slice()]))
        .collect();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        let mut i = 0;
        while i < level.len() {
            let left = &level[i];
            let right = if i + 1 < level.len() {
                &level[i + 1]
            } else {
                &level[i]
            };
            next.push(hash256(
                "KoStacon/merkle-node/v1",
                &[left.as_slice(), right.as_slice()],
            ));
            i += 2;
        }
        level = next;
    }
    level[0]
}

fn parent(left: &Hash32, right: &Hash32) -> Hash32 {
    hash256(
        "KoStacon/merkle-node/v1",
        &[left.as_slice(), right.as_slice()],
    )
}

/// Build the Merkle branch for `txids[index]`. Returns `(branch, root)` where
/// `branch` lists sibling hashes from the leaf level up to (but excluding) the
/// root. Returns `None` when `index` is out of range or `txids` is empty.
pub fn merkle_branch(txids: &[Hash32], index: usize) -> Option<(Vec<Hash32>, Hash32)> {
    if txids.is_empty() || index >= txids.len() {
        return None;
    }
    let mut level: Vec<Hash32> = txids
        .iter()
        .map(|id| hash256("KoStacon/merkle-leaf/v1", &[id.as_slice()]))
        .collect();
    let mut idx = index;
    let mut branch = Vec::new();
    while level.len() > 1 {
        let sibling_idx = if idx.is_multiple_of(2) {
            if idx + 1 < level.len() {
                idx + 1
            } else {
                idx
            }
        } else {
            idx - 1
        };
        branch.push(level[sibling_idx]);
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        let mut i = 0;
        while i < level.len() {
            let right = if i + 1 < level.len() {
                &level[i + 1]
            } else {
                &level[i]
            };
            next.push(parent(&level[i], right));
            i += 2;
        }
        level = next;
        idx /= 2;
    }
    Some((branch, level[0]))
}

/// Verify a Merkle branch for `txid` at `leaf_index` out of `tx_count`
/// transactions against `root`. Rejects inconsistent index/count and branch
/// lengths (the branch length must equal the depth of the duplicated tree).
pub fn verify_merkle_branch(
    txid: &Hash32,
    leaf_index: u32,
    tx_count: u32,
    branch: &[Hash32],
    root: &Hash32,
) -> bool {
    if tx_count == 0 || leaf_index >= tx_count {
        return false;
    }
    // Expected depth: number of halvings until a single node remains.
    let mut width = tx_count as usize;
    let mut expected_depth = 0usize;
    while width > 1 {
        width = width.div_ceil(2);
        expected_depth += 1;
    }
    if branch.len() != expected_depth {
        return false;
    }
    let mut cur = hash256("KoStacon/merkle-leaf/v1", &[txid.as_slice()]);
    let mut idx = leaf_index;
    for sibling in branch {
        if idx.is_multiple_of(2) {
            cur = parent(&cur, sibling);
        } else {
            cur = parent(sibling, &cur);
        }
        idx /= 2;
    }
    &cur == root
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<Hash32> {
        (0..n)
            .map(|i| hash256("KoStacon/test-leaf/v1", &[&(i as u64).to_le_bytes()]))
            .collect()
    }

    #[test]
    fn every_branch_verifies_for_various_widths() {
        for n in 1..=17usize {
            let txids = ids(n);
            let root = merkle_root(&txids);
            for i in 0..n {
                let (branch, b_root) = merkle_branch(&txids, i).unwrap();
                assert_eq!(b_root, root, "n={n} i={i}");
                assert!(verify_merkle_branch(
                    &txids[i], i as u32, n as u32, &branch, &root
                ));
            }
        }
    }

    #[test]
    fn rejects_tampered_branch_index_or_count() {
        let txids = ids(5);
        let root = merkle_root(&txids);
        let (branch, _) = merkle_branch(&txids, 2).unwrap();
        let mut bad = branch.clone();
        bad[0][0] ^= 1;
        assert!(!verify_merkle_branch(&txids[2], 2, 5, &bad, &root));
        assert!(!verify_merkle_branch(&txids[1], 1, 5, &branch, &root));
        // Wrong tree depth (4 leaves => 2 siblings, branch has 3) is rejected.
        assert!(!verify_merkle_branch(&txids[2], 2, 4, &branch, &root));
        // Out-of-range leaf index is rejected.
        assert!(!verify_merkle_branch(&txids[2], 5, 5, &branch, &root));
        // Note: for odd-width duplication trees, `tx_count` is not bound by
        // the branch alone (e.g. 5 and 6 leaves share the path for index 2);
        // SPV clients therefore treat `tx_count` as informational and rely on
        // the header's `merkle_root` for the security binding.
        assert!(merkle_branch(&txids, 5).is_none());
        assert!(merkle_branch(&[], 0).is_none());
    }
}
