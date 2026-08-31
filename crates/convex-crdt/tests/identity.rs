use sha2::{Digest, Sha256};

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    output
}

#[test]
fn manifest_lists_the_exact_identity_vector_and_digest() {
    let manifest: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../../protocol/crdt/v1/manifest.json"))
            .expect("manifest decodes");
    let [entry] = manifest["identity"]
        .as_array()
        .expect("identity manifest is an array")
        .as_slice()
    else {
        panic!("manifest must list exactly one identity vector");
    };
    let bytes = include_bytes!("../../../protocol/crdt/v1/identity/vectors.json");
    assert_eq!(entry["path"], "identity/vectors.json");
    assert_eq!(
        entry["sha256"].as_str().expect("sha256 is text"),
        hex(&Sha256::digest(bytes))
    );
}
