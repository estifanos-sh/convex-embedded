//! The published causal-context roots, derived by the shipped clock trie.

use std::{fs, path::PathBuf};

use merge::{
    bytes::hex,
    checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope, FieldLineage},
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    lineages: Vec<Lineage>,
    contexts: Vec<Context>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Lineage {
    label: String,
    table: String,
    hosted_row_id: String,
    field: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Context {
    name: String,
    lineage: String,
    epoch: String,
    entry_runs: Vec<EntryRun>,
    expected_root: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryRun {
    start_actor_id: String,
    count: usize,
    through_counter: String,
    terminal_height: String,
}

fn fixture() -> Fixture {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/maintenance/checkpoint-causal-context.json");
    serde_json::from_slice(&fs::read(path).expect("fixture")).expect("fixture JSON")
}

fn leaves(context: &Context) -> Vec<ActorClockLeaf> {
    context
        .entry_runs
        .iter()
        .flat_map(|run| {
            let start = u128::from_str_radix(&run.start_actor_id, 16).expect("actor hex");
            let through_counter: u64 = run.through_counter.parse().expect("counter");
            let terminal_height: u64 = run.terminal_height.parse().expect("height");
            (0..run.count).map(move |offset| ActorClockLeaf {
                actor: (start + offset as u128).to_be_bytes(),
                through_counter,
                terminal_height,
            })
        })
        .collect()
}

fn context_root(context: &Context, lineages: &[Lineage]) -> String {
    let lineage = lineages
        .iter()
        .find(|lineage| lineage.label == context.lineage)
        .expect("registered lineage");
    let scope = CausalScope::new(
        &FieldLineage::Final {
            table: lineage.table.clone(),
            hosted_row_id: lineage.hosted_row_id.clone(),
            field: lineage.field.clone(),
        },
        context.epoch.parse().expect("epoch"),
    );
    let clock = actor_clock_root(&leaves(context)).expect("distinct actors");
    format!("cc_{}", hex(&context_digest(&scope, &clock)))
}

#[test]
fn sparse_context_roots_match_lineage_and_epoch_bound_literals() {
    let fixture = fixture();
    assert!(fixture.contexts.len() > 3);
    for context in &fixture.contexts {
        assert_eq!(
            context_root(context, &fixture.lineages),
            context.expected_root,
            "{}",
            context.name
        );
    }
}

#[test]
fn sparse_context_roots_preserve_heights_above_u32_and_js_safe_integer() {
    let fixture = fixture();
    for (name, height) in [
        ("height-over-u32", "4294967296"),
        ("height-over-js-safe", "9007199254740993"),
    ] {
        let context = fixture
            .contexts
            .iter()
            .find(|context| context.name == name)
            .expect("published context");
        assert_eq!(context.entry_runs[0].terminal_height, height);
    }
}

#[test]
fn sparse_context_root_binds_maximum_height() {
    let fixture = fixture();
    let mut context = fixture
        .contexts
        .iter()
        .find(|context| context.name == "many-heads")
        .expect("published context")
        .clone();
    let expected = context_root(&context, &fixture.lineages);
    context.entry_runs[0].terminal_height = "2".to_owned();
    assert_ne!(context_root(&context, &fixture.lineages), expected);
}

#[test]
fn sparse_context_root_binds_lineage_and_epoch() {
    let fixture = fixture();
    let mut context = fixture.contexts[0].clone();
    let expected = context_root(&context, &fixture.lineages);
    context.lineage = "messages-other".to_owned();
    assert_ne!(context_root(&context, &fixture.lineages), expected);
    let mut context = fixture.contexts[0].clone();
    context.epoch = "7".to_owned();
    assert_ne!(context_root(&context, &fixture.lineages), expected);
}

#[test]
fn a_duplicated_actor_is_refused() {
    let leaf = ActorClockLeaf {
        actor: [7; 16],
        through_counter: 1,
        terminal_height: 1,
    };
    assert!(actor_clock_root(&[leaf, leaf]).is_err());
}

/// A checkpoint failure is closed and says which: a frame that runs past the bytes is reported
/// as that, not as a blank error.
#[test]
fn a_truncated_checkpoint_says_why_it_is_refused() {
    let error = merge::checkpoint::Checkpoint::decode(&[0, 0, 0, 9, 1])
        .expect_err("a frame longer than the bytes");
    assert_eq!(error.to_string(), "checkpoint frame runs past its end");
}
