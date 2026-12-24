//! `told`: turns whose store reads fail, one after another, once so that the driver runs its step
//! again and twice so that it ends: what each turn's store committed, its host is told
//! (docs/spec/storage/durability.md, Cached; docs/spec/storage/end.md, Failed;
//! docs/spec/principles.yaml, `NoLoss`).

use std::path::Path;
use std::sync::Arc;

use remote::{Command, Effect, Input, Operations, TickEvent};
use storage::EmbeddedStore;
use value::{Object, Value};

use super::driver::{
    Deployment, SIGNED_OUT, as_i64, carrying, entries_under, prepare, queue, report, response,
    store, tagged, tagging,
};
use super::tails;
use crate::fixture::device::{REVISIONS, schema};

/// The store read of a turn that fails, and how often; none fails past the turn's last.
#[derive(Clone, Copy)]
struct Unread {
    skip: u64,
    failures: u64,
}

impl Unread {
    fn arm(read: Option<Self>) -> Option<(u64, u64)> {
        std::mem::replace(
            &mut *storage::UNREAD
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            read.map(|read| (read.skip, read.failures)),
        )
    }

    /// `turn` run with this read failing, each step the driver owes run again after `again`:
    /// what came of the read.
    fn over(
        self,
        deployment: &mut Deployment,
        again: &dyn Fn(),
        turn: impl FnOnce(&mut Deployment),
    ) -> Ran {
        Self::arm(Some(self));
        turn(deployment);
        while deployment.driver.unread().is_some() {
            again();
            deployment.driver.resume(value::Time::ZERO);
        }
        Ran {
            reached: Self::arm(None).is_none(),
            ended: deployment.driver.ended(),
        }
    }
}

/// Whether a turn reached the failed read, and whether the driver ended in it.
struct Ran {
    reached: bool,
    ended: bool,
}

/// What a turn's host heard of what its store kept.
struct Told {
    heard: usize,
    kept: usize,
    ran: Ran,
}

/// The events of every tick the driver observed since its effects were last taken.
fn events(deployment: &mut Deployment) -> Vec<TickEvent> {
    deployment
        .driver
        .effects()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Tick(tick) => Some(tick.events),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The rows of `table` those events report changed, each once.
fn rows(events: &[TickEvent], table: &str) -> usize {
    events
        .iter()
        .filter_map(|event| match event {
            TickEvent::Row(row) if row.table == table => Some(row.id.as_str()),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

fn revisions(events: &[TickEvent]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, TickEvent::Revision(..)))
        .count()
}

fn counted(store: &EmbeddedStore, table: &str) -> Result<usize, String> {
    let count = store
        .doc()
        .count()
        .read(table)
        .map_err(|error| error.to_string())?;
    Ok(usize::try_from(count).unwrap_or(usize::MAX))
}

/// The refusals `store` keeps: its revisions but the notices beside them, one a refused place
/// (docs/spec/mutations/revisions.yaml, Refused).
fn refusals(store: &EmbeddedStore) -> Result<usize, String> {
    let (rows, _) = store
        .doc()
        .page()
        .read(&storage::ReadSpec {
            table: REVISIONS.to_owned(),
            index: None,
            bounds: None,
            order: storage::Order::Asc,
            page_size: None,
            resume_after_key: None,
        })
        .map_err(|error| error.to_string())?;
    let mut kept = 0;
    for row in rows.iter() {
        let row = Value::decode(row.bytes).map_err(|error| error.to_string())?;
        kept += usize::from(row.get("subject").and_then(Value::as_str) != Some("notice"));
    }
    Ok(kept)
}

fn relist(items: &str) -> Value {
    let mut tags = Object::new();
    tags.insert("tags", Value::Array(vec![Value::String(items.to_owned())]));
    Value::Object(tags)
}

const PULL: Command = Command::Pull {
    local_progress: false,
};

/// Which of the driver's resumes takes over the held record its store then refuses
/// (docs/spec/sync/reclaim.yaml, Rotate).
#[derive(Clone, Copy, Debug)]
enum Resumes {
    /// The held turn's, another push in flight and a page having granted the record's row.
    Turn,
    /// The push lane's, the deployment answering that the push's writer is taken.
    Push,
}

/// A held record refused as its writer resumes: the revisions kept of it.
fn refused(dir: &Path, unread: Unread, resumes: Resumes) -> Result<Told, String> {
    let relaxed = std::sync::atomic::Ordering::Relaxed;
    let (store, pages, row) = tagged(dir, &format!("refused-{resumes:?}"))?;
    match resumes {
        Resumes::Turn => super::driver::queue_tagged(&store, "q0"),
        Resumes::Push => tails::patched(&store, &row, &relist("m")),
    }
    .map_err(|error| error.to_string())?;
    let mut deployment = carrying(
        Arc::clone(&store),
        value::Entropy::new([5; 32]),
        1,
        Operations::default(),
    )?
    .holding(pages);
    deployment.drain()?;
    let request = *deployment.pushes.first().ok_or("the driver sent no push")?;
    if let Resumes::Turn = resumes {
        tails::patched(&store, &row, &relist("m")).map_err(|error| error.to_string())?;
        storage::UNTAKEN.store(true, relaxed);
        store
            .replica()
            .rotate(None)
            .map_err(|error| error.to_string())?;
        regranted(&store)?;
    }
    // A take-over the failed read rolled back is refused again.
    let refuse = || storage::REFUSE.store(true, relaxed);
    refuse();
    let ran = unread.over(&mut deployment, &refuse, |deployment| match resumes {
        Resumes::Turn => deployment.input(Input::Call {
            call: 3,
            command: PULL,
        }),
        Resumes::Push => deployment.feed(&response(
            request,
            r#"{"outcome":"taken","readyThrough":0}"#,
        )),
    });
    storage::REFUSE.store(false, relaxed);
    Ok(Told {
        heard: revisions(&events(&mut deployment)),
        kept: refusals(&store)?,
        ran,
    })
}

/// The page's row handed its field's capability, tagged `B`.
fn regranted(store: &EmbeddedStore) -> Result<(), String> {
    let caps = vec![("tags".to_owned(), "B".to_owned(), 1)];
    store
        .fields()
        .grants(&[("notes".to_owned(), super::store::convex_id(1), caps)])
        .map_err(|error| error.to_string())
}

/// A held field the device wrote with no capability held for its row, asked once the store holds
/// one (docs/spec/fields/feeds.yaml, Reasked): the follows asked under it.
fn granted(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, mut pages, row) = tagged(dir, "granted")?;
    for page in pages.values_mut() {
        page["changes"][0][0]["caps"] = serde_json::json!([]);
    }
    let place = ("notes".to_owned(), row.clone(), "tags".to_owned());
    let (cap, up_to) = store
        .fields()
        .grant(&place.0, &place.1, &place.2)
        .map_err(|error| error.to_string())?
        .ok_or("the page granted the field nothing")?;
    store
        .fields()
        .ungrant(&place, Some((&cap, up_to)))
        .map_err(|error| error.to_string())?;
    tails::patched(&store, &row, &relist("m")).map_err(|error| error.to_string())?;
    let mut deployment = carrying(
        Arc::clone(&store),
        value::Entropy::new([5; 32]),
        1,
        Operations::default(),
    )?
    .holding(pages);
    deployment.drain()?;
    let follows = |deployment: &Deployment| {
        deployment
            .held
            .values()
            .filter(|request| request["kind"] == "follow")
            .count()
    };
    if follows(&deployment) != 0 {
        return Err("the field was asked with no capability".to_owned());
    }
    regranted(&store)?;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.input(Input::Call {
            call: 3,
            command: PULL,
        });
    });
    deployment.drain()?;
    Ok(Told {
        heard: follows(&deployment),
        kept: 1,
        ran,
    })
}

/// A pushed insert applied: its settlement, told with its row, and the queue without it.
fn settled(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, entropy) = store(dir, "settled")?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    queue(&store, "q0", None).map_err(|error| error.to_string())?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 0, Operations::default())?;
    deployment.drain()?;
    let request = *deployment.pushes.first().ok_or("the driver sent no push")?;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.feed(&response(
            request,
            r#"{"outcome":"none","readyThrough":0,"effects":{"inserts":[["r0"]]}}"#,
        ));
    });
    let events = events(&mut deployment);
    let settlements = events
        .iter()
        .filter(|event| matches!(event, TickEvent::Settlement(_)))
        .count();
    let queued = store
        .remote()
        .pending()
        .read()
        .map_err(|error| error.to_string())?
        .mutations;
    Ok(Told {
        heard: settlements.min(rows(&events, "notes")),
        kept: 1 - queued,
        ran,
    })
}

/// What [`uploaded`] counts.
#[derive(Clone, Copy, Debug)]
enum Heard {
    /// The row reported changed as its file's id moved, and the files no longer pending.
    Told,
    /// The requests sent, one a file (docs/spec/sync/remote.yaml, Uploaded).
    Asked,
}

/// The first of two stored files uploaded, a queued insert naming it, the walk then reading on to
/// the second.
fn uploaded(dir: &Path, unread: Unread, heard: Heard) -> Result<Told, String> {
    let (store, entropy) = store(dir, &format!("uploaded-{heard:?}"))?;
    let id = |file| {
        value::Minted {
            table: "_storage",
            bits: [file; 16],
        }
        .text()
    };
    (|| {
        prepare(&store, &schema())?;
        store.identity().write(SIGNED_OUT, None, None)?;
        for file in 1..=2 {
            let stage = store.stage().open()?.stage;
            store.stage().append(stage, &[file; 8])?;
            store.file().write(
                stage,
                storage::FileStoreInput {
                    storage_id: id(file),
                    content_type: None,
                    sha256: None,
                    created_time: 1,
                    updated_time: 1,
                },
            )?;
        }
        let mut row = Object::new();
        row.insert("body", Value::String(id(1)));
        super::driver::inserting(&store, "q0", Some(&id(1)), row)
    })()
    .map_err(|error: storage::StorageError| error.to_string())?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 0, Operations::default())?;
    deployment.drain()?;
    tails::woken(&mut deployment, 9)?;
    let request = *deployment
        .pushes
        .first()
        .ok_or("the driver reserved no upload")?;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.feed(&format!(
            r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"storageId":"s1","url":"u"}}}}"#
        ));
    });
    if let Heard::Asked = heard {
        deployment.drain()?;
        tails::woken(&mut deployment, 10)?;
        return Ok(Told {
            heard: deployment
                .requests
                .iter()
                .filter(|request| request["kind"] == "upload")
                .count(),
            kept: 2,
            ran,
        });
    }
    let heard = rows(&events(&mut deployment), "notes");
    let pending = store
        .remote()
        .pending()
        .read()
        .map_err(|error| error.to_string())?
        .uploads;
    Ok(Told {
        heard,
        kept: 2 - pending,
        ran,
    })
}

/// Two pages' first answers in one transition, each returning a row whose table holds a
/// collaborative field: the rows reported changed, and those the store holds.
fn paged(dir: &Path, unread: Unread) -> Result<Told, String> {
    let mut deployment = entries_under(dir, "paged", 2, None, &tagging())?;
    deployment.withheld = true;
    for at in 0..2 {
        deployment.hold_page(
            at,
            &format!(
                r#"{{"changes":[[{{"table":"notes","rowId":"r{at}","fields":{{"body":"x","tags":["x"]}},"caps":[{{"field":"tags","tag":"A"}}]}}]],"files":[],"result":{{"page":[null],"isDone":true,"continueCursor":"c"}},"resultRows":[{{"path":"/page/0","table":"notes","rowId":"r{at}"}}],"resultHash":"h{at}","upTo":1}}"#
            ),
        );
    }
    deployment.drain()?;
    let updates: Vec<(u64, String)> = deployment
        .watching
        .iter()
        .map(|(query, _)| (*query, r#"{"pageId":"","changes":[]}"#.to_owned()))
        .collect();
    if updates.len() != 2 {
        return Err(format!("{} pages are open", updates.len()));
    }
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &updates);
    });
    Ok(Told {
        heard: rows(&events(&mut deployment), "notes"),
        kept: counted(&deployment.store, "notes")?,
        ran,
    })
}

/// A field the device wrote, its tail answered with nothing: the open its seed then asks for
/// (docs/spec/fields/log.yaml, Seeded).
fn seeded(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, entropy) = store(dir, "seeded")?;
    prepare(&store, &super::counter::schema()).map_err(|error| error.to_string())?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &tails::page(0, "A", "h"));
    deployment.drain()?;
    let row = deployment
        .rows
        .first()
        .cloned()
        .ok_or("the page changed no row")?;
    tails::patched(&store, &row, &tails::relisted()).map_err(|error| error.to_string())?;
    tails::woken(&mut deployment, 9)?;
    let updates = tails::answers(&deployment, &tails::unread);
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &updates);
    });
    deployment.drain()?;
    Ok(Told {
        heard: tails::opens(&deployment, "A"),
        kept: 1,
        ran,
    })
}

/// A co-member's write placed over another writer's the device holds not yet, that writer's then
/// brought by the field's tail: whether the row shows the co-member's
/// (docs/spec/sync/peers.yaml, Placed).
fn awaited(dir: &Path, unread: Unread) -> Result<Told, String> {
    let store = tails::settled(dir, "awaited", 1)?;
    let mut deployment = tails::held(Arc::clone(&store), 1, "A")?;
    let row = crate::fixture::minted("notes", 0);
    let under = tails::placed_over(&mut deployment, &row)?;
    tails::woken(&mut deployment, 9)?;
    let shows = || {
        let image = store.doc().image("notes", &row);
        image
            .map(|image| usize::from(format!("{image:?}").contains("\"m\"")))
            .map_err(|error| error.to_string())
    };
    if shows()? != 0 {
        return Err("the co-member's write shows before the one under it".to_owned());
    }
    let updates = tails::answers(&deployment, &|follow| tails::brings(follow, &under));
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &updates);
    });
    deployment.drain()?;
    Ok(Told {
        heard: shows()?,
        kept: 1,
        ran,
    })
}

/// A field nothing followed, written by the device: the tail reads its page then asks naming it
/// (docs/spec/fields/log.yaml, Followed).
fn written(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, entropy) = store(dir, "written")?;
    prepare(&store, &super::counter::schema()).map_err(|error| error.to_string())?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &tails::page(0, "A", "h"));
    deployment.drain()?;
    let row = deployment
        .rows
        .first()
        .cloned()
        .ok_or("the page changed no row")?;
    tails::patched(&store, &row, &tails::relisted()).map_err(|error| error.to_string())?;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.input(Input::Call {
            call: 3,
            command: Command::Pull {
                local_progress: true,
            },
        });
    });
    deployment.drain()?;
    let heard = deployment
        .held
        .values()
        .filter(|request| request["kind"] == "tail")
        .map(|request| request["follows"].as_array().map_or_default(Vec::len))
        .sum();
    Ok(Told {
        heard,
        kept: 1,
        ran,
    })
}

/// A query left with nothing waiting on its page: the page's watch let go of
/// (docs/spec/sync/pages.yaml, Closed).
fn left(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, entropy) = store(dir, "left")?;
    prepare(&store, &super::counter::schema()).map_err(|error| error.to_string())?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &tails::page(0, "A", "h"));
    deployment.drain()?;
    if deployment.watching.is_empty() {
        return Err("the page is not watched".to_owned());
    }
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.input(Input::Call {
            call: 31,
            command: Command::Scope(remote::RemoteScope {
                hold: Vec::new(),
                leave: vec![tails::entry(0)],
            }),
        });
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 32)?;
    Ok(Told {
        heard: usize::from(deployment.watching.is_empty()),
        kept: 1,
        ran,
    })
}

/// A query left, then subscribed again: its page watched again
/// (docs/spec/sync/pages.yaml, `CatchUp`).
fn returned(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, entropy) = store(dir, "returned")?;
    prepare(&store, &super::counter::schema()).map_err(|error| error.to_string())?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &tails::page(0, "A", "h"));
    deployment.drain()?;
    let scope = |hold, leave| Command::Scope(remote::RemoteScope { hold, leave });
    deployment.input(Input::Call {
        call: 31,
        command: scope(Vec::new(), vec![tails::entry(0)]),
    });
    tails::woken(&mut deployment, 32)?;
    if !deployment.watching.is_empty() {
        return Err("the page left is still watched".to_owned());
    }
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.input(Input::Call {
            call: 33,
            command: scope(vec![tails::entry(0)], Vec::new()),
        });
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: deployment.watching.len(),
        kept: 1,
        ran,
    })
}

/// A query left while a write of a row it lists waits on its field's log, and that log then
/// refused: the page's watch let go of (docs/spec/sync/pages.yaml, Closed).
fn lingered(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, entropy) = store(dir, "lingered")?;
    prepare(&store, &super::counter::schema()).map_err(|error| error.to_string())?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &tails::page(0, "A", "h"));
    deployment.drain()?;
    let row = deployment
        .rows
        .first()
        .cloned()
        .ok_or("the page changed no row")?;
    tails::patched(&store, &row, &tails::relisted()).map_err(|error| error.to_string())?;
    tails::woken(&mut deployment, 30)?;
    deployment.input(Input::Call {
        call: 31,
        command: Command::Scope(remote::RemoteScope {
            hold: Vec::new(),
            leave: vec![tails::entry(0)],
        }),
    });
    tails::woken(&mut deployment, 32)?;
    let updates = tails::answers(
        &deployment,
        &|follow| serde_json::json!({ "field": follow["field"], "refusal": "capabilityForeign" }),
    );
    if updates.is_empty() || deployment.watching.is_empty() {
        return Err("the page left did not wait for the write".to_owned());
    }
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &updates);
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 33)?;
    Ok(Told {
        heard: usize::from(deployment.watching.is_empty()),
        kept: 1,
        ran,
    })
}

/// A query left while a write of its first row waits, that write then refused, and its second row
/// written before the turn's failed step runs again: the page's watch kept for the second
/// (docs/spec/sync/pages.yaml, Closed).
fn overtaken(dir: &Path, unread: Unread) -> Result<Told, String> {
    let store = tails::settled(dir, "overtaken", 2)?;
    let mut schema = super::counter::schema();
    schema
        .tables
        .push(bench_trace::fixture::device::revisions());
    prepare(&store, &schema).map_err(|error| error.to_string())?;
    let mut deployment = tails::held(Arc::clone(&store), 1, "A")?;
    let write = |row| {
        tails::patched_as(
            &store,
            &format!("m{row}"),
            &crate::fixture::minted("notes", row),
            &tails::relisted(),
        )
        .map_err(|error| error.to_string())
    };
    write(0)?;
    tails::woken(&mut deployment, 30)?;
    deployment.input(Input::Call {
        call: 31,
        command: Command::Scope(remote::RemoteScope {
            hold: Vec::new(),
            leave: vec![tails::entry(0)],
        }),
    });
    tails::woken(&mut deployment, 32)?;
    let updates = tails::answers(&deployment, &tails::unread);
    let set = deployment.version.0;
    deployment.transition(set, &updates);
    deployment.drain()?;
    if deployment.watching.is_empty() {
        return Err("the page left did not wait for the write".to_owned());
    }
    let request = *deployment.pushes.last().ok_or("the driver sent no push")?;
    let between = std::cell::OnceCell::new();
    let ran = unread.over(
        &mut deployment,
        &|| {
            between.get_or_init(|| write(1));
        },
        |deployment| {
            deployment.feed(&response(
                request,
                r#"{"outcome":"rejected","readyThrough":0,"rows":[],"error":{"code":"EMBEDDED_REJECTED","reason":"no","data":"{}"}}"#,
            ));
        },
    );
    between.get_or_init(|| write(1)).clone()?;
    deployment.drain()?;
    tails::woken(&mut deployment, 33)?;
    Ok(Told {
        heard: deployment.watching.len(),
        kept: 1,
        ran,
    })
}

/// A query left with nothing waiting, its row then written: the page watched again until the write
/// settles (docs/spec/sync/pages.yaml, Closed).
fn rewritten(dir: &Path, unread: Unread) -> Result<Told, String> {
    let store = tails::settled(dir, "rewritten", 2)?;
    let mut deployment = tails::held(Arc::clone(&store), 1, "A")?;
    deployment.input(Input::Call {
        call: 31,
        command: Command::Scope(remote::RemoteScope {
            hold: Vec::new(),
            leave: vec![tails::entry(0)],
        }),
    });
    tails::woken(&mut deployment, 32)?;
    if !deployment.watching.is_empty() {
        return Err("the page left is still watched".to_owned());
    }
    tails::patched(
        &store,
        &crate::fixture::minted("notes", 1),
        &tails::relisted(),
    )
    .map_err(|error| error.to_string())?;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.input(Input::Call {
            call: 33,
            command: PULL,
        });
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: deployment.watching.len(),
        kept: 1,
        ran,
    })
}

/// Two fields' tails refused under the capability they named: the refusals reported, and the
/// capabilities the store dropped.
fn foreign(dir: &Path, unread: Unread) -> Result<Told, String> {
    let store = tails::settled(dir, "foreign", 2)?;
    let mut deployment = tails::held(Arc::clone(&store), 1, "A")?;
    let updates = tails::answers(
        &deployment,
        &|follow| serde_json::json!({ "field": follow["field"], "refusal": "capabilityForeign" }),
    );
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &updates);
    });
    let heard = events(&mut deployment)
        .iter()
        .filter(|event| {
            matches!(event, TickEvent::Diagnostic(cause)
                if cause.code.as_deref() == Some("EMBEDDED_INVALID_ARGUMENT"))
        })
        .count();
    let mut held = 0;
    for row in 0..2 {
        let row = crate::fixture::minted("notes", row);
        held += usize::from(
            store
                .fields()
                .grant("notes", &row, "items")
                .map_err(|error| error.to_string())?
                .is_some(),
        );
    }
    Ok(Told {
        heard,
        kept: 2 - held,
        ran,
    })
}

/// A page answered with a row more in the transition that refuses its fields' tails: the row
/// reported changed, and held (docs/spec/sync/pages.yaml, Watch).
fn joined(dir: &Path, unread: Unread) -> Result<Told, String> {
    let store = tails::settled(dir, "joined", 2)?;
    let mut deployment = tails::held(Arc::clone(&store), 1, "A")?;
    let before = counted(&store, "notes")?;
    let page = tails::page_of(0..3, 0, ("A", 1), "g", "x");
    deployment.hold_page(0, &page);
    let mut updates = tails::answers(
        &deployment,
        &|follow| serde_json::json!({ "field": follow["field"], "refusal": "capabilityForeign" }),
    );
    updates.push((tails::watched(&deployment, 0)?, page));
    drop(events(&mut deployment));
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &updates);
    });
    let joined = tails::hosted(2);
    let mut heard = events(&mut deployment);
    heard.retain(|event| matches!(event, TickEvent::Row(row) if row.id == joined));
    Ok(Told {
        heard: rows(&heard, "notes"),
        kept: counted(&store, "notes")? - before,
        ran,
    })
}

/// A co-member's row a verdict refused, asked of the log, which holds no such row: the row it
/// was shown in reported changed, and the ask settled (docs/spec/fields/log.yaml, Spent).
fn unlogged(dir: &Path, unread: Unread) -> Result<Told, String> {
    let store = tails::settled(dir, "unlogged", 1)?;
    let mut deployment = tails::held(Arc::clone(&store), 1, "A")?;
    let row = crate::fixture::minted("notes", 0);
    tails::placed(&mut deployment, &row, false)?;
    tails::placed(&mut deployment, &row, true)?;
    tails::woken(&mut deployment, 9)?;
    let asked = store
        .fields()
        .asking(2)
        .map_err(|error| error.to_string())?
        .len();
    let query = deployment
        .held
        .iter()
        .find(|(_, request)| request["kind"] == "unlogged")
        .map(|(query, _)| *query)
        .ok_or_else(|| format!("nothing asked the log, {asked} asks kept"))?;
    drop(events(&mut deployment));
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &[(query, r#"{"unlogged":[0]}"#.to_owned())]);
    });
    let heard = rows(&events(&mut deployment), "notes");
    Ok(Told {
        heard,
        kept: asked
            - store
                .fields()
                .asking(2)
                .map_err(|error| error.to_string())?
                .len(),
        ran,
    })
}

/// An identity read naming another epoch and a held record of this device it denies: the
/// revisions kept of it (docs/spec/sync/reset.md, Denied).
fn denied(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, pages, row) = tagged(dir, "denied")?;
    tails::patched(&store, &row, &relist("m")).map_err(|error| error.to_string())?;
    let mut deployment = carrying(
        Arc::clone(&store),
        value::Entropy::new([5; 32]),
        1,
        Operations::default(),
    )?
    .holding(pages);
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err("the driver sent no push".to_owned());
    }
    let identity = deployment.identity.ok_or("the session read no identity")?;
    let writer = value::Hex::encode(
        &store
            .replica()
            .own()
            .map_err(|error| error.to_string())?
            .writer()
            .0,
    );
    let field = storage::reference("notes", &super::store::convex_id(1), "tags");
    let answer = serde_json::json!({
        "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        "identityKey": "",
        "identity": null,
        "epoch": { "id": "e2", "first": false },
        "deployment": { "name": "d", "region": null, "class": "s" },
        "denied": [{ "field": field, "counter": 1, "code": "EMBEDDED_REJECTED", "writer": writer }],
    })
    .to_string();
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &[(identity, answer)]);
    });
    Ok(Told {
        heard: revisions(&events(&mut deployment)),
        kept: refusals(&store)?,
        ran,
    })
}

/// Two rows' tails refused under `A` after their pages handed both `B`: the fields asked under `B`
/// (docs/spec/fields/feeds.yaml, Unrevoked).
fn reasked(dir: &Path, unread: Unread, pages: usize) -> Result<Told, String> {
    let store = tails::settled(dir, &format!("reasked-{pages}"), 2 * pages)?;
    let mut deployment = tails::held(Arc::clone(&store), pages, "A")?;
    let mut updates = Vec::new();
    for at in 0..pages {
        let again = tails::page_of(2 * at..2 * at + 2, at, ("B", 2), "h", "x");
        deployment.hold_page(at, &again);
        updates.push((tails::watched(&deployment, at)?, again));
    }
    let set = deployment.version.0;
    deployment.transition(set, &updates);
    deployment.drain()?;
    let updates = tails::answers(
        &deployment,
        &|follow| serde_json::json!({ "field": follow["field"], "refusal": "capabilityForeign" }),
    );
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &updates);
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: tails::under(&deployment, "B"),
        kept: 2 * pages,
        ran,
    })
}

/// A watched page answered with a lone member under another row's id: the page read again
/// (docs/spec/sync/pages.yaml, Known).
fn rerun(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (mut deployment, set, update) = super::driver::forging(dir, "rerun")?;
    let before = deployment.answered.len();
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &[update]);
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: deployment.answered.len() - before,
        kept: 1,
        ran,
    })
}

/// A page opened again for an end its query moved to, then answered: the page it replaces dropped
/// (docs/spec/sync/remote.yaml, Opened).
fn repinned(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, entropy) = store(dir, "repinned")?;
    prepare(&store, &super::counter::schema()).map_err(|error| error.to_string())?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &tails::page(0, "A", "h"));
    deployment.drain()?;
    let held = || {
        let pages = store.remote().held().list();
        pages
            .map(|pages| pages.len())
            .map_err(|error| error.to_string())
    };
    if held()? != 1 {
        return Err("the store holds no page".to_owned());
    }
    deployment.withheld = true;
    let entry = remote::RemoteSubscription {
        cursor: None,
        end: Some(Box::new(Value::String("moved".to_owned()))),
        ..(*tails::entry(0)).clone()
    };
    deployment.input(Input::Call {
        call: 31,
        command: Command::Scope(remote::RemoteScope {
            hold: vec![Arc::new(entry)],
            leave: Vec::new(),
        }),
    });
    deployment.drain()?;
    let query = tails::watched(&deployment, 0)?;
    let set = deployment.version.0;
    let page = tails::page(0, "A", "h");
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &[(query, page)]);
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: held()?,
        kept: 1,
        ran,
    })
}

/// A row the deployment answered and may not show yet, a call waiting at its barrier behind it,
/// then shown: the row ended, which the call waits on (docs/spec/mutations/online.yaml, Barrier).
fn confirmed(dir: &Path, unread: Unread) -> Result<Told, String> {
    let store = tails::settled(dir, "confirmed", 1)?;
    let mut deployment = tails::held(Arc::clone(&store), 1, "A")?;
    let row = crate::fixture::minted("notes", 0);
    tails::patched(&store, &row, &tails::relisted()).map_err(|error| error.to_string())?;
    tails::woken(&mut deployment, 30)?;
    let request = *deployment.pushes.last().ok_or("the driver sent no push")?;
    deployment.feed(&response(
        request,
        r#"{"outcome":"merge","readyThrough":1,"rows":[],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#,
    ));
    deployment.drain()?;
    let owed = || {
        let rows = store.fields().unshown(2);
        rows.map(|rows| rows.len())
            .map_err(|error| error.to_string())
    };
    if owed()? != 1 {
        return Err(format!("the answered push owes {} rows", owed()?));
    }
    store.barrier().hold(Some(9));
    tails::woken(&mut deployment, 31)?;
    let query = deployment
        .held
        .iter()
        .find(|(_, request)| request["kind"] == "owed")
        .map(|(query, _)| *query)
        .ok_or("nothing asked which rows are owed")?;
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &[(query, r#"{"owed":[]}"#.to_owned())]);
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: 1 - owed()?,
        kept: 1,
        ran,
    })
}

/// A held record applied, its field's fold yet to hold it: the settlement the driver counts
/// pending (docs/spec/sync/status.yaml, Idle).
fn lagged(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, pages, row) = tagged(dir, "lagged")?;
    tails::patched(&store, &row, &relist("m")).map_err(|error| error.to_string())?;
    let mut deployment = carrying(
        Arc::clone(&store),
        value::Entropy::new([5; 32]),
        1,
        Operations::default(),
    )?
    .holding(pages);
    deployment.drain()?;
    let request = *deployment.pushes.first().ok_or("the driver sent no push")?;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.feed(&response(request, super::driver::NONE));
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: deployment
            .pending
            .as_ref()
            .map_or(0, |pending| pending.settlements),
        kept: 1,
        ran,
    })
}

/// A held record in flight, its field holding the page's text beside it.
fn flying(dir: &Path, name: &str) -> Result<(Deployment, u64), String> {
    let (store, pages, row) = tagged(dir, name)?;
    tails::patched(&store, &row, &relist("m")).map_err(|error| error.to_string())?;
    let mut deployment = carrying(
        store,
        value::Entropy::new([5; 32]),
        1,
        Operations::default(),
    )?
    .holding(pages);
    deployment.drain()?;
    let request = *deployment.pushes.first().ok_or("the driver sent no push")?;
    Ok((deployment, request))
}

/// The records every held field of `store` keeps.
fn recorded(store: &EmbeddedStore) -> Result<usize, String> {
    let kept = store.fields().held(&[], |holds| {
        Ok(holds
            .fields
            .values()
            .map(|field| field.recorded().count())
            .sum())
    });
    kept.map(|(kept, _)| kept)
        .map_err(|error| error.to_string())
}

/// A held record answered retracted, then the pages read past its commit: the record let go
/// (docs/spec/sync/pages.yaml, Applied).
fn retracted(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (mut deployment, _) = flying(dir, "retracted")?;
    let at = deployment.version.1 + 5;
    deployment.commit_at(
        r#"{"outcome":"none","readyThrough":0,"rows":[],"held":[[{"verdict":"replaced"}]],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#,
        at,
    );
    deployment.drain()?;
    let store = Arc::clone(&deployment.store);
    let before = recorded(&store)?;
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition_to(set, &[], at + 1);
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: before - recorded(&store)?,
        kept: 1,
        ran,
    })
}

/// A push the deployment answers reclaimed: the device's replica moved to a fresh writer
/// (docs/spec/sync/reclaim.yaml, Rotate).
fn reclaimed(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (mut deployment, request) = flying(dir, "reclaimed")?;
    let store = Arc::clone(&deployment.store);
    let before = store.replica_held();
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.feed(&response(
            request,
            r#"{"outcome":"reclaimed","readyThrough":1}"#,
        ));
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: usize::from(store.replica_held() != before),
        kept: 1,
        ran,
    })
}

/// A held record answered retracted at a commit the device has not read, the next one's push then
/// run under a moved key, then pages read short of that commit and past it: the retracted record
/// kept at the first and let go at the second (docs/spec/sync/pages.yaml, Applied).
fn early(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (mut deployment, _) = flying(dir, "early")?;
    let store = Arc::clone(&deployment.store);
    let row = deployment.rows.first().cloned();
    let row = row.unwrap_or_else(|| crate::fixture::minted("notes", 1));
    let at = deployment.version.1 + 5;
    deployment.commit_at(
        r#"{"outcome":"none","readyThrough":0,"rows":[],"held":[[{"verdict":"replaced"}]],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#,
        at,
    );
    deployment.drain()?;
    deployment.pushes.clear();
    tails::patched_as(&store, "m2", &row, &relist("n")).map_err(|error| error.to_string())?;
    tails::woken(&mut deployment, 33)?;
    let request = *deployment.pushes.last().ok_or("no second push")?;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.feed(&rolled(request, "embeddedRekey"));
    });
    deployment.drain()?;
    let before = recorded(&store)?;
    let set = deployment.version.0;
    deployment.transition_to(set, &[], at - 2);
    deployment.drain()?;
    let short = recorded(&store)?;
    deployment.transition_to(set, &[], at + 1);
    deployment.drain()?;
    let past = recorded(&store)?;
    Ok(Told {
        heard: usize::from(short == before) + usize::from(past < short),
        kept: 2,
        ran,
    })
}

/// A push's answer the deployment threw `thrown` in, its run rolled back.
fn rolled(request: u64, thrown: &str) -> String {
    format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"again","logLines":[],"errorData":{{"{thrown}":true}}}}"#
    )
}

/// A held record's push the deployment ran without reading what it needed, or under a key it had
/// moved: the pushes sent, the record's among them again (docs/spec/fields/log.yaml, Hold, Flipped).
fn resent(dir: &Path, unread: Unread, thrown: &str) -> Result<Told, String> {
    let (mut deployment, request) = flying(dir, thrown)?;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.feed(&rolled(request, thrown));
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: deployment.pushes.len(),
        kept: 2,
        ran,
    })
}

/// A held record queued behind a push that carries none, its field's fold answered as passing it and
/// one applied before it, and that push then answered: the fold's answer waits on, and is taken up
/// once the record's own push is answered, both records it folded let go
/// (docs/spec/sync/reclaim.yaml, Wait).
fn released(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (mut deployment, request) = flying(dir, "released")?;
    let store = Arc::clone(&deployment.store);
    let failed = |error: storage::StorageError| error.to_string();
    deployment.feed(&response(request, super::driver::NONE));
    deployment.drain()?;
    super::driver::queue_tagged(&store, "q0").map_err(failed)?;
    tails::woken(&mut deployment, 30)?;
    let request = *deployment.pushes.last().ok_or("no second push")?;
    let row = deployment.rows.first().cloned();
    let row = row.unwrap_or_else(|| crate::fixture::minted("notes", 1));
    tails::patched_as(&store, "m2", &row, &relist("n")).map_err(failed)?;
    tails::woken(&mut deployment, 31)?;
    let kept = store.fields().held(&[], |holds| {
        Ok(holds
            .fields
            .values()
            .find_map(|field| Some((field.origin()?, field.recorded().last()?.counter))))
    });
    let (kept, _) = kept.map_err(|error| error.to_string())?;
    let (digest, folded) = kept.ok_or("no held field keeps a record")?;
    let query = deployment
        .held
        .iter()
        .find(|(_, request)| request["kind"] == "follow")
        .map(|(query, _)| *query)
        .ok_or("nothing follows the field")?;
    let fold = serde_json::json!({
        "kind": "followed",
        "control": { "counter": 1, "nonce": "1" },
        "seed": format!("{digest:x}"),
        "row": { "digest": format!("{digest:x}") },
        "status": null,
        "folded": folded,
        "folds": [],
    });
    let answer = serde_json::json!({
        "follow": [[fold]],
        "cost": { "databaseQueries": 1, "documentsRead": 1, "bytesRead": 1 },
    });
    let set = deployment.version.0;
    deployment.transition(set, &[(query, answer.to_string())]);
    deployment.drain()?;
    let before = recorded(&store)?;
    if before == 0 {
        return Err("the fold's answer did not wait on the record's push".to_owned());
    }
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.feed(&response(request, super::driver::NONE));
    });
    deployment.drain()?;
    let waited = recorded(&store)? == before;
    let request = *deployment.pushes.last().ok_or("no third push")?;
    deployment.feed(&response(
        request,
        &super::driver::NONE.replace(r#""readyThrough":0"#, r#""readyThrough":2"#),
    ));
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: usize::from(waited) + (before - recorded(&store)?),
        kept: 3,
        ran,
    })
}

/// A device's own row answered as merged, its field's feed then reaching its bound with that row
/// shown and unbrought: a page listing the row read again (docs/spec/fields/log.yaml, Reread).
fn passed(dir: &Path, unread: Unread) -> Result<Told, String> {
    let store = tails::settled(dir, "passed", 1)?;
    let mut deployment = tails::held(Arc::clone(&store), 1, "A")?;
    let row = crate::fixture::minted("notes", 0);
    tails::patched(&store, &row, &tails::relisted()).map_err(|error| error.to_string())?;
    tails::woken(&mut deployment, 30)?;
    let request = *deployment.pushes.last().ok_or("the driver sent no push")?;
    deployment.feed(&response(
        request,
        r#"{"outcome":"merge","readyThrough":1,"rows":[],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#,
    ));
    deployment.drain()?;
    let watched = tails::watched(&deployment, 0)?;
    let updates = tails::answers(&deployment, &|follow| {
        let mut tail = tails::unread(follow);
        tail["shown"] = serde_json::json!(9);
        tail
    });
    let set = deployment.version.0;
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.transition(set, &updates);
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: usize::from(tails::watched(&deployment, 0)? != watched),
        kept: 1,
        ran,
    })
}

/// Two queries subscribed beside one held, the second with a cursor naming no row: the first's page
/// read and the second refused (docs/spec/sync/remote.yaml, Opened, Refusals).
fn opened(dir: &Path, unread: Unread) -> Result<Told, String> {
    const ORPHAN: &str = "notes:list:orphan";
    let (store, entropy) = store(dir, "opened")?;
    prepare(&store, &super::counter::schema()).map_err(|error| error.to_string())?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &tails::page(0, "A", "h"));
    deployment.hold_page(1, &tails::page(1, "A", "h"));
    deployment.drain()?;
    let (answered, refusals) = (deployment.answered.len(), deployment.refused.len());
    let orphan = remote::RemoteSubscription {
        result_cache_key: ORPHAN.into(),
        cursor: Some(Box::new(remote::RemoteCursor {
            path: "/cursor".to_owned(),
            boundary: Value::Null,
        })),
        ..(*tails::entry(1)).clone()
    };
    let ran = unread.over(&mut deployment, &|| (), |deployment| {
        deployment.input(Input::Call {
            call: 31,
            command: Command::Scope(remote::RemoteScope {
                hold: vec![tails::entry(1), Arc::new(orphan)],
                leave: Vec::new(),
            }),
        });
    });
    deployment.drain()?;
    tails::woken(&mut deployment, 34)?;
    Ok(Told {
        heard: usize::from(deployment.answered[answered..] == ["pg1"])
            + usize::from(deployment.refused[refusals..] == [ORPHAN]),
        kept: 2,
        ran,
    })
}

/// A turn, what its store keeps of it, and the times one read of it fails: twice, a read ends the
/// driver, whose next asks the deployment again for what only its wire answers.
type Case = (
    &'static str,
    (usize, &'static str),
    &'static [u64],
    fn(&Path, Unread) -> Result<Told, String>,
);

const CASES: [Case; 33] = [
    (
        "a fold's answer waiting on a record, a push before the record's answered",
        (3, "answers waiting and records then let go"),
        &[1],
        released,
    ),
    (
        "a field's feed past its bound, the device's own row shown and unbrought",
        (1, "pages read again"),
        &[1],
        passed,
    ),
    (
        "two queries subscribed, one with a cursor naming no row",
        (2, "pages read or refused"),
        &[1],
        opened,
    ),
    (
        "a row brought by a tail, a co-member's write waiting on it",
        (1, "co-member's writes"),
        &[1],
        awaited,
    ),
    (
        "a push answered reclaimed",
        (1, "fresh writers"),
        &[1],
        reclaimed,
    ),
    (
        "a held record's push run under a moved key, one before it retracted at a commit not yet read",
        (2, "reads that kept it, then let it go"),
        &[1],
        early,
    ),
    (
        "a held record retracted, its commit then read",
        (1, "records let go"),
        &[1],
        retracted,
    ),
    (
        "a held record's push run unread",
        (2, "pushes"),
        &[1],
        |dir, unread| resent(dir, unread, "embeddedUnread"),
    ),
    (
        "a held record's push run under a moved key",
        (2, "pushes"),
        &[1],
        |dir, unread| resent(dir, unread, "embeddedRekey"),
    ),
    ("a row owed, then shown", (1, "rows ended"), &[1], confirmed),
    (
        "a held record applied",
        (1, "settlements pending"),
        &[1],
        lagged,
    ),
    (
        "a file uploaded, another asked",
        (2, "requests"),
        &[1],
        |dir, unread| uploaded(dir, unread, Heard::Asked),
    ),
    (
        "two tails refused, their page having handed another capability",
        (2, "fields asked again"),
        &[1],
        |dir, unread| reasked(dir, unread, 1),
    ),
    (
        "four tails refused, their two pages having handed another capability",
        (4, "fields asked again"),
        &[1],
        |dir, unread| reasked(dir, unread, 2),
    ),
    ("a page to read again", (1, "reads"), &[1], rerun),
    ("a page replaced", (1, "pages held"), &[1], repinned),
    (
        "a held record refused as its writer resumes in the held turn",
        (1, "refusals"),
        &[1, 2],
        |dir, unread| refused(dir, unread, Resumes::Turn),
    ),
    (
        "a held record refused as its writer resumes in a push",
        (1, "refusals"),
        &[1, 2],
        |dir, unread| refused(dir, unread, Resumes::Push),
    ),
    ("a row's field granted anew", (1, "grants"), &[1], granted),
    ("a push applied", (1, "settlements"), &[1, 2], settled),
    (
        "a file uploaded, another to go",
        (1, "files"),
        &[1, 2],
        |dir, unread| uploaded(dir, unread, Heard::Told),
    ),
    ("two pages answered", (2, "rows"), &[1, 2], paged),
    (
        "a field's tail answered before its seed",
        (1, "opens"),
        &[1],
        seeded,
    ),
    (
        "a field nothing followed, written",
        (1, "tail reads"),
        &[1],
        written,
    ),
    ("a page left", (1, "watches let go"), &[1], left),
    (
        "a page left, then subscribed again",
        (1, "watches opened"),
        &[1],
        returned,
    ),
    (
        "a page left waiting on a write, its log refused",
        (1, "watches let go"),
        &[1],
        lingered,
    ),
    (
        "a page left waiting on a write, refused, another written before the step again",
        (1, "watches kept"),
        &[1],
        overtaken,
    ),
    (
        "a page left, its row then written",
        (1, "watches opened"),
        &[1],
        rewritten,
    ),
    ("two tails refused", (2, "refusals"), &[1, 2], foreign),
    (
        "a page answered as its tails are refused",
        (1, "rows"),
        &[1, 2],
        joined,
    ),
    (
        "a record the log never held",
        (1, "rows"),
        &[1, 2],
        unlogged,
    ),
    ("a record a reset denied", (1, "refusals"), &[1, 2], denied),
];

/// Every store read of each case's turn failed: the runs, the one with no failed read among them,
/// whose host heard another count than its store kept, or whose store, its step run whole, kept
/// another than the case's.
fn swept(dir: &Path, (turn, (keeps, what), failures, case): Case) -> Result<bool, String> {
    let clean = case(
        dir,
        Unread {
            skip: u64::MAX,
            failures: 1,
        },
    )?;
    let mut untold = Vec::new();
    if (clean.heard, clean.kept) != (keeps, keeps) {
        untold.push(format!("none failed: {} of {}", clean.heard, clean.kept));
    }
    let mut reads = 0;
    for &failures in failures {
        for skip in 0.. {
            let told = case(dir, Unread { skip, failures })?;
            if !told.ran.reached {
                break;
            }
            reads += 1;
            // Its step run again, the turn keeps all it keeps with no failed read, and ends only
            // where that turn does (docs/spec/storage/end.md, Failed).
            let once = failures == 1;
            if told.heard != told.kept
                || (once && (told.kept != keeps || told.ran.ended != clean.ran.ended))
            {
                untold.push(format!(
                    "{skip}x{failures}: {} of {}",
                    told.heard, told.kept
                ));
            }
        }
    }
    println!(
        "{turn}: {reads} reads, {what} kept and not told at [{}]",
        untold.join(", ")
    );
    Ok(report(
        &format!("{turn}, each store read failed"),
        &format!("{what} kept, not told"),
        1,
        as_i64(untold.len()),
        as_i64(untold.len()),
        "0",
        untold.is_empty() && reads > 0,
    ))
}

pub(super) fn told(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for case in CASES {
        held &= swept(dir, case).map_err(|error| format!("{}: {error}", case.0))?;
    }
    Ok(held)
}
