use merge::checkpoint::{authenticated_identity_key, FieldLineage};

#[test]
fn manifest_lists_the_exact_identity_vector() {
    let manifest: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../../protocol/merge/manifest.json"))
            .expect("manifest decodes");
    let [entry] = manifest["identity"]
        .as_array()
        .expect("identity manifest is an array")
        .as_slice()
    else {
        panic!("manifest must list exactly one identity vector");
    };
    assert_eq!(entry["path"], "identity/vectors.json");
}

#[test]
fn field_lineage_constructors_consume_registered_identity_vectors() {
    let corpus: serde_json::Value = serde_json::from_slice(include_bytes!(
        "../../../protocol/merge/identity/vectors.json"
    ))
    .expect("identity vectors decode");
    let identity = &corpus["identityKeys"][0];
    let identity_key = authenticated_identity_key(
        identity["tokenIdentifier"]
            .as_str()
            .expect("tokenIdentifier is text"),
    )
    .expect("identity key derives");
    assert_eq!(
        identity_key,
        merge::bytes::decode_hex_array(identity["rawHex"].as_str().expect("rawHex is text"))
            .expect("identity key is canonical hex")
    );

    let vector = &corpus["provisionalLineages"][0];
    let lineage = FieldLineage::from_insert_provenance(
        &identity_key,
        vector["mutationId"].as_str().expect("mutationId is text"),
        u32::try_from(
            vector["insertOrdinal"]
                .as_u64()
                .expect("insertOrdinal is u64"),
        )
        .expect("insertOrdinal fits u32"),
        vector["table"].as_str().expect("table is text"),
        vector["field"].as_str().expect("field is text"),
    )
    .expect("provisional lineage derives");
    let FieldLineage::Provisional { digest } = lineage else {
        panic!("insert provenance must produce provisional lineage");
    };
    assert_eq!(
        digest,
        merge::bytes::decode_hex_array(
            vector["expected"]
                .as_str()
                .expect("expected is text")
                .strip_prefix("pf_")
                .expect("expected uses pf prefix")
        )
        .expect("provisional digest is canonical hex")
    );
}
