//! Hostile inputs a fuzz target found, kept as protocol cases so both languages refuse them.

use std::path::PathBuf;

use merge::checkpoint::Checkpoint;
use serde_json::Value;

fn case(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/hostile")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).expect("case")).expect("case json")
}

#[test]
fn a_carried_checkpoint_refuses_a_root_its_leaves_do_not_digest_to() {
    let case = case("rekey-laundered-root.json");
    let bytes = merge::bytes::decode_hex(case["checkpoint"].as_str().expect("hex")).expect("hex");
    let checkpoint = Checkpoint::decode(&bytes).expect("the page decodes");
    for epoch in [1, 2] {
        assert!(checkpoint.rekey(epoch).is_err(), "epoch {epoch}");
    }
    let prefix = usize::try_from(case["prefix"].as_u64().expect("prefix")).expect("prefix");
    let honest = Checkpoint::new(checkpoint.frames()[..prefix].to_vec()).encode();
    assert_eq!(
        Checkpoint::decode(&honest).expect("prefix").rekey(1),
        Ok(honest.clone()),
        "carrying an honest page into its own epoch changes nothing"
    );
}
