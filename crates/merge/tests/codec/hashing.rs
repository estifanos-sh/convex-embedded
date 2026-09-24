use merge::hashing::{domain, sha256};

#[test]
fn sha256_concatenates_its_parts() {
    assert_eq!(sha256(&[b"ab", b"cd"]), sha256(&[b"abcd"]));
}

#[test]
fn every_registered_domain_has_a_trailing_nul() {
    assert!(domain::CONTEXT.ends_with(b"\0"));
    assert!(domain::FIELD_LINEAGE_KEY.ends_with(b"\0"));
}
