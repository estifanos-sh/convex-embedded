//! `launch`: a relaunched driver's open to a connected socket costs what it touches, never
//! every field its store holds (docs/spec/fields/feeds.yaml, Durable), nor an attempt for each
//! page the last session wrote (docs/spec/sync/pages.yaml, Attempt).

use std::path::Path;
use std::sync::Arc;

use storage::{EmbeddedStore, RemoteHeldPage, RemotePageReceipt, RemotePageWrite, Value};
use value::Object;

use super::driver::{disclosing, listed, prepare, report, scoped, store};
use crate::HEAP;
use crate::fixture::device::schema;

fn page(store: &EmbeddedStore, n: usize) -> Result<(), storage::StorageError> {
    held(store, "page:s", &"0".repeat(64), n)
}

fn held(
    store: &EmbeddedStore,
    subscription: &str,
    page_id: &str,
    n: usize,
) -> Result<(), storage::StorageError> {
    let record = RemoteHeldPage {
        subscription: subscription.to_owned(),
        scope: listed().key(),
        function: "notes:list".to_owned(),
        args: Value::Object(Object::new()),
        position: String::new(),
        answered: false,
        cursor: None,
        last: None,
        result_key: "notes:list".to_owned(),
        prints: Vec::new().into(),
        part: None,
        owed: false,
        seam: Some(Value::Object(Object::new())),
        closing: false,
    };
    let holdings = (0..=n).map(super::store::held_row).collect::<Vec<_>>();
    let page = RemotePageWrite {
        withheld: Vec::new(),
        subscription: subscription.to_owned(),
        members: storage::Membership::Whole(
            holdings
                .iter()
                .map(|holding| holding.member.clone())
                .collect(),
        ),
        projections: holdings.iter().map(disclosing).collect(),
        holdings,
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
    };
    let receipt = RemotePageReceipt {
        page_id: page_id.to_owned(),
    };
    let mut units = vec![storage::RemoteHeldUnit {
        pages: vec![storage::RemoteHeldWrite {
            page,
            receipt,
            record,
        }],
        written: None,
    }];
    store.remote().held().write(&mut units)?;
    match units.pop().and_then(|unit| unit.written) {
        Some(storage::HeldWritten::Landed(_)) => Ok(()),
        Some(storage::HeldWritten::Stale | storage::HeldWritten::Refused { .. }) | None => Err(
            storage::StorageError::Invariant("the store took nothing of a held page".to_owned()),
        ),
    }
}

fn launched(dir: &Path, n: usize) -> Result<(u64, u64), String> {
    let (store, entropy) = store(dir, &format!("launch-{n}"))?;
    (|| {
        prepare(&store, &schema())?;
        page(&store, n)
    })()
    .map_err(|error| error.to_string())?;
    let (usage, linked) = HEAP.measure(|| scoped(Arc::clone(&store), entropy, vec![listed()]));
    linked?;
    Ok((usage.blocks, usage.allocated))
}

/// The page attempts a reopen finds after `n` pages were each written twice.
fn attempts(dir: &Path, n: usize) -> Result<i64, String> {
    let (store, _) = store(dir, &format!("attempts-{n}"))?;
    (|| {
        prepare(&store, &schema())?;
        for at in 0..n {
            let subscription = format!("page:{at}");
            let page_id = format!("{at:064}");
            held(&store, &subscription, &page_id, 0)?;
            held(&store, &subscription, &page_id, 0)?;
        }
        let mut left = 0;
        let mut after = String::new();
        while let Some(attempt) = store.remote().page().attempt().list(&after, 1)?.pop() {
            after = attempt.subscription;
            left += 1;
        }
        Ok(left)
    })()
    .map_err(|error: storage::StorageError| error.to_string())
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 1_000;
    let ((blocks, bytes), (blocks_m, bytes_m)) = (launched(dir, n)?, launched(dir, 10 * n)?);
    let mut held = report(
        "launch: open to connected",
        "allocations",
        n,
        i64::try_from(blocks).unwrap_or(i64::MAX),
        i64::try_from(blocks_m).unwrap_or(i64::MAX),
        "<= 2x",
        blocks_m <= 2 * blocks.max(1),
    );
    held &= report(
        "launch: open to connected",
        "allocated bytes",
        n,
        i64::try_from(bytes).unwrap_or(i64::MAX),
        i64::try_from(bytes_m).unwrap_or(i64::MAX),
        "<= 2x",
        bytes_m <= 2 * bytes.max(1),
    );
    let (left, left_m) = (attempts(dir, n)?, attempts(dir, 10 * n)?);
    held &= report(
        "launch: page attempts a reopen resolves",
        "attempts",
        n,
        left,
        left_m,
        "== 0",
        left == 0 && left_m == 0,
    );
    Ok(held)
}
