//! A context root binds the field: the same leaves digested for another lineage are a root no
//! group of this field can carry, on every ingest path.

use merge::checkpoint::{actor_clock_root, context_digest, verify_context_root, CausalScope};
use merge::protocol::{CanonicalValue, Container, ContainerKind};
use merge::{decode_group, encode_group, AuthoredOperation, Engine, GroupHeader, Refusal};

const FIELD: [u8; 32] = [0x5a; 32];
const OTHER: [u8; 32] = [0xa5; 32];

fn frame(root_lineage: [u8; 32]) -> Vec<u8> {
    let scope = CausalScope {
        lineage_key: root_lineage,
        epoch: 1,
    };
    encode_group(
        &GroupHeader {
            lineage: FIELD,
            actor: [0x11; 16],
            counter: 0,
            epoch: 1,
            context_root: context_digest(&scope, &actor_clock_root(&[]).expect("clock")),
            context: Vec::new(),
        },
        &[AuthoredOperation::MapAssign {
            container: None,
            key: "k".to_owned(),
            value: CanonicalValue::Null,
        }],
    )
    .expect("encodes")
}

fn engine() -> Engine {
    Engine::new(
        "1",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Map,
        }],
    )
    .expect("engine")
    .scoped(FIELD)
}

#[test]
fn a_root_digested_for_another_field_is_a_context_mismatch() {
    let foreign = decode_group(&frame(OTHER)).expect("decodes");
    assert_eq!(verify_context_root(&foreign), Err(Refusal::ContextMismatch));
    let mut engine = engine();
    engine.deliver(&foreign).expect("judged");
    assert!(!engine.applied(&foreign.id));
    assert_eq!(engine.refusal(&foreign.id), Some(Refusal::ContextMismatch));

    let own = decode_group(&frame(FIELD)).expect("decodes");
    assert_eq!(verify_context_root(&own), Ok(()));
    let mut engine = self::engine();
    engine.deliver(&own).expect("judged");
    assert!(engine.applied(&own.id));
}

#[test]
fn the_empty_root_differs_by_lineage() {
    assert_ne!(
        merge::engine::empty_context_root(1, &FIELD),
        merge::engine::empty_context_root(1, &OTHER)
    );
    assert_eq!(
        engine().context_root(),
        Some(merge::engine::empty_context_root(1, &FIELD))
    );
}
