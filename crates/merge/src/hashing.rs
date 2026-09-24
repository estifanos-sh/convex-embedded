//! One SHA-256 helper and the registry of registered domain-separation strings.
//!
//! A domain string is the only thing keeping two derivations over structurally similar bytes from
//! colliding, so a typo in one is not a compile error and not a test failure — it is a hash that
//! silently disagrees with every other implementation of the protocol. Spelling each string
//! exactly once turns that class of mistake into a name that either resolves or does not compile.
//!
//! The strings themselves are normative: changing one here changes the wire, and the wire
//! contract's fingerprint of the drawn set rotates with it.

use sha2::{Digest, Sha256};

/// The SHA-256 of `parts` concatenated in order.
#[must_use]
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    #[cfg(any(test, feature = "testkit"))]
    HASHES.with(|count| count.set(count.get() + 1));
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

#[cfg(any(test, feature = "testkit"))]
thread_local! {
    /// Digests taken on this thread, for counted-work gates.
    pub(crate) static HASHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// SHA-256 digests taken on this thread: the hashing work a cost gate counts.
#[cfg(any(test, feature = "testkit"))]
#[must_use]
pub fn hashes() -> usize {
    HASHES.with(std::cell::Cell::get)
}

pub mod domain {
    /// `FieldLineageKey` derivation, which is also the `StateScope`.
    pub const FIELD_LINEAGE_KEY: &[u8] = b"convex-embedded/merge/field-lineage-key\0";
    /// A provisional field lineage's retained `pf` digest.
    pub const PROVISIONAL_FIELD_LINEAGE: &[u8] =
        b"convex-embedded/merge/provisional-field-lineage\0";
    /// The scope-bound causal-context digest.
    pub const CONTEXT: &[u8] = b"convex-embedded/merge/context\0";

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
        assert!(domain::FIELD_LINEAGE_KEY.ends_with(b"\0"));
    }
}
