//! Closure under dense concurrency: every actor writes each round on the clock the round before
//! closed, so each context is an antichain of every actor's last group. A witness against the
//! author's own last group names every other actor, so a group costs what its witness names, and
//! closure checks the one cut those heads share once. A witness that omits a head, or names one
//! its base already holds, does not resolve.

use merge::checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope};
use merge::protocol::{CanonicalValue, Container, ContainerKind};
use merge::witness::{Base, Change, Witness};
use merge::{decode_group, encode_group, AuthoredOperation, Engine, GroupHeader, Refusal};

const ACTORS: u64 = 512;
const ROUNDS: u64 = 4;
const LINEAGE: [u8; 32] = [0x77; 32];

fn actor(index: u64) -> [u8; 16] {
    let mut actor = [0u8; 16];
    actor[0] = 0xc0;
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

/// The group of actor `index` in `round`, on every actor's group of the round before.
fn group(index: u64, round: u64, witness: Witness) -> merge::protocol::Group {
    let leaves: Vec<ActorClockLeaf> = if round == 0 {
        Vec::new()
    } else {
        (0..ACTORS)
            .map(|each| ActorClockLeaf {
                actor: actor(each),
                through_counter: round - 1,
                terminal_height: round,
            })
            .collect()
    };
    let scope = CausalScope {
        lineage_key: LINEAGE,
        epoch: 1,
    };
    let frame = encode_group(
        &GroupHeader {
            lineage: LINEAGE,
            actor: actor(index),
            counter: round,
            epoch: 1,
            context_root: context_digest(&scope, &actor_clock_root(&leaves).expect("clock")),
            witness,
        },
        &[AuthoredOperation::MapAssign {
            container: None,
            key: format!("{index}"),
            value: CanonicalValue::Null,
        }],
    )
    .expect("encodes");
    decode_group(&frame).expect("decodes")
}

/// Against the author's own last group: every other actor's last group is a change.
fn own_base(index: u64, round: u64) -> Witness {
    if round == 0 {
        return Witness::default();
    }
    let mut id = [0u8; 24];
    id[..16].copy_from_slice(&actor(index));
    id[16..].copy_from_slice(&(round - 1).to_be_bytes());
    let mut changes: Vec<Change> = (0..ACTORS)
        .filter(|each| *each != index)
        .map(|each| Change {
            actor: actor(each),
            counter: round - 1,
        })
        .collect();
    changes.sort();
    Witness {
        base: Base::Group(id),
        changes,
    }
}

#[test]
fn dense_concurrency_costs_what_each_witness_names() {
    let mut engine = engine();
    for round in 0..ROUNDS {
        let before = engine.closure_work();
        for index in 0..ACTORS {
            let group = group(index, round, own_base(index, round));
            engine.deliver(&group).expect("judged");
            assert!(engine.applied(&group.id), "{:?}", engine.refusal(&group.id));
        }
        let work = engine.closure_work();
        let heads = work.heads - before.heads;
        let compared = work.leaves - before.leaves;
        eprintln!("round {round}: heads {heads} compared {compared}");
        if round > 0 {
            // Every change names a group of the round before, all authored on one cut: closure
            // checks that cut once per group.
            assert!(heads <= usize::try_from(ACTORS).expect("fits") * 2);
            // A cut is compared by the nodes it does not share with the context: at most a
            // constant per change.
            let changes = usize::try_from(ACTORS * (ACTORS - 1)).expect("fits");
            assert!(
                compared <= 4 * changes,
                "{compared} compared for {changes} changes"
            );
        }
    }
}

#[test]
fn a_witness_omitting_a_head_or_restating_its_base_does_not_resolve() {
    let mut engine = engine();
    for round in 0..2 {
        for index in 0..ACTORS {
            engine
                .deliver(&group(index, round, own_base(index, round)))
                .expect("judged");
        }
    }
    let mut omitted = own_base(0, 2);
    omitted
        .changes
        .remove(usize::try_from(ACTORS / 2).expect("fits"));
    let refused = group(0, 2, omitted);
    engine.deliver(&refused).expect("judged");
    assert_eq!(engine.refusal(&refused.id), Some(Refusal::ContextMismatch));

    let mut restated = own_base(1, 2);
    restated.changes.push(Change {
        actor: actor(1),
        counter: 1,
    });
    restated.changes.sort();
    let refused = group(1, 2, restated);
    engine.deliver(&refused).expect("judged");
    assert_eq!(engine.refusal(&refused.id), Some(Refusal::NonCanonical));
}
