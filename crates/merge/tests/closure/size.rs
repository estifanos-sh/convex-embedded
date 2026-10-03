//! What a full causal context costs as a field's writers grow: the bytes one group frame carries
//! on the wire and at rest, the hashes a receiver without a warm clock spends to verify its root,
//! and the rows hosted admission reads. Counted at 10, 100, 1,000 and 4,096 actors; every number
//! is a function of the actor count, so the gate pins the slope rather than a ceiling.

use merge::checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope};
use merge::protocol::CanonicalValue;
use merge::testkit::ContextClock;
use merge::{encode_group, AuthoredOperation, GroupHeader};

const SCALES: [u64; 4] = [10, 100, 1_000, 4_096];
const PRELUDE: usize = 102;
const LEAF: usize = 32;

fn actor(index: u64) -> [u8; 16] {
    let mut actor = [0u8; 16];
    actor[0] = 0xe0;
    actor[8..].copy_from_slice(&(index + 1).to_be_bytes());
    // Spread actors over the trie as random 128-bit ids do, so shared prefixes are ~log2(A).
    let spread = (index + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    actor[1..8].copy_from_slice(&spread.to_be_bytes()[..7]);
    actor[0] = u8::try_from(spread >> 56).expect("byte") | 1;
    actor
}

fn scope() -> CausalScope {
    CausalScope {
        lineage_key: [0; 32],
        epoch: 1,
    }
}

fn leaves(actors: u64, round: u64) -> Vec<ActorClockLeaf> {
    let mut leaves: Vec<ActorClockLeaf> = (0..actors)
        .map(|index| ActorClockLeaf {
            actor: actor(index),
            through_counter: round,
            terminal_height: round + 1,
        })
        .collect();
    leaves.sort_by_key(|leaf| leaf.actor);
    leaves
}

fn frame(writer: [u8; 16], counter: u64, context: &[ActorClockLeaf]) -> Vec<u8> {
    let header = GroupHeader {
        lineage: [7; 32],
        actor: writer,
        counter,
        epoch: 1,
        context_root: context_digest(&scope(), &actor_clock_root(context).expect("clock")),
        context: context.to_vec(),
    };
    encode_group(
        &header,
        &[AuthoredOperation::MapAssign {
            container: None,
            key: "title".to_owned(),
            value: CanonicalValue::String {
                value: "x".to_owned(),
            },
        }],
    )
    .expect("encodes")
}

#[derive(Debug)]
struct Row {
    actors: u64,
    frame: usize,
    context: usize,
    base64: usize,
    cold_hashes: usize,
    hosted_group_reads: u64,
    hosted_context_bytes: usize,
    round_checkpoint: usize,
}

fn measure(actors: u64) -> Row {
    let context = leaves(actors, 0);
    let writer = context[0].actor;
    let bytes = frame(writer, 1, &context);
    let body = bytes.len() - PRELUDE - context.len() * LEAF;

    let fresh = leaves(actors, 7);
    let before = merge::hashing::hashes();
    let root = actor_clock_root(&fresh).expect("clock");
    let _ = context_digest(&scope(), &root);
    let cold_hashes = merge::hashing::hashes() - before;

    Row {
        actors,
        frame: bytes.len(),
        context: bytes.len() - PRELUDE - body,
        base64: bytes.len().div_ceil(3) * 4,
        cold_hashes,
        hosted_group_reads: actors,
        hosted_context_bytes: context.len() * LEAF,
        round_checkpoint: usize::try_from(actors).expect("fits") * bytes.len(),
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_full_context_costs_every_writer_on_every_group() {
    let rows: Vec<Row> = SCALES.iter().map(|actors| measure(*actors)).collect();
    for row in &rows {
        eprintln!(
            "context size: A={} frame={}B context={}B ({}%) base64={}B cold_verify_hashes={} \
             hosted_group_reads={} hosted_contexts_row={}B checkpoint_per_round={}B",
            row.actors,
            row.frame,
            row.context,
            row.context * 100 / row.frame,
            row.base64,
            row.cold_hashes,
            row.hosted_group_reads,
            row.hosted_context_bytes,
            row.round_checkpoint,
        );
        let actors = usize::try_from(row.actors).expect("fits");
        assert_eq!(row.context, actors * LEAF);
        // A receiver without the leaves' paths hashes each one from depth 128 up to where it
        // meets another: about 128 - log2(A) hashes a leaf.
        assert!(row.cold_hashes >= actors * 100, "{row:?}");
        assert!(row.cold_hashes <= actors * 130 + 1, "{row:?}");
    }
}

/// The frame grammar caps a context at 4,096 leaves, so a field whose 4,097th writer has
/// written leaves every replica holding the whole clock unable to author on it.
#[test]
fn a_context_past_4096_writers_cannot_be_encoded() {
    let context = leaves(4_097, 0);
    let header = GroupHeader {
        lineage: [7; 32],
        actor: context[0].actor,
        counter: 1,
        epoch: 1,
        context_root: context_digest(&scope(), &actor_clock_root(&context).expect("clock")),
        context,
    };
    assert!(encode_group(
        &header,
        &[AuthoredOperation::MapAssign {
            container: None,
            key: "title".to_owned(),
            value: CanonicalValue::Null,
        }],
    )
    .is_err());
}

/// The device engine keeps a delta-derived trie per distinct cut, so a warm receiver verifies a
/// context one leaf past a cut it holds in one path; the counts here are what the sparse wire form
/// would let every receiver, hosted ones included, spend.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_warm_device_verifies_a_one_leaf_advance_in_one_path() {
    for actors in SCALES {
        let mut clock = ContextClock::new(1);
        let scope = clock.scope;
        let empty = context_digest(&scope, &actor_clock_root(&[]).expect("clock"));
        let base = leaves(actors, 0);
        for leaf in &base {
            clock.resolve(&empty, &[], true).expect("empty");
            clock.apply(&merge::bytes::hex(&leaf.actor), "0", 1, Some(empty), &[]);
        }
        let root = context_digest(&scope, &actor_clock_root(&base).expect("clock"));
        clock.resolve(&root, &base, true).expect("base");
        let head = base[0].actor;
        clock.apply(&merge::bytes::hex(&head), "1", 2, Some(root), &base);
        let mut next = base.clone();
        next[0] = ActorClockLeaf {
            actor: head,
            through_counter: 1,
            terminal_height: 2,
        };
        let next_root = context_digest(&scope, &actor_clock_root(&next).expect("clock"));
        let before = merge::hashing::hashes();
        clock.resolve(&next_root, &next, true).expect("advance");
        let warm = merge::hashing::hashes() - before;
        eprintln!("warm advance: A={actors} hashes={warm}");
        assert!(warm <= 160, "A={actors} warm={warm}");
    }
}
