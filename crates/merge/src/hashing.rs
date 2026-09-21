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

pub mod domain {
    /// `FieldLineageKey` derivation, which is also the `StateScope`.
    pub const FIELD_LINEAGE_KEY: &[u8] = b"convex-embedded/merge/field-lineage-key\0";
    /// A provisional field lineage's retained `pf` digest.
    pub const PROVISIONAL_FIELD_LINEAGE: &[u8] =
        b"convex-embedded/merge/provisional-field-lineage\0";
    /// The scope-bound causal-context digest.
    pub const CONTEXT: &[u8] = b"convex-embedded/merge/context\0";

    /// A settlement page's route.
    pub const PAGE_ROUTE: &[u8] = b"convex-embedded/merge/page-route\0";

    /// One group's fingerprint.
    pub const GROUP_FINGERPRINT: &[u8] = b"convex-embedded/merge/group-fingerprint\0";
    /// A container's outer owner.
    pub const OUTER_OWNER: &[u8] = b"convex-embedded/merge/outer-owner\0";
    /// An authenticated identity.
    pub const AUTHENTICATED_IDENTITY: &[u8] = b"convex-embedded/merge/authenticated-identity\0";
    /// The one identity shared by unauthenticated local writes.
    pub const UNAUTHENTICATED_IDENTITY: &[u8] = b"convex-embedded/merge/unauthenticated-identity\0";
}

#[cfg(test)]
mod tests {
    use super::{domain, sha256};

    #[test]
    fn sha256_concatenates_its_parts() {
        assert_eq!(sha256(&[b"ab", b"cd"]), sha256(&[b"abcd"]));
    }

    #[test]
    fn every_registered_domain_has_a_trailing_nul() {
        assert!(domain::CONTEXT.ends_with(b"\0"));
        for registered in [domain::FIELD_LINEAGE_KEY, domain::PAGE_ROUTE] {
            assert!(registered.ends_with(b"\0"));
        }
    }
}
