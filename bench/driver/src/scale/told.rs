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
        kept: counted(&store, REVISIONS)?,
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

/// The first of two stored files uploaded, a queued insert naming it, the walk then reading on to
/// the second: the row reported changed as its file's id moved, and the files no longer pending.
fn uploaded(dir: &Path, unread: Unread) -> Result<Told, String> {
    let (store, entropy) = store(dir, "uploaded")?;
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
        kept: counted(&store, REVISIONS)?,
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

const CASES: [Case; 17] = [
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
        uploaded,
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
