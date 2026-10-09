//! The store's layout identity names the bytes every record codec writes: one record of each
//! kind, written from fixed values by the product's own writers, is pinned here, and the identity
//! digests the pin. A codec that writes other bytes fails this test until its snapshot is
//! accepted, and then opens a store an earlier codec wrote as `EMBEDDED_STORE_INCOMPATIBLE`
//! rather than reading its records as corrupt.

use std::fmt::Write as _;

#[test]
fn the_layout_identity_names_the_bytes_every_record_codec_writes() {
    let entries = storage::testkit::records().expect("records");
    for table in storage::testkit::tables() {
        assert!(
            entries.iter().any(|(label, _, _)| *label == table),
            "no record of {table} is pinned"
        );
    }
    let mut text = String::new();
    for (label, key, value) in &entries {
        writeln!(text, "{label} {} {}", hex(key), hex(value)).expect("a line");
    }
    let text = text.trim_end();
    insta::assert_snapshot!("records", text);
    assert_eq!(storage::testkit::digest(text), storage::testkit::PINNED);
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        write!(out, "{byte:02x}").expect("hex");
        out
    })
}
