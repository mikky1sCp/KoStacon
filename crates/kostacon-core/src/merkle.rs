//! Merkle tree over transaction ids.
//!
//! Leaves and internal nodes use different hash domains. An odd number of nodes
//! at a level duplicates the last node, as in Bitcoin. Blocks always contain at
//! least the coinbase transaction, but an empty input has a well-defined root.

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
        let mut next = Vec::with_capacity((level.len() + 1) / 2);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merkle_root_is_deterministic_and_order_sensitive() {
        let a = [1u8; 32];
        let b = [2u8; 32];
        let c = [3u8; 32];
        assert_eq!(merkle_root(&[a, b, c]), merkle_root(&[a, b, c]));
        assert_ne!(merkle_root(&[a, b, c]), merkle_root(&[c, b, a]));
        assert_ne!(merkle_root(&[a, b]), merkle_root(&[a, b, b]));
        assert_ne!(merkle_root(&[a]), a);
    }
}
