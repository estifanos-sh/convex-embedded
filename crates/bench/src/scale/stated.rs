//! `stated`: the bytes a pushed record costs on the wire, its session framing it or not: a framed
//! record states its author's chain through its frame (docs/spec/sync/peers.yaml, Chain), which
//! is all it adds, at `n` and `10n` records.

use std::collections::BTreeMap;
use std::path::Path;

use super::driver::{entered, prepare, queue, report, store, timestamp};
use crate::fixture::device::schema;

const PAGES: usize = 4;
const N: usize = 40;
const NONE: &str = r#"{"outcome":"none","readyThrough":0,"rows":[],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#;

/// The bytes of each record's first push entry, by counter, `n` records queued under a session
/// that frames them when `framed`.
fn pushed(dir: &Path, n: usize, framed: bool) -> Result<BTreeMap<u64, usize>, String> {
    let fail = |error: storage::StorageError| error.to_string();
    let (store, entropy) = store(dir, &format!("stated-{n}-{framed}"))?;
    prepare(&store, &schema()).map_err(fail)?;
    if framed {
        store.session().open(0).map_err(fail)?;
    }
    for record in 0..n {
        queue(&store, &format!("s{record}"), None).map_err(fail)?;
    }
    if framed {
        let seed = seal::Seed::take(vec![3; 32]).ok_or("a seed")?;
        for counter in 1..=n as u64 {
            store
                .session()
                .send(counter, None, &mut |bytes| seed.framed(bytes))
                .map_err(fail)?;
        }
    }
    let mut deployment = entered(store, entropy, PAGES)?;
    deployment.drain()?;
    let mut entries = BTreeMap::new();
    let mut seen = 0;
    let mut answered = 0;
    while entries.len() < n && seen < deployment.requests.len() + 1 {
        for request in deployment.requests.get(seen..).unwrap_or_default() {
            for record in request["records"].as_array().into_iter().flatten() {
                let counter = record["counter"].as_u64().unwrap_or(u64::MAX);
                entries
                    .entry(counter)
                    .or_insert_with(|| record.to_string().len());
            }
        }
        seen = deployment.requests.len();
        let at = deployment.version.1 + 1;
        for (request, carried) in std::mem::take(&mut deployment.pushes).into_iter().zip(
            deployment
                .carried
                .get(answered..)
                .unwrap_or_default()
                .to_vec(),
        ) {
            answered += 1;
            let answers = vec![NONE; carried].join(",");
            deployment.feed(&format!(
                r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{answers}],"room":8192}},"ts":"{}"}}"#,
                timestamp(at)
            ));
        }
        deployment.drain()?;
        if deployment.requests.len() == seen {
            break;
        }
    }
    Ok(entries)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a gate's byte counts stay far below 2^52"
)]
pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let mut per = Vec::new();
    for n in [N, 10 * N] {
        let plain = pushed(dir, n, false)?;
        let framed = pushed(dir, n, true)?;
        let bytes = |entries: &BTreeMap<u64, usize>| entries.values().sum::<usize>();
        let records = framed.len().max(1);
        println!(
            "stated: {n} queued, {} plain and {} framed records pushed, {} B and {} B: {:.2} B and {:.2} B a record",
            plain.len(),
            framed.len(),
            bytes(&plain),
            bytes(&framed),
            bytes(&plain) as f64 / plain.len().max(1) as f64,
            bytes(&framed) as f64 / records as f64,
        );
        let added: Vec<i64> = framed
            .iter()
            .filter_map(|(counter, size)| {
                plain.get(counter).map(|plain| {
                    i64::try_from(*size).unwrap_or(i64::MAX) - i64::try_from(*plain).unwrap_or(0)
                })
            })
            .collect();
        per.push((
            framed.len() == n && plain.len() == n,
            added.iter().copied().max().unwrap_or(i64::MAX),
            added.iter().copied().min().unwrap_or(i64::MIN),
        ));
    }
    let (small, large) = (per.first().copied(), per.get(1).copied());
    let (Some((small_all, small_most, small_least)), Some((large_all, large_most, large_least))) =
        (small, large)
    else {
        return Err("stated: no rows".to_owned());
    };
    Ok(report(
        "stated: the bytes a framed record's push entry adds to the unframed one's",
        "B a record, most",
        N,
        small_most,
        large_most,
        "= least, the chain's alone",
        small_all
            && large_all
            && small_most == small_least
            && large_most == large_least
            && small_most == large_most,
    ))
}
