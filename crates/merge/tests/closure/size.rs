//! What a causal context costs as a field's writers and history grow. A frame carries a witness —
//! a base the receiver holds and the actors past it — so authoring, wire bytes, verifying and
//! closure cost what changed since the base, never the field's writers or its history. Every gate
//! here runs the same workload at 1x and 10x writers, or 1x and 10x history, and asserts the
//! counted work per group does not grow with them.

use merge::checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope};
use merge::protocol::{CanonicalValue, Container, ContainerKind};
use merge::witness::{Base, Change, Witness, MAX_CHANGES};
use merge::{decode_group, encode_group, AuthoredOperation, Engine, GroupHeader};

const LINEAGE: [u8; 32] = [0x3c; 32];

fn actor(index: u64) -> [u8; 16] {
    let mut actor = [0u8; 16];
    // Spread actors over the trie as random 128-bit ids do, so shared prefixes are ~log2(A).
    let spread = (index + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    actor[..8].copy_from_slice(&spread.to_be_bytes());
    actor[0] |= 1;
    actor[8..].copy_from_slice(&(index + 1).to_be_bytes());
    actor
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
    .scoped(LINEAGE)
}

/// The group `actor` authors at `counter` on everything `engine` holds.
fn author(engine: &Engine, actor: [u8; 16], counter: u64) -> Vec<u8> {
    encode_group(
        &GroupHeader {
            lineage: LINEAGE,
            actor,
            counter,
            epoch: 1,
            context_root: engine.context_root().expect("a root"),
            witness: engine.context_witness(&actor).expect("a witness"),
        },
        &[AuthoredOperation::MapAssign {
            container: None,
            key: merge::bytes::hex(&actor),
            value: CanonicalValue::Null,
        }],
    )
    .expect("encodes")
}

fn deliver(engine: &mut Engine, frame: &[u8]) {
    let group = decode_group(frame).expect("decodes");
    engine.deliver(&group).expect("judged");
    assert!(
        engine.applied(&group.id),
        "{} refused {:?}",
        group.id,
        engine.refusal(&group.id)
    );
}

/// Per group, over a run: wire bytes, hashes a receiver spends delivering it, hashes its author
/// spends rooting and describing it, and the trie nodes closure compared.
#[derive(Debug)]
struct Cost {
    bytes: usize,
    receive: usize,
    author: usize,
    closure: usize,
}

/// `writers` actors each write once, each having seen every write before it, then one more
/// writer writes `run` groups. Returns the run's cost per group.
fn churn(writers: u64, run: u64) -> Cost {
    let mut device = engine();
    let mut receiver = engine();
    for index in 0..writers {
        let frame = author(&device, actor(index), 0);
        deliver(&mut device, &frame);
        deliver(&mut receiver, &frame);
    }
    let active = actor(writers);
    let (mut bytes, mut receive, mut spent) = (0, 0, 0);
    let closure = receiver.closure_work().leaves;
    for counter in 0..run {
        let before = merge::hashing::hashes();
        let frame = author(&device, active, counter);
        spent += merge::hashing::hashes() - before;
        bytes += frame.len();
        deliver(&mut device, &frame);
        let before = merge::hashing::hashes();
        deliver(&mut receiver, &frame);
        receive += merge::hashing::hashes() - before;
    }
    let groups = usize::try_from(run).expect("fits");
    Cost {
        bytes: bytes / groups,
        receive: receive / groups,
        author: spent / groups,
        closure: (receiver.closure_work().leaves - closure) / groups,
    }
}

/// `log2` of the writers, the factor a trie path legitimately grows by.
const fn depth(writers: u64) -> usize {
    (64 - writers.leading_zeros()) as usize
}

#[test]
fn a_groups_cost_does_not_grow_with_the_fields_writers() {
    let narrow = churn(400, 40);
    let wide = churn(4_000, 40);
    eprintln!("writers 400: {narrow:?}\nwriters 4,000: {wide:?}");
    assert_eq!(wide.bytes, narrow.bytes, "a frame grew with the writers");
    let path = |cost: usize, writers: u64| cost / depth(writers).max(1);
    assert!(
        path(wide.receive, 4_000) <= path(narrow.receive, 400) + 2,
        "receiving hashed {} per group at 4,000 writers and {} at 400",
        wide.receive,
        narrow.receive
    );
    assert!(
        path(wide.author, 4_000) <= path(narrow.author, 400) + 2,
        "authoring hashed {} per group at 4,000 writers and {} at 400",
        wide.author,
        narrow.author
    );
    assert!(wide.closure <= narrow.closure + 2 * depth(4_000));
}

#[test]
fn a_groups_cost_does_not_grow_with_the_fields_history() {
    let short = churn(200, 30);
    let long = churn(200, 300);
    eprintln!("run 30: {short:?}\nrun 300: {long:?}");
    assert!(
        long.bytes <= short.bytes + 2,
        "a frame grew with the history"
    );
    assert!(long.receive <= short.receive + 2);
    assert!(long.author <= short.author + 2);
    assert!(long.closure <= short.closure + 2);
}

/// Writers arriving one after another, each having seen the last: a field takes any number of
/// them, since each witness names the group before it and changes nothing past it.
#[test]
fn a_field_takes_more_writers_than_one_witness_changes() {
    let mut device = engine();
    let writers = u64::try_from(MAX_CHANGES).expect("fits") + 904;
    let mut largest = 0;
    for index in 0..writers {
        let frame = author(&device, actor(index), 0);
        largest = largest.max(frame.len());
        deliver(&mut device, &frame);
    }
    assert!(largest < 200, "a frame of {largest} bytes");
}

/// A cold receiver rebuilding a whole context hashes each leaf and each branch once: the trie is
/// path-compressed, so 2A - 1 nodes and the context digest, whatever A is.
#[test]
fn a_whole_context_hashes_each_node_once() {
    for writers in [10u64, 100, 1_000, 4_096] {
        let leaves: Vec<ActorClockLeaf> = (0..writers)
            .map(|index| ActorClockLeaf {
                actor: actor(index),
                through_counter: 7,
                terminal_height: 8,
            })
            .collect();
        let before = merge::hashing::hashes();
        let root = actor_clock_root(&leaves).expect("clock");
        let digest = context_digest(
            &CausalScope {
                lineage_key: LINEAGE,
                epoch: 1,
            },
            &root,
        );
        assert_ne!(digest, [0; 32]);
        let spent = merge::hashing::hashes() - before;
        assert_eq!(spent, 2 * usize::try_from(writers).expect("fits"));
    }
}

/// One witness carries at most `MAX_CHANGES` actors past its base.
#[test]
fn a_witness_past_its_change_bound_is_not_a_frame() {
    let mut changes: Vec<Change> = (0..=u64::try_from(MAX_CHANGES).expect("fits"))
        .map(|index| Change {
            actor: actor(index),
            counter: 0,
        })
        .collect();
    changes.sort();
    let header = GroupHeader {
        lineage: LINEAGE,
        actor: [0x11; 16],
        counter: 0,
        epoch: 1,
        context_root: [0; 32],
        witness: Witness {
            base: Base::Empty,
            changes,
        },
    };
    assert!(encode_group(
        &header,
        &[AuthoredOperation::MapAssign {
            container: None,
            key: "k".to_owned(),
            value: CanonicalValue::Null,
        }],
    )
    .is_err());
}

/// A device that has seen `heads` writers each authoring on nothing.
fn antichain(heads: u64) -> Engine {
    let mut device = engine();
    for index in 0..heads {
        deliver(&mut device, &author(&engine(), actor(index), 0));
    }
    device
}

/// The group `actor` authors at `counter` on everything `engine` holds, or why it cannot.
fn authored(engine: &Engine, actor: [u8; 16]) -> Result<Vec<u8>, merge::EncodeError> {
    encode_group(
        &GroupHeader {
            lineage: LINEAGE,
            actor,
            counter: 0,
            epoch: 1,
            context_root: engine.context_root().expect("a root"),
            witness: engine.context_witness(&actor).expect("a witness"),
        },
        &[AuthoredOperation::MapAssign {
            container: None,
            key: "k".to_owned(),
            value: CanonicalValue::Null,
        }],
    )
}

/// A writer authors while some base it can name — its own previous group, or the group placed
/// highest — leaves at most `MAX_CHANGES` heads past it; past that its group is refused
/// `limitExceeded` (`EncodeError::TooManyChanges`), as a hosted edit is.
#[test]
fn a_writer_past_a_witness_change_bound_cannot_author() {
    let heads = u64::try_from(MAX_CHANGES).expect("fits");
    let at_bound = antichain(heads + 1);
    let frame = authored(&at_bound, actor(heads + 1)).expect("authors at the bound");
    let group = decode_group(&frame).expect("decodes");
    assert_eq!(group.witness.changes.len(), MAX_CHANGES);

    let past = antichain(heads + 2);
    assert_eq!(
        authored(&past, actor(heads + 2)),
        Err(merge::EncodeError::TooManyChanges)
    );
}
