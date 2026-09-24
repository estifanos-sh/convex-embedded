//! The downward-closed causal-context corpus, `protocol/merge/closure/cases.json`, run on the
//! device engine: delivered directly, and through a restart that replays what was placed.

use std::collections::HashMap;
use std::{fs, path::PathBuf};

use merge::checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope};
use merge::protocol::{CanonicalValue, Container, ContainerKind, Group};
use merge::{decode_group, encode_group, AuthoredOperation, Engine, GroupHeader};
use serde_json::Value;

fn actor(hex: &str) -> [u8; 16] {
    let mut out = [0; 16];
    for (at, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).expect("hex actor");
    }
    out
}

fn number(value: &Value) -> u64 {
    value.as_u64().expect("number")
}

fn group(spec: &Value) -> Group {
    let context: Vec<ActorClockLeaf> = spec["context"]
        .as_array()
        .expect("context")
        .iter()
        .map(|leaf| ActorClockLeaf {
            actor: actor(leaf["actor"].as_str().expect("actor")),
            through_counter: number(&leaf["counter"]),
            terminal_height: number(&leaf["height"]),
        })
        .collect();
    let epoch = spec["epoch"].as_u64().unwrap_or(0);
    let scope = CausalScope {
        lineage_key: [0; 32],
        epoch: spec["rootEpoch"].as_u64().unwrap_or(epoch),
    };
    let header = GroupHeader {
        actor: actor(spec["actor"].as_str().expect("actor")),
        counter: number(&spec["counter"]),
        epoch,
        context_root: context_digest(&scope, &actor_clock_root(&context).expect("clock")),
        context,
    };
    let operations = [AuthoredOperation::MapAssign {
        container: None,
        key: spec["name"].as_str().expect("name").to_owned(),
        value: CanonicalValue::Null,
    }];
    decode_group(&encode_group(&header, &operations).expect("encodes")).expect("decodes")
}

fn engine() -> Engine {
    Engine::new(
        "0",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Map,
        }],
    )
    .expect("engine")
}

#[test]
fn every_closure_case_places_exactly_the_certified_cuts() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge/closure/cases.json");
    let corpus: Value =
        serde_json::from_str(&fs::read_to_string(path).expect("corpus")).expect("json");
    for case in corpus["cases"].as_array().expect("cases") {
        let name = case["name"].as_str().expect("name");
        let groups: HashMap<&str, Group> = case["groups"]
            .as_array()
            .expect("groups")
            .iter()
            .map(|spec| (spec["name"].as_str().expect("name"), group(spec)))
            .collect();
        let mut engine = engine();
        let mut placed: Vec<&str> = Vec::new();
        for step in case["steps"].as_array().expect("steps") {
            if step["restart"].as_bool() == Some(true) {
                engine = self::engine();
                for each in &placed {
                    engine.deliver_trusted(&groups[each]).expect("replays");
                }
                continue;
            }
            let delivered = step["deliver"].as_str().expect("deliver");
            let group = &groups[delivered];
            engine.deliver(group).expect("delivers");
            if let Some(code) = step["refused"].as_str() {
                assert_eq!(
                    engine.refusal(&group.id).map(merge::Refusal::code),
                    Some(code),
                    "{name}: {delivered}"
                );
            }
            placed = groups
                .iter()
                .filter(|(_, group)| engine.applied(&group.id))
                .map(|(name, _)| *name)
                .collect();
            placed.sort_by_key(|name| {
                case["steps"]
                    .as_array()
                    .expect("steps")
                    .iter()
                    .position(|step| step["deliver"].as_str() == Some(name))
            });
            for (each, state) in step["states"].as_object().into_iter().flatten() {
                assert_eq!(
                    engine.applied(&groups[each.as_str()].id),
                    state == "placed",
                    "{name}: {each} after {delivered}"
                );
            }
        }
    }
}
