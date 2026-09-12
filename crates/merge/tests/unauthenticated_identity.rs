use merge::checkpoint::{authenticated_identity_key, unauthenticated_identity_key, FieldLineage};
use sha2::{Digest, Sha256};

#[test]
fn unauthenticated_provenance_uses_its_registered_domain_and_separates_replica_inserts() {
    let corpus: serde_json::Value = serde_json::from_slice(include_bytes!(
        "../../../protocol/merge/identity/vectors.json"
    ))
    .unwrap();
    let vector = &corpus["unauthenticatedIdentity"];
    let key = unauthenticated_identity_key();
    assert_eq!(
        key.as_slice(),
        Sha256::digest(format!("{}\0", vector["domain"].as_str().unwrap())).as_slice()
    );
    assert_eq!(merge::bytes::hex(&key), vector["rawHex"]);
    assert_eq!(
        format!("ik_{}", merge::bytes::hex(&key)),
        vector["expected"]
    );
    assert_ne!(
        key,
        authenticated_identity_key(vector["domain"].as_str().unwrap()).unwrap()
    );
    let cases = vector["provisionalLineages"].as_array().unwrap();
    assert_eq!(cases.len(), 2);
    let mut keys = std::collections::BTreeSet::new();
    for case in cases {
        let actual = FieldLineage::from_insert_provenance(
            &key,
            case["mutationId"].as_str().unwrap(),
            u32::try_from(case["insertOrdinal"].as_u64().unwrap()).unwrap(),
            case["table"].as_str().unwrap(),
            case["field"].as_str().unwrap(),
        )
        .unwrap();
        let FieldLineage::Provisional { digest } = actual else {
            panic!("expected provisional lineage")
        };
        assert_eq!(
            format!("pf_{}", merge::bytes::hex(&digest)),
            case["expected"]
        );
        keys.insert(digest);
    }
    assert_eq!(keys.len(), 2);
}
