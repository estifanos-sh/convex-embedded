//! Test-only exports: the protocol equivalence harness and the heap counters the browser memory
//! gates read. Built only with the `testkit` feature, which no shipped artifact enables, so no
//! shipped artifact carries the counting allocator or these exports; left out of the binding
//! contract.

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
