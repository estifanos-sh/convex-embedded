//! `bench-store twin cases`: histories a drawn seed once failed on, replayed by name, each a
//! replay JSON of the TypeScript oracle's (`twin replay`) that must pass.

use serde_json::Value as Json;

use super::history::History;
use super::model::Model;

/// A history by the name of what it once broke.
struct Case {
    name: &'static str,
    replay: &'static str,
}

/// docs/spec/fields/log.yaml, Unlanded: a device's unsent text record keyed on its seed, a
/// foreign start born from a moved value landed over it, then a crash; the seed's key of the
/// record's char names another char of the log, so the reopen holds the view only when the
/// realign wrote the record again on the log's keys.
const CASES: &[Case] = &[
    Case {
        name: "crash after a foreign start: an unsent delete",
        replay: r#"{"seed":174,"kind":"text","size":5,"devices":2,"steps":[{"t":"plain","pick":0.183,"at":0.0049},{"t":"write","d":0,"pick":0.7,"at":0.5547,"run":0.334},{"t":"sync","d":1},{"t":"write","d":1,"pick":0.53,"at":0.49,"run":0.334},{"t":"push","d":1},{"t":"sync","d":0},{"t":"crash","d":0}],"unstarted":true}"#,
    },
    Case {
        name: "crash after a foreign start: an unsent insert",
        replay: r#"{"seed":174,"kind":"text","size":5,"devices":2,"steps":[{"t":"plain","pick":0.183,"at":0.0049},{"t":"write","d":0,"pick":0.3,"at":0.5547,"run":0.334},{"t":"sync","d":1},{"t":"write","d":1,"pick":0.53,"at":0.49,"run":0.334},{"t":"push","d":1},{"t":"sync","d":0},{"t":"crash","d":0}],"unstarted":true}"#,
    },
];

/// Each case replayed, and whether every one passed.
pub(super) fn cases(model: &mut Model) -> bool {
    let mut passed = true;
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
            None => println!("cases: {}: pass", case.name),
        }
    }
    passed
}
