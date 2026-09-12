//! One SHA-256 helper and the registry of registered domain-separation strings.
//!
//! A domain string is the only thing keeping two derivations over structurally similar bytes from
//! colliding, so a typo in one is not a compile error and not a test failure — it is a hash that
//! silently disagrees with every other implementation of the protocol. Spelling each string
//! exactly once turns that class of mistake into a name that either resolves or does not compile.
//!
//! The strings themselves are normative: they are the ones `protocol/merge` registers, and
//! changing one here changes the wire.

use sha2::{Digest, Sha256};

/// The SHA-256 of `parts` concatenated in order.
#[must_use]
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

/// The registered node-content hash: the single derivation behind every content-addressed node
/// reference in the protocol.
///
/// Taking the raw family tag rather than a typed family lets a reviewer's own family spelling —
/// an enum, a `u8`, a fixture's `"state"` — reach the one derivation without first agreeing with
/// this crate about how families are named.
#[must_use]
pub fn node_content_hash(family_tag: u8, canonical: &[u8]) -> [u8; 32] {
    let canonical_length = u32::try_from(canonical.len()).expect("bounded canonical node");
    sha256(&[
        domain::NODE_CONTENT,
        &[family_tag],
        &canonical_length.to_be_bytes(),
        canonical,
    ])
}

pub mod domain {
    /// `FieldLineageKey` derivation, which is also the `StateScope`.
    pub const FIELD_LINEAGE_KEY: &[u8] = b"convex-embedded/merge/field-lineage-key\0";
    /// A provisional field lineage's retained `pf` digest.
    pub const PROVISIONAL_FIELD_LINEAGE: &[u8] =
        b"convex-embedded/merge/provisional-field-lineage\0";
    /// The content hash behind every node reference.
    pub const NODE_CONTENT: &[u8] = b"convex-embedded/merge/node-content\0";
    /// The scope-bound causal-context digest.
    pub const CONTEXT: &[u8] = b"convex-embedded/merge/context\0";
    /// The composed semantic root of one full fold base.
    pub const FULL_FOLD_BASE: &[u8] = b"convex-embedded/merge/full-fold-base\0";

    /// A settlement page's route.
    pub const PAGE_ROUTE: &[u8] = b"convex-embedded/merge/page-route\0";
    /// One settlement family page.
    pub const FAMILY_PAGE: &[u8] = b"convex-embedded/merge/family-page\0";
    /// One page-tree interior node.
    pub const PAGE_TREE_NODE: &[u8] = b"convex-embedded/merge/page-tree-node\0";
    /// The page directory.
    pub const PAGE_DIRECTORY: &[u8] = b"convex-embedded/merge/page-directory\0";
    /// The empty page directory.
    pub const PAGE_DIRECTORY_EMPTY: &[u8] = b"convex-embedded/merge/page-directory-empty\0";
    /// The settlement root wrapper.
    pub const SETTLEMENT_ROOT: &[u8] = b"convex-embedded/merge/settlement-root\0";
    /// One epoch's retention commitment.
    pub const EPOCH_RETENTION: &[u8] = b"convex-embedded/merge/epoch-retention\0";
    /// The merge-state root wrapper.
    pub const STATE_ROOT: &[u8] = b"convex-embedded/merge/state-root\0";

    /// One order page.
    pub const ORDER_PAGE: &[u8] = b"convex-embedded/merge/order-page\0";
    /// One order page's identity.
    pub const ORDER_PAGE_ID: &[u8] = b"convex-embedded/merge/order-page-id\0";
    /// The order root wrapper.
    pub const ORDER_ROOT: &[u8] = b"convex-embedded/merge/order-root\0";
    /// One order directory page.
    pub const ORDER_DIRECTORY_PAGE: &[u8] = b"convex-embedded/merge/order-directory-page\0";
    /// The order directory root.
    pub const ORDER_DIRECTORY_ROOT: &[u8] = b"convex-embedded/merge/order-directory-root\0";
    /// The empty order directory.
    pub const ORDER_DIRECTORY_EMPTY: &[u8] = b"convex-embedded/merge/order-directory-empty\0";
    /// One order index key.
    pub const ORDER_INDEX_KEY: &[u8] = b"convex-embedded/merge/order-index-key\0";

    /// One actor-clock Patricia leaf.
    pub const CLOCK_PATRICIA_LEAF: &[u8] = b"convex-embedded/merge/clock-patricia-leaf\0";
    /// One actor-clock Patricia branch.
    pub const CLOCK_PATRICIA_BRANCH: &[u8] = b"convex-embedded/merge/clock-patricia-branch\0";
    /// One actor-clock Patricia node reference.
    pub const CLOCK_PATRICIA_NODE_REF: &[u8] = b"convex-embedded/merge/clock-patricia-node-ref\0";

    /// The genesis feed prefix.
    pub const FEED_PREFIX_GENESIS: &[u8] = b"convex-embedded/merge/feed-prefix/genesis\0";
    /// One feed prefix step.
    pub const FEED_PREFIX_STEP: &[u8] = b"convex-embedded/merge/feed-prefix/step\0";
    /// One feed entry.
    pub const FEED_ENTRY: &[u8] = b"convex-embedded/merge/feed-entry\0";

    /// One cold value slot.
    pub const VALUE_SLOT: &[u8] = b"convex-embedded/merge/value-slot\0";
    /// One cold value manifest.
    pub const VALUE_MANIFEST: &[u8] = b"convex-embedded/merge/value-manifest\0";
    /// One cold value chunk.
    pub const VALUE_CHUNK: &[u8] = b"convex-embedded/merge/value-chunk\0";
    /// One cold value digest.
    pub const VALUE_DIGEST: &[u8] = b"convex-embedded/merge/value-digest\0";

    /// One group's fingerprint.
    pub const GROUP_FINGERPRINT: &[u8] = b"convex-embedded/merge/group-fingerprint\0";
    /// One coverage chunk.
    pub const COVERAGE_CHUNK: &[u8] = b"convex-embedded/merge/coverage-chunk\0";
    /// A container's outer owner.
    pub const OUTER_OWNER: &[u8] = b"convex-embedded/merge/outer-owner\0";
    /// One logical node root.
    pub const LOGICAL_NODE_ROOT: &[u8] = b"convex-embedded/merge/logical-node-root\0";
    /// One logical node child.
    pub const LOGICAL_NODE_CHILD: &[u8] = b"convex-embedded/merge/logical-node-child\0";
    /// An authenticated identity.
    pub const AUTHENTICATED_IDENTITY: &[u8] = b"convex-embedded/merge/authenticated-identity\0";
    /// The one identity shared by unauthenticated local writes.
    pub const UNAUTHENTICATED_IDENTITY: &[u8] = b"convex-embedded/merge/unauthenticated-identity\0";
    /// One text run fragment.
    pub const TEXT_RUN_FRAGMENT: &[u8] = b"convex-embedded/merge/text-run-fragment\0";
    /// One text-mark page.
    pub const TEXT_MARK_PAGE: &[u8] = b"convex-embedded/merge/text-mark-page\0";
}

#[cfg(test)]
mod tests {
    use super::{domain, node_content_hash, sha256};

    #[test]
    fn sha256_concatenates_its_parts() {
        assert_eq!(sha256(&[b"ab", b"cd"]), sha256(&[b"abcd"]));
    }

    #[test]
    fn node_content_hash_commits_to_family_and_length() {
        let base = node_content_hash(1, b"body");
        assert_ne!(base, node_content_hash(2, b"body"));
        assert_eq!(
            base,
            sha256(&[domain::NODE_CONTENT, &[1], &4u32.to_be_bytes(), b"body",])
        );
    }

    #[test]
    fn every_registered_domain_has_a_trailing_nul() {
        assert!(domain::CONTEXT.ends_with(b"\0"));
        for registered in [
            domain::FIELD_LINEAGE_KEY,
            domain::NODE_CONTENT,
            domain::FULL_FOLD_BASE,
            domain::PAGE_ROUTE,
            domain::STATE_ROOT,
        ] {
            assert!(registered.ends_with(b"\0"));
        }
    }
}
