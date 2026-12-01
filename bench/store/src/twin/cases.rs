//! `bench-store twin cases`: histories a drawn seed once failed on, replayed by name, each a
//! replay JSON of the TypeScript oracle's (`twin replay`) that must pass.

use sequence::Kind;
use serde_json::Value as Json;
use storage::held::Containers;
use value::{Object, Value};

use super::Kind as Drawn;
use super::history::History;
use super::model::Model;

/// A history by the name of what it once broke, and the records its re-keys must refuse as
/// unpaired.
struct Case {
    name: &'static str,
    replay: &'static str,
    unpaired: u64,
}

/// docs/spec/fields/log.yaml, Unlanded: a device's unsent text record keyed on its seed, a
/// foreign start born from a moved value landed over it, then a crash; the seed's key of the
/// record's char names another char of the log, so the reopen holds the view only when the
/// realign wrote the record again on the log's keys. And a text record sent keyed on its seed of
/// a value a plain write moved, which the push runs at head with its ops dropped: its char leaves
/// the view with the record, which never landed it. And an insert placed right after a seed item
/// an outside write set after the field was born, which a foreign start's re-key pairs with no
/// item of the log: refused, never landed at the list's start.
const CASES: &[Case] = &[
    Case {
        name: "crash after a foreign start: an unsent delete",
        replay: r#"{"seed":174,"kind":"text","size":5,"devices":2,"steps":[{"t":"plain","pick":0.183,"at":0.0049},{"t":"write","d":0,"pick":0.7,"at":0.5547,"run":0.334},{"t":"sync","d":1},{"t":"write","d":1,"pick":0.53,"at":0.49,"run":0.334},{"t":"push","d":1},{"t":"sync","d":0},{"t":"crash","d":0}],"unstarted":true}"#,
        unpaired: 0,
    },
    Case {
        name: "crash after a foreign start: an unsent insert",
        replay: r#"{"seed":174,"kind":"text","size":5,"devices":2,"steps":[{"t":"plain","pick":0.183,"at":0.0049},{"t":"write","d":0,"pick":0.3,"at":0.5547,"run":0.334},{"t":"sync","d":1},{"t":"write","d":1,"pick":0.53,"at":0.49,"run":0.334},{"t":"push","d":1},{"t":"sync","d":0},{"t":"crash","d":0}],"unstarted":true}"#,
        unpaired: 0,
    },
    Case {
        name: "a text record sent keyed on a moved seed: its char leaves with it",
        replay: r#"{"seed":464,"kind":"text","size":0,"devices":1,"steps":[{"t":"move","pick":0.8774505059700459,"at":0.9729209018405527},{"t":"write","d":0,"pick":0.1971636270172894,"at":0.9549731062725186,"run":0.8121081034187227}],"unstarted":true}"#,
        unpaired: 0,
    },
    Case {
        name: "a foreign re-key: an insert after an item set since birth",
        replay: r#"{"seed":187,"kind":"list","size":5,"devices":3,"steps":[{"t":"plain","pick":0.8548137221951038,"at":0.9105159062892199},{"t":"write","d":2,"pick":0.19370662258006632,"at":0.32844063197262585,"run":0.6249528310727328},{"t":"hosted","pick":0.9331013443879783,"at":0.032359277131035924,"stale":4}],"unstarted":true}"#,
        unpaired: 1,
    },
    Case {
        name: "a foreign re-key: an insert after an item set since birth, before one deleted",
        replay: r#"{"seed":359,"kind":"list","size":5,"devices":2,"steps":[{"t":"move","pick":0.09786777663975954,"at":0.9076223634183407},{"t":"hosted","pick":0.6836250287014991,"at":0.3392483808565885,"stale":2},{"t":"plain","pick":0.9686852269805968,"at":0.2927029791753739},{"t":"write","d":1,"pick":0.3527887265663594,"at":0.4653170732781291,"run":0.28343788953498006},{"t":"sync","d":1}],"unstarted":true}"#,
        unpaired: 1,
    },
    // docs/spec/fields/log.yaml, Prepared: a device that never held the field appends offline on
    // its empty seed while another starts it, and its write lands beside the other's.
    Case {
        name: "base zero: an offline append on a field another device started",
        replay: r#"{"seed":1,"kind":"text","size":0,"devices":2,"steps":[{"t":"offline","d":1},{"t":"write","d":0,"pick":0.5,"at":0.5,"run":0},{"t":"push","d":0},{"t":"settle"},{"t":"write","d":1,"pick":0.5,"at":0.5,"run":0},{"t":"online","d":1},{"t":"push","d":1},{"t":"settle"},{"t":"sync","d":0},{"t":"sync","d":1}],"unstarted":true}"#,
        unpaired: 0,
    },
    // The release audit's `structured` seed 10: two devices offline across three settles, their
    // titles converging on the deployment's (docs/spec/fields/sequencer.yaml, Lag).
    Case {
        name: "structured seed 10: offline titles across three settles",
        replay: r#"{"seed":10,"kind":"text","size":0,"devices":3,"unstarted":true,"steps":[{"t":"write","d":2,"pick":0.2,"at":0.5,"run":0},{"t":"offline","d":0},{"t":"push","d":2,"stale":0},{"t":"settle"},{"t":"sync","d":1},{"t":"sync","d":2},{"t":"write","d":2,"pick":0,"at":0.4,"run":0},{"t":"push","d":2,"stale":0},{"t":"settle"},{"t":"sync","d":1},{"t":"sync","d":2},{"t":"write","d":0,"pick":0.2,"at":0.5,"run":0},{"t":"write","d":2,"pick":0.2,"at":0.3,"run":0},{"t":"push","d":2,"stale":0},{"t":"settle"},{"t":"sync","d":1},{"t":"sync","d":2},{"t":"write","d":0,"pick":0.4,"at":0.99,"run":0},{"t":"offline","d":2},{"t":"write","d":1,"pick":0.2,"at":0.6,"run":0},{"t":"push","d":1,"stale":0},{"t":"settle"},{"t":"sync","d":1},{"t":"online","d":0},{"t":"push","d":0,"stale":0},{"t":"settle"},{"t":"sync","d":0},{"t":"sync","d":1},{"t":"online","d":2},{"t":"push","d":2,"stale":0},{"t":"settle"},{"t":"sync","d":2}]}"#,
        unpaired: 0,
    },
    // docs/spec/fields/merge.yaml, Born: a list, a tree and an object whose rows a plain write
    // filled with items naming `_id`s, every fourth naming none, then a device's edit; the first
    // state keeps every `_id`, its adoption minting past the indices they name.
    Case {
        name: "a seed naming _ids: a list edited",
        replay: r#"{"seed":1,"kind":"list","size":5,"devices":2,"named":true,"unstarted":true,"steps":[{"t":"write","d":0,"pick":0.3,"at":0.5,"run":0},{"t":"push","d":0,"stale":0},{"t":"settle"},{"t":"sync","d":0},{"t":"sync","d":1},{"t":"write","d":1,"pick":0.9,"at":0.2,"run":0},{"t":"push","d":1,"stale":0},{"t":"settle"},{"t":"sync","d":0}]}"#,
        unpaired: 0,
    },
    Case {
        name: "a seed naming _ids: a tree edited",
        replay: r#"{"seed":1,"kind":"tree","size":5,"devices":2,"named":true,"unstarted":true,"steps":[{"t":"write","d":0,"pick":0.3,"at":0.5,"run":0},{"t":"push","d":0,"stale":0},{"t":"settle"},{"t":"sync","d":0},{"t":"sync","d":1},{"t":"write","d":1,"pick":0.9,"at":0.2,"run":0},{"t":"push","d":1,"stale":0},{"t":"settle"},{"t":"sync","d":0}]}"#,
        unpaired: 0,
    },
    Case {
        name: "a seed naming _ids: an object's list edited",
        replay: r#"{"seed":1,"kind":"object","size":5,"devices":2,"named":true,"unstarted":true,"steps":[{"t":"write","d":0,"pick":0.3,"at":0.5,"run":0},{"t":"push","d":0,"stale":0},{"t":"settle"},{"t":"sync","d":0},{"t":"sync","d":1},{"t":"write","d":1,"pick":0.9,"at":0.2,"run":0},{"t":"push","d":1,"stale":0},{"t":"settle"},{"t":"sync","d":0}]}"#,
        unpaired: 0,
    },
];

/// A list's items, each a map naming the `_id` given.
fn named(ids: &[&str]) -> Value {
    Value::Array(
        ids.iter()
            .map(|id| {
                let mut item = Object::with_capacity(1);
                item.insert("_id", Value::String((*id).to_owned()));
                Value::Object(item)
            })
            .collect(),
    )
}

/// docs/spec/fields/merge.yaml, Born: a first state of a row whose items name `_id`s under
/// indices the dictionary gives keeps them, and one naming an index at or past 2^31, where a
/// device holds its session's members (`crates/storage/src/held/session.rs`), is refused as the
/// value's form and held Raw. A drawn history holds no Raw field, so this one is hand built.
fn member() -> bool {
    let list = Kind::List(Box::new(Kind::Map(Vec::new())));
    let mut passed = true;
    for (name, ids, raw) in [
        (
            "a seed naming _ids under the dictionary: kept",
            &["d0.4", "d2.1"][..],
            false,
        ),
        (
            "a seed naming an _id at 2^31: Raw",
            &["d0.4", "d2147483648.0"][..],
            true,
        ),
        (
            "a seed naming an _id past 2^31: Raw",
            &["d4294967295.3"][..],
            true,
        ),
        (
            "a seed naming an _id at 2^31 - 1, its adoption at 2^31: Raw",
            &["d0.4", "d2147483647.0"][..],
            true,
        ),
        (
            "a seed naming an _id past 2^53 - 1: Raw",
            &["d0.4", "d3.9007199254740993"][..],
            true,
        ),
    ] {
        match Containers::seed(list.clone(), &named(ids), "f") {
            Ok(seeded) if seeded.raw.is_some() == raw => println!("cases: {name}: pass"),
            Ok(seeded) => {
                passed = false;
                println!(
                    "cases: {name}: held {}",
                    if seeded.raw.is_some() { "Raw" } else { "kept" }
                );
            }
            Err(error) => {
                passed = false;
                println!("cases: {name}: {error}");
            }
        }
    }
    passed
}

/// `twin reborn`: `Containers::reborn` for each container kind, seeded with and without `_id`s: the
/// first record flies, its push holding the field bare under the index the deployment's judge gives
/// a writer the field has not indexed, the rest (a later one writing onto an item an earlier one
/// inserted) wait keyed on the head while the bare push's answer lands; each again with the device
/// a member of a peer session, its unindexed writer held under its member index
/// (docs/spec/sync/peers.yaml, Placed), and from an empty seed, whose pusher the judge gives index 1. A drawn history holds no bare push, so these are hand built
/// (`twin/drain.rs`, `reborn`).
const REBORN: [(Drawn, &[(f64, f64)]); 4] = [
    (
        Drawn::List,
        &[(0.1, 1.0), (0.1, 0.99), (0.9, 0.7), (0.6, 0.0), (0.1, 0.5)],
    ),
    (
        Drawn::Tree,
        &[(0.5, 0.99), (0.5, 0.99), (0.9, 0.99), (0.1, 0.0)],
    ),
    (Drawn::Map, &[(0.1, 0.99), (0.9, 0.99), (0.1, 0.0)]),
    (
        Drawn::Object,
        &[
            (1.1 / 6.0, 0.99),
            (2.5 / 6.0, 0.99),
            (1.9 / 6.0, 0.99),
            (0.1 / 6.0, 0.5),
            (4.1 / 6.0, 0.0),
            (3.1 / 6.0, 0.99),
        ],
    ),
];

pub(super) fn reborn() -> bool {
    let mut passed = true;
    for (named, draw, name) in [
        (false, (0.6, 0.99), "a drop"),
        (true, (0.6, 0.99), "a drop"),
        (true, (0.9, 0.99), "a set"),
    ] {
        let name = format!(
            "{name} another member placed of an item a bare push inserted, seed {}",
            if named { "named" } else { "unnamed" }
        );
        match super::drain::placed(named, draw) {
            Ok(line) => println!("cases: {name}: {line}: pass"),
            Err(error) => {
                passed = false;
                println!("cases: {name}: {error}");
            }
        }
    }
    for (kind, writes) in REBORN {
        for (size, named, session) in [
            (3, false, None),
            (3, true, None),
            (3, false, Some(0)),
            (3, true, Some(1)),
            (0, false, None),
        ] {
            let name = format!(
                "a {} re-keyed onto a bare answer, seed {}{}",
                kind.name(),
                match (size, named) {
                    (0, _) => "empty",
                    (_, true) => "named",
                    (_, false) => "unnamed",
                },
                session.map_or(String::new(), |place| format!(
                    ", in a session at place {place}"
                ))
            );
            match super::drain::reborn(kind, (size, named), writes, session) {
                Ok(line) => println!("cases: {name}: {line}: pass"),
                Err(error) => {
                    passed = false;
                    println!("cases: {name}: {error}");
                }
            }
        }
    }
    passed
}

/// Each case replayed, and whether every one passed.
pub(super) fn cases(model: &mut Model) -> bool {
    let mut passed = member();
    match super::drain::bare() {
        Ok(line) => println!("cases: a text record written while a bare push flew: {line}: pass"),
        Err(error) => {
            passed = false;
            println!("cases: a text record written while a bare push flew: {error}");
        }
    }
    for case in CASES {
        let Some(history) = serde_json::from_str::<Json>(case.replay)
            .ok()
            .and_then(|json| History::decode(&json))
        else {
            println!("cases: {}: not a history", case.name);
            passed = false;
            continue;
        };
        let (ran, _) = super::ran(&history, model, false);
        match &ran.failure {
            Some(failure) => {
                passed = false;
                println!(
                    "cases: {}: {} at step {}: {}",
                    case.name, failure.check, failure.step, failure.message
                );
            }
            None if ran.aligned.unpaired != case.unpaired => {
                passed = false;
                println!(
                    "cases: {}: {} records refused unpaired, not {}",
                    case.name, ran.aligned.unpaired, case.unpaired
                );
            }
            None => println!("cases: {}: pass", case.name),
        }
    }
    passed
}
