use std::{fs, path::PathBuf};

use merge::{
    protocol::{CanonicalValue, ContainerKind},
    Author, AuthorView, GroupHeader,
};
use serde_json::json;

fn native_authoring_fixture() -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/binding/native-authoring.json");
    serde_json::from_slice(&fs::read(path).expect("native authoring fixture"))
        .expect("native authoring JSON")
}

fn stage(author: &mut Author) {
    let text = author
        .container_create(ContainerKind::Text)
        .expect("create text");
    let value = author.container_value(&text).expect("text value");
    author
        .map_assign(None, "text", value)
        .expect("publish text");
    author
        .text_insert(Some(&text), None, "hello")
        .expect("insert text");
    author
        .map_assign(
            None,
            "title",
            CanonicalValue::String {
                value: "capsule".to_owned(),
            },
        )
        .expect("assign title");
}

#[test]
fn rust_group_author_encodes_and_validates_a_complete_frame() {
    let fixture = native_authoring_fixture();
    assert_eq!(
        fixture["execution"]["authority"],
        "rust-sole-semantic-author"
    );
    assert_eq!(fixture["execution"]["binding"], "mergeFieldAuthorExecute");
    assert_eq!(fixture["platforms"]["browser"]["capsule"], "forbidden");

    let header = GroupHeader {
        actor: [0x45; 16],
        counter: 9,
        epoch: 7,
        context_root: [0x71; 32],
        context: Vec::new(),
    };
    let view = AuthorView::decode(
        ContainerKind::Map,
        &json!({"": {"kind": "map", "entries": []}}),
    )
    .expect("root map view");
    let worker = Author::new(header, view).expect("worker author");
    let capsule = worker.capsule().expect("fresh author capsule");
    let copied = capsule.clone();
    let mut caller = Author::decode(&copied).expect("rehydrate caller author");

    stage(&mut caller);
    let frame = caller.finish().expect("caller finish").frame().to_vec();
    assert_eq!(
        Author::decode(&capsule)
            .expect("worker validator")
            .replay(&frame)
            .expect("validate exact frame")
            .frame(),
        frame
    );

    let mut wrong = serde_json::from_slice::<serde_json::Value>(&capsule).expect("capsule JSON");
    for field in ["counter", "epoch", "contextRoot"] {
        let original = wrong[field].clone();
        wrong[field] = if field == "contextRoot" {
            serde_json::to_value([0_u8; 32]).expect("zero context")
        } else {
            json!(10)
        };
        let mismatched = serde_json::to_vec(&wrong).expect("mismatched capsule");
        assert!(Author::decode(&mismatched)
            .expect("valid mismatched capsule")
            .replay(&frame)
            .is_err());
        wrong[field] = original;
    }

    let mut forged_frame = frame;
    forged_frame[0] ^= 0x01;
    assert!(Author::decode(&capsule)
        .expect("forged frame validator")
        .replay(&forged_frame)
        .is_err());

    let mut forged = capsule;
    let last = forged.last_mut().expect("nonempty capsule");
    *last ^= 0xff;
    assert!(Author::decode(&forged).is_err());
}

/// An execution view reads the field container by container and renders nothing whole.
struct Empty;

impl merge::AuthorSource for Empty {
    fn container_kind(&self, _: &str) -> Option<ContainerKind> {
        None
    }
    fn scalars(&self, _: &str) -> Option<Vec<merge::RawScalar>> {
        None
    }
    fn sequence(&self, _: &str) -> Option<Vec<merge::RawPosition>> {
        None
    }
    fn tree(&self, _: &str) -> Option<merge::AuthorTree> {
        None
    }
}

#[test]
fn execution_author_cannot_be_exported_as_a_capsule() {
    let header = GroupHeader {
        actor: [0x46; 16],
        counter: 10,
        epoch: 7,
        context_root: [0x72; 32],
        context: Vec::new(),
    };
    let view = AuthorView::new(ContainerKind::Map, std::sync::Arc::new(Empty));
    let mut author = Author::new(header, view).expect("execution author");

    assert!(author.capsule().is_err());

    stage(&mut author);
    assert!(!author.finish().expect("execution frame").frame().is_empty());
}
