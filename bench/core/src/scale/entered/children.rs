//! E14: a held parent splits while its device is reading (docs/spec/storage/end.md, Failed).

use std::path::Path;
use std::sync::atomic::Ordering;

use super::{
    CoreEffect, Deployment, Driven, EmbeddedStore, User, client, id, now, source, start, window,
};

pub(super) fn halves() -> String {
    let pages = [1, 2].map(|at| {
        let row = id(at);
        serde_json::json!({ "members": [[{"table":"watch", "rowId":row}]], "changes": [], "files": [],
            "result": [null], "resultRows": [{"path":"/0", "table":"watch", "rowId":row}], "resultHash": format!("child{at}") })
    });
    serde_json::json!({"pages": pages, "spans":[{"at":1},{"at":2}]}).to_string()
}

struct Split {
    transactions: u64,
    parts: Vec<String>,
    stale: u32,
    taken: bool,
    stood: bool,
}

fn split(pack: &str, path: &Path, skip: Option<u64>) -> Result<Split, String> {
    let (mut driven, root) = Driven::prepared(pack, None, path, true, &|store| {
        store.identity().write(&User::A.partition(), None, None)
    })?;
    let provider = client(&mut driven, &root)?;
    let mut deployment = Deployment::new(User::A);
    let mut inputs = vec![source(&mut driven, provider)];
    inputs.extend(start(&mut driven, &root)?);
    inputs.push(window(1, provider));
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    deployment.pages = super::Pages::Halves;
    for (query, request) in &deployment.queries {
        match request["kind"].as_str() {
            Some("open") => {
                let mut page: serde_json::Value =
                    serde_json::from_str(&deployment.page(User::A)).map_err(|e| e.to_string())?;
                page["spans"][0]["moved"] = true.into();
                deployment
                    .updates
                    .push(Deployment::update(*query, &page.to_string()));
            }
            Some("rows") => deployment
                .updates
                .push(Deployment::update(*query, r#"{"split":true}"#)),
            _ => {}
        }
    }
    driven.heard = Some(Vec::new());
    let arm = |at| {
        std::mem::replace(
            &mut *storage::UNREAD
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            at,
        )
    };
    let before = storage::TRANSACTIONS.load(Ordering::Relaxed);
    arm(skip.map(|at| (at, 1)));
    let stood = deployment.settle(&mut driven).is_ok();
    let taken = arm(None).is_none();
    let transactions = storage::TRANSACTIONS.load(Ordering::Relaxed) - before;
    let stale = driven
        .heard
        .iter()
        .flatten()
        .filter_map(|effect| match effect {
            CoreEffect::Tick { tick } => Some(tick.stale),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    let ended = driven
        .heard
        .iter()
        .flatten()
        .any(|effect| matches!(effect, CoreEffect::Ended { .. }));
    drop(driven);
    let db = path.join("device.db").to_string_lossy().into_owned();
    let store = EmbeddedStore::open(
        &db,
        "",
        super::super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        now(1),
    )
    .map_err(|e| e.to_string())?;
    let mut parts: Vec<_> = store
        .remote()
        .held()
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|page| page.part)
        .collect();
    parts.sort();
    Ok(Split {
        transactions,
        parts,
        stale,
        taken,
        stood: stood && !ended,
    })
}

pub(super) fn sweep(pack: &str, dir: &Path) -> Result<bool, String> {
    let path = dir.join("children");
    let clean = split(pack, &path, None)?;
    if clean.parts != ["child1", "child2"] || clean.stale != 0 || !clean.stood {
        return Err(format!(
            "the unfaulted split held {:?}, stale {}, stood {}",
            clean.parts, clean.stale, clean.stood
        ));
    }
    let (mut missing, mut stale, mut untaken, mut ended) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut bad = 0;
    for skip in 0..clean.transactions {
        let one = split(pack, &path, Some(skip))?;
        bad += u64::from(one.parts != clean.parts || one.stale != 0 || !one.taken || !one.stood);
        if one.parts != clean.parts {
            missing.push(skip);
        }
        if one.stale != 0 {
            stale.push(skip);
        }
        if !one.taken {
            untaken.push(skip);
        }
        if !one.stood {
            ended.push(skip);
        }
    }
    println!(
        "{}",
        super::super::gate(
            "E14",
            "both child pages land, each transaction failed once",
            "devices missing a child or losing its ask",
            (clean.transactions, clean.transactions),
            (bad, bad),
            &format!(
                "= 0; missing at {missing:?}, stale at {stale:?}, untaken at {untaken:?}, ended at {ended:?}"
            ),
            bad == 0
        )
    );
    Ok(bad == 0)
}
