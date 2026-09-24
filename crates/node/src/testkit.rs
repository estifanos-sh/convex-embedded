//! Test-only exports: the protocol equivalence harness and the heap counters the browser memory
//! gates read. Built only with the `testkit` feature, which no shipped artifact enables, so no
//! shipped artifact carries the counting allocator or these exports; left out of the binding
//! contract.
#![expect(
    clippy::needless_pass_by_value,
    reason = "a #[napi] export receives each argument as an owned value converted from JS, and \
              an expect on the function itself goes unfulfilled in the code napi generates for it"
)]

use napi_derive::napi;

#[global_allocator]
static HEAP: ::testkit::Heap = ::testkit::Heap::new();

/// Every thread's heap counters since the artifact loaded; see `testkit::Usage`.
#[napi(object)]
pub struct HeapUsage {
    pub allocated: i64,
    pub blocks: i64,
    pub live: i64,
    pub peak: i64,
}

#[napi]
pub struct Heap;

#[napi]
impl Heap {
    #[napi]
    #[must_use]
    pub fn read() -> HeapUsage {
        let usage = HEAP.process();
        let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
        HeapUsage {
            allocated: count(usage.allocated),
            blocks: count(usage.blocks),
            live: usage.live,
            peak: count(usage.peak),
        }
    }
}

/// A semantic-corpus attempt through one device ingest path (`pull`, `checkpoint`, `hydrate`),
/// frames as hex, answered as the outcome JSON `storage::testkit::semantic_attempt` reports.
#[napi(js_name = "testkitSemanticAttempt")]
pub fn testkit_semantic_attempt(
    kind: String,
    path: String,
    accepted: Vec<String>,
    attempt: Vec<String>,
) -> napi::Result<String> {
    let decode = |frames: &[String]| {
        frames
            .iter()
            .map(|frame| merge::bytes::decode_hex(frame))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| napi::Error::from_reason("frames must be hex"))
    };
    Ok(
        storage::testkit::semantic_attempt(&kind, &path, &decode(&accepted)?, &decode(&attempt)?)
            .to_string(),
    )
}

/// Deliver frames (hex) in order to one Rust merge engine of `kind` at `epoch`, answered as JSON
/// `{ observed, verdicts }`: the engine's observation table, and per frame `applied`, `withheld`,
/// a refusal code, or `undecodable`.
#[napi(js_name = "testkitMergeApply")]
pub fn testkit_merge_apply(
    kind: String,
    epoch: String,
    frames: Vec<String>,
) -> napi::Result<String> {
    use merge::protocol::{Container, ContainerKind};
    let kind = match kind.as_str() {
        "text" => ContainerKind::Text,
        "count" => ContainerKind::Count,
        "set" => ContainerKind::Set,
        "doc" => ContainerKind::Map,
        _ => return Err(napi::Error::from_reason("unknown field kind")),
    };
    let mut engine = merge::Engine::new(
        &epoch,
        &[Container {
            id: String::new(),
            kind,
        }],
    )
    .map_err(|error| napi::Error::from_reason(error.to_string()))?;
    let mut ids = Vec::with_capacity(frames.len());
    for frame in &frames {
        let bytes = merge::bytes::decode_hex(frame)
            .map_err(|_| napi::Error::from_reason("frames must be hex"))?;
        match merge::decode_group(&bytes) {
            Ok(group) => {
                engine
                    .deliver(&group)
                    .map_err(|error| napi::Error::from_reason(error.to_string()))?;
                ids.push(Some(group.id));
            }
            Err(_) => ids.push(None),
        }
    }
    let verdicts: Vec<String> = ids
        .iter()
        .map(|id| match id {
            None => "undecodable".to_owned(),
            Some(id) => engine.refusal(id).map_or_else(
                || {
                    if engine.applied(id) {
                        "applied".to_owned()
                    } else {
                        "withheld".to_owned()
                    }
                },
                |refusal| refusal.to_string(),
            ),
        })
        .collect();
    Ok(serde_json::json!({ "observed": engine.observe(), "verdicts": verdicts }).to_string())
}

/// The root map is the only container these histories touch, so the author reads nothing.
struct RootOnly;

impl merge::AuthorSource for RootOnly {
    fn container_kind(&self, _: &str) -> Option<merge::protocol::ContainerKind> {
        None
    }
    fn scalars(&self, _: &str) -> Option<merge::AuthorText> {
        None
    }
    fn sequence(&self, _: &str) -> Option<merge::AuthorSequence> {
        None
    }
    fn tree(&self, _: &str) -> Option<merge::AuthorTree> {
        None
    }
}

/// Author a two-actor root-map history through `merge::Author` at epoch 0, answered as frames in
/// authored order (hex). Each step is `[author 0|1, sync, retract, key, value]`: a `sync` first
/// delivers every group the other author holds, and each author stands on everything it holds.
#[napi(js_name = "testkitMergeAuthorMap")]
pub fn testkit_merge_author_map(steps: String) -> napi::Result<Vec<String>> {
    use merge::protocol::{CanonicalValue, Container, ContainerKind, Group};
    let reason = |error: &dyn std::fmt::Debug| napi::Error::from_reason(format!("{error:?}"));
    let steps: Vec<(usize, bool, bool, String, u64)> =
        serde_json::from_str(&steps).map_err(|error| reason(&error))?;
    let field = || {
        merge::Engine::new(
            "0",
            &[Container {
                id: String::new(),
                kind: ContainerKind::Map,
            }],
        )
    };
    let mut engines = [
        field().map_err(|error| reason(&error))?,
        field().map_err(|error| reason(&error))?,
    ];
    let mut seen: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    let mut counters = [0u64; 2];
    let mut groups: Vec<Group> = Vec::with_capacity(steps.len());
    let mut frames = Vec::with_capacity(steps.len());
    let source: std::sync::Arc<dyn merge::AuthorSource> = std::sync::Arc::new(RootOnly);
    for (who, sync, retract, key, value) in steps {
        if who > 1 {
            return Err(napi::Error::from_reason("an author is 0 or 1"));
        }
        if sync {
            for index in seen[1 - who].clone() {
                if !seen[who].contains(&index) {
                    engines[who]
                        .deliver(&groups[index])
                        .map_err(|error| reason(&error))?;
                    seen[who].push(index);
                }
            }
        }
        let engine = &engines[who];
        let mut author = merge::Author::new(
            merge::GroupHeader {
                actor: [if who == 0 { 0xaa } else { 0x99 }; 16],
                counter: counters[who],
                epoch: 0,
                context_root: engine
                    .context_root()
                    .ok_or_else(|| napi::Error::from_reason("no context root"))?,
                context: engine.context_leaves().unwrap_or_default(),
            },
            ContainerKind::Map,
            source.clone(),
        )
        .map_err(|error| reason(&error))?;
        if retract {
            author.map_retract(None, key)
        } else {
            author.map_assign(
                None,
                key,
                CanonicalValue::Integer {
                    value: value.to_string(),
                },
            )
        }
        .map_err(|error| reason(&error))?;
        counters[who] += 1;
        let frame = author
            .finish()
            .map_err(|error| reason(&error))?
            .frame()
            .to_vec();
        let group = merge::decode_group(&frame).map_err(|error| reason(&error))?;
        engines[who]
            .deliver(&group)
            .map_err(|error| reason(&error))?;
        seen[who].push(groups.len());
        groups.push(group);
        frames.push(merge::bytes::hex(&frame));
    }
    Ok(frames)
}
