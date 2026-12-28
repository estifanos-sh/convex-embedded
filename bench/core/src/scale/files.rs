//! `files <bench pack> <dir>`: the `files` gate (docs/spec/files/storage.yaml, Delete, Local). A
//! device's action or mutation deletes a file, and returns or throws after: its URL asked later and
//! the watch of its document answer `null` where the delete applied, and the file is left where it
//! did not. A file a local function stores or is posted is the device's alone, through an emptying
//! of the store. A replicated mutation's delete of a local table's row is refused and so is its
//! revision of one (docs/spec/runtime/dispatch.yaml, Reached), and a component's delete past the
//! bytes its call may read is refused (docs/spec/runtime/dispatch.yaml, Metered). A stale query
//! reads none of its mutation's staged files and jobs (docs/spec/runtime/meta.yaml, Stale), and a
//! page's rows count in the totals a query and its nested calls are held to
//! (docs/spec/runtime/limits/transactions.yaml, Query). A write a transaction limit refuses lands
//! nothing, caught or not (docs/spec/runtime/limits/transactions.yaml, Predicted). A system table
//! is paged and collected, in a query and over a mutation's staged jobs, files, cancels and
//! deletes; a walk left open reads what stood at its first read, a table Convex does not have reads
//! empty, and a mutation renders each job it pages once (docs/spec/runtime/dispatch.yaml, Systems).
//! One `gate` line a case.

use binding::{CallKind, CoreAnswer, CoreInput};
use std::cell::RefCell;
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use value::{Object, Value};

use super::device::{Driven, entropy, now, request};
use super::driver::SIGNED_OUT;

type Function = (CallKind, &'static str);

const STORE: Function = (CallKind::Action, "local/files:fileStore");
const KEEP: Function = (CallKind::Mutation, "local/files:fileKept");
const MINT: Function = (CallKind::Mutation, "local/files:fileUploadUrl");
const URL: Function = (CallKind::Action, "local/files:fileUrl");
const SEEN: Function = (CallKind::Query, "local/files:fileSeen");
const DROP: Function = (CallKind::Action, "local/files:fileDrop");
const DISCARD: Function = (CallKind::Mutation, "local/files:fileDiscard");
const SHARE: Function = (CallKind::Mutation, "attachments:store");
const MINT_SHARED: Function = (CallKind::Mutation, "vaults:generateUploadUrl");
const ATTACH: Function = (CallKind::Mutation, "attachments:attach");
const LINK: Function = (CallKind::Query, "attachments:link");
const ROW: Function = (CallKind::Mutation, "local/shapes:insert");
const POINT: Function = (CallKind::Query, "local/shapes:point");
const DROPPED: Function = (CallKind::Mutation, "mistakes:dropped");
const JOB: Function = (CallKind::Query, "mistakes:job");
const KEPT: Function = (CallKind::Mutation, "history:local");
const NOTE: Function = (CallKind::Mutation, "notes:create");
const SET: Function = (CallKind::Mutation, "notes:set");
const SAVE: Function = (CallKind::Mutation, "history:save");
const REMOVE: Function = (CallKind::Mutation, "history:remove");
const REVISIONS: Function = (CallKind::Query, "history:list");
const PAGED_REVISIONS: Function = (CallKind::Query, "history:handed");
const RESTAGE: Function = (CallKind::Mutation, "attachments:restaged");
const BULK: Function = (CallKind::Mutation, "reads:bulk");
const BUMP: Function = (CallKind::Mutation, "reads:bump");
const TOTALS: Function = (CallKind::Query, "reads:totals");
const HANDED: Function = (CallKind::Query, "reads:handed");
const SEED_CARD: Function = (CallKind::Mutation, "cards:seed");
const TAG_CARD: Function = (CallKind::Mutation, "cards:tag");
const CARD: Function = (CallKind::Query, "cards:one");
const NARROWED: Function = (CallKind::Mutation, "cards:narrowed");
const NEARLY: Function = (CallKind::Mutation, "cards:nearly");
const PADS: Function = (CallKind::Query, "cards:pads");
const PAGE: Function = (CallKind::Query, "local/files:systemPage");
const ROWS: Function = (CallKind::Query, "local/files:systemRows");
const FROM: Function = (CallKind::Query, "local/files:systemFrom");
const STAGED: Function = (CallKind::Mutation, "local/files:systemStaged");
const MANY: Function = (CallKind::Mutation, "local/files:systemMany");
const OPEN: Function = (CallKind::Mutation, "local/files:systemOpen");
const UNKNOWN: Function = (CallKind::Query, "local/files:systemUnknown");
const SCHEDULE: Function = (CallKind::Mutation, "local/jobs:jobsSchedule");
const COMPONENT_READ: Function = (CallKind::Query, "mistakes:componentRead");
const COMPONENT_KEPT: Function = (CallKind::Mutation, "mistakes:componentKept");
const HANDED_NONE: Function = (CallKind::Query, "reads:handedNone");
const CHARGED: Function = (CallKind::Mutation, "reads:charged");

/// What a gate line found: whether it held, and what it saw.
type Found = (bool, String);

fn answered(answer: Option<CoreAnswer>) -> Result<Value, String> {
    match answer {
        Some(CoreAnswer::Returned { value }) => {
            Value::decode(&value).map_err(|error| error.to_string())
        }
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => Err(format!(
            "{} {}",
            failure.code.as_deref().unwrap_or("threw"),
            failure.message
        )),
        _ => Err("the core answered no value".to_owned()),
    }
}

fn call(
    driven: &mut Driven,
    (kind, name): Function,
    args: impl IntoIterator<Item = (&'static str, Value)>,
) -> Result<Value, String> {
    let call = driven.next_call();
    let args = Value::Object(args.into_iter().collect::<Object>());
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(kind, name, &args),
    }])?;
    answered(driven.settled(call))
}

/// A file a local function stores.
fn local(driven: &mut Driven, by: Function) -> Result<Value, String> {
    call(driven, by, [("bytes", Value::Float64(8.0))])
}

/// A file a replicated mutation stores.
fn shared(driven: &mut Driven) -> Result<Value, String> {
    call(
        driven,
        SHARE,
        [
            ("run", Value::String("files".into())),
            ("n", Value::Float64(0.0)),
            ("bytes", Value::Bytes(b"shared".to_vec())),
            ("type", Value::String("text/plain".into())),
        ],
    )
}

/// A file posted to a URL the mutation `by` generated.
fn posted(driven: &mut Driven, by: Function) -> Result<Value, String> {
    let url = call(driven, by, [])?;
    let url = url.as_str().ok_or("no upload URL")?;
    driven
        .uploaded(url, b"posted", "text/plain")
        .map(Value::String)
}

fn url(driven: &mut Driven, id: &Value) -> Result<Value, String> {
    call(driven, URL, [("id", id.clone())])
}

/// What a watch of the query `of` over `args`, made as `watch`, first shows.
fn watched(
    driven: &mut Driven,
    (provider, watch): (u32, u32),
    of: Function,
    args: impl IntoIterator<Item = (&'static str, Value)>,
) -> Result<Value, String> {
    let args = Value::Object(args.into_iter().collect::<Object>());
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider,
        request: request(of.0, of.1, &args),
        hosted: false,
    }])?;
    shown(driven, watch)
}

/// How many calls of `of` the outbox holds.
fn queued(driven: &Driven, of: Function) -> Result<usize, String> {
    let mut queued = 0;
    driven
        .core
        .outbox_calls(&mut |call| queued += usize::from(call.path == of.1))
        .map_err(|error| error.to_string())?;
    Ok(queued)
}

/// What the core last published to `watch`.
fn shown(driven: &Driven, watch: u32) -> Result<Value, String> {
    answered(
        driven
            .published
            .iter()
            .flatten()
            .rev()
            .filter(|publication| publication.subscribers.contains(&watch))
            .find_map(|publication| publication.answer.clone()),
    )
}

/// A provider arrived at `driven`, whose publications are kept from here.
fn arrived(driven: &mut Driven) -> Result<u32, String> {
    driven.published = Some(Vec::new());
    let arrive = driven.next_call();
    driven.drive(vec![CoreInput::Arrive {
        call: arrive,
        hosted: false,
    }])?;
    let Some(CoreAnswer::Provider { provider }) = driven.settled(arrive) else {
        return Err("no provider arrived".to_owned());
    };
    Ok(provider)
}

/// A device of its own at `dir` and the provider arrived at it.
fn opened(pack: &str, dir: &Path) -> Result<(Driven, u32), String> {
    let mut driven = Driven::apart(pack, dir)?;
    let provider = arrived(&mut driven)?;
    Ok((driven, provider))
}

/// How a delete ends.
#[derive(Clone, Copy)]
enum Ends {
    /// The local function returns, and the file is gone.
    Returns,
    /// The local function throws after its delete.
    Throws,
    /// The file is a replicated function's, which no local function deletes.
    Shared,
}

/// A file stored and watched, then deleted by `function`, which `ends` so.
fn dropped(
    driven: &mut Driven,
    (provider, watch): (u32, u32),
    function: Function,
    ends: Ends,
) -> Found {
    let throws = matches!(ends, Ends::Throws);
    // docs/spec/files/storage.yaml, Delete, Local
    let kept = match ends {
        Ends::Returns => false,
        Ends::Throws => matches!(function.0, CallKind::Mutation),
        Ends::Shared => true,
    };
    let run = |driven: &mut Driven| {
        let id = match ends {
            Ends::Returns | Ends::Throws => local(driven, STORE)?,
            Ends::Shared => shared(driven)?,
        };
        let before = watched(driven, (provider, watch), SEEN, [("id", id.clone())])?;
        let deleted = call(
            driven,
            function,
            [("id", id.clone()), ("refuse", Value::Boolean(throws))],
        );
        let url = url(driven, &id)?;
        Ok::<_, String>((before, deleted, url, shown(driven, watch)?))
    };
    match run(driven) {
        Ok((before, deleted, url, watched)) => {
            let ran = match (&deleted, ends) {
                (Ok(Value::Array(answers)), Ends::Returns) => {
                    matches!(answers.as_slice(), [Value::Null, Value::String(again)]
                        if again.contains("not found"))
                }
                (Err(message), Ends::Throws) => message.contains("refused after its delete"),
                (Err(message), Ends::Shared) => message
                    .contains("EMBEDDED_UNSUPPORTED Local functions cannot delete replicated file"),
                _ => false,
            };
            let left = if kept {
                matches!(url, Value::String(_)) && watched == before
            } else {
                url == Value::Null && watched == Value::Null
            };
            let pass = matches!(before, Value::String(_)) && ran && left;
            (
                pass,
                format!("delete {deleted:?}, url {url:?}, watch {watched:?}"),
            )
        }
        Err(error) => (false, error),
    }
}

/// Whether each of the replicated functions taking a file's id refuses `id`, the mutation queuing
/// nothing.
fn unshared(driven: &mut Driven, on: (u32, u32), id: &Value) -> Result<Found, String> {
    let queued = |driven: &Driven| {
        let mut queued = 0;
        driven
            .core
            .outbox_calls(&mut |call| queued += usize::from(call.path == ATTACH.1))
            .map(|()| queued)
            .map_err(|error| error.to_string())
    };
    let before = queued(driven)?;
    let attached = call(
        driven,
        ATTACH,
        [
            ("run", Value::String("files".into())),
            ("n", Value::Float64(1.0)),
            ("file", id.clone()),
        ],
    );
    let linked = watched(driven, on, LINK, [("id", id.clone())]);
    let queued = queued(driven)? - before;
    let refused = |answer: &Result<Value, String>| {
        answer.as_ref().is_err_and(|message| {
            message.contains("EMBEDDED_UNSUPPORTED Replicated functions cannot access local file")
        })
    };
    Ok((
        refused(&attached) && refused(&linked) && queued == 0,
        format!("attach {attached:?}, link {linked:?}, queued {queued}"),
    ))
}

/// The files the closed store holds an upload of, the store then emptied, its outbox keeping what
/// it keeps before an emptying, and reopened (docs/spec/storage/outbox.md, Kept).
fn emptied(driven: &mut Driven) -> Result<Vec<String>, String> {
    let uploads = RefCell::new(Vec::new());
    driven.relaunch_between(false, &|path| {
        let failed = |error: storage::StorageError| error.to_string();
        let store = storage::EmbeddedStore::open(
            &path.to_string_lossy(),
            "",
            SIGNED_OUT,
            entropy(),
            crate::KEY,
            now(1),
        )
        .map_err(failed)?;
        uploads.replace(
            store
                .files()
                .uploads(None, 100)
                .map_err(failed)?
                .into_iter()
                .map(|upload| upload.local_storage_id)
                .collect(),
        );
        store.lifecycle().outbox().keep().map_err(failed)?;
        store.unlaid().map_err(failed)
    })?;
    Ok(uploads.into_inner())
}

/// Files of each publisher through two emptyings, the first of them taking a deleted file and the
/// second one deleted since the first.
fn device_alone(driven: &mut Driven, provider: u32) -> Result<Vec<(&'static str, Found)>, String> {
    let stored = local(driven, STORE)?;
    let kept = local(driven, KEEP)?;
    let theirs = posted(driven, MINT_SHARED)?;
    let posted = posted(driven, MINT)?;
    let shared = shared(driven)?;
    let gone = local(driven, STORE)?;
    call(
        driven,
        DROP,
        [("id", gone.clone()), ("refuse", Value::Boolean(false))],
    )?;
    let refused = unshared(driven, (provider, 1), &kept)?;
    // docs/spec/fields/sealed.yaml, Attached: a posted file uploads once a call names it.
    let refused_posted = unshared(driven, (provider, 2), &posted)?;
    call(
        driven,
        ATTACH,
        [
            ("run", Value::String("files".into())),
            ("n", Value::Float64(2.0)),
            ("file", theirs.clone()),
        ],
    )?;
    let before = emptied(driven)?;
    let uploading = |uploads: &[String], id: &Value| {
        uploads
            .iter()
            .any(|upload| Some(upload.as_str()) == id.as_str())
    };
    let alone = |id: &Value| (!uploading(&before, id), format!("uploads {before:?}"));
    let mut found = vec![
        (
            "files: a local action's stored file has no upload",
            alone(&stored),
        ),
        (
            "files: a local mutation's stored file has no upload",
            alone(&kept),
        ),
        (
            "files: a file posted to a local URL is refused when named, with no upload",
            (
                refused_posted.0 && !uploading(&before, &posted),
                format!("{}, uploads {before:?}", refused_posted.1),
            ),
        ),
        (
            "files: a file posted to a replicated URL uploads once named",
            (uploading(&before, &theirs), format!("uploads {before:?}")),
        ),
        (
            "files: a replicated mutation's stored file has its upload",
            (uploading(&before, &shared), format!("uploads {before:?}")),
        ),
        (
            "files: a replicated function given a local file's id is refused, nothing queued",
            refused,
        ),
    ];
    let restored = [
        url(driven, &stored)?,
        url(driven, &kept)?,
        url(driven, &posted)?,
    ];
    let absent = url(driven, &gone)?;
    // The emptied store's core watches for a provider of its own.
    let provider = arrived(driven)?;
    let still = unshared(driven, (provider, 3), &kept)?;
    let discarded = call(
        driven,
        DISCARD,
        [("id", stored.clone()), ("refuse", Value::Boolean(false))],
    );
    let after = emptied(driven)?;
    let theirs_alone =
        after.len() == 2 && [&shared, &theirs].iter().all(|id| uploading(&after, id));
    found.push((
        "files: a local file survives an emptying, still local",
        (
            restored.iter().all(|url| matches!(url, Value::String(_)))
                && still.0
                && discarded.is_ok()
                && theirs_alone,
            format!(
                "urls {restored:?}, {}, delete {discarded:?}, uploads {after:?}",
                still.1
            ),
        ),
    ));
    let came = [url(driven, &gone)?, url(driven, &stored)?];
    let held = url(driven, &kept)?;
    found.push((
        "files: a deleted local file does not come back from an emptying",
        (
            absent == Value::Null
                && came.iter().all(|url| *url == Value::Null)
                && matches!(held, Value::String(_)),
            format!("first {absent:?}, second {came:?}, held {held:?}"),
        ),
    ));
    Ok(found)
}

/// A replicated mutation's delete of a local table's row, called and, on a device that does not
/// replicate, run as a job it scheduled, and its revision of the row: what each was answered, and
/// the row after all.
fn reached(driven: &mut Driven) -> Result<Found, String> {
    // docs/spec/runtime/dispatch.yaml, Reached; docs/spec/mutations/scheduler.yaml, Unreplicated
    driven.drive(vec![CoreInput::Jobs { local: false }])?;
    let run = || ("run", Value::String("reach".into()));
    let one = [
        run(),
        ("from", Value::Float64(0.0)),
        ("count", Value::Float64(1.0)),
        ("bytes", Value::Float64(8.0)),
    ];
    call(driven, ROW, one)?;
    let point = |driven: &mut Driven| call(driven, POINT, [run(), ("n", Value::Float64(0.0))]);
    let row = point(driven)?;
    let id = row.get("_id").cloned().ok_or("no local row")?;
    let deleted = call(driven, DROPPED, [("id", id.clone())]);
    let revised = call(driven, KEPT, [("id", id.clone())]);
    let job = call(
        driven,
        DROPPED,
        [("id", id), ("scheduled", Value::Boolean(true))],
    )?;
    let state = call(driven, JOB, [("id", job)])?;
    let left = point(driven)?;
    let words = "Replicated functions cannot access non-replicated table shapeLocal.";
    let called = [&deleted, &revised].iter().all(|answer| {
        answer
            .as_ref()
            .is_err_and(|message| message.contains(&format!("EMBEDDED_UNSUPPORTED {words}")))
    });
    let failed = state.get("kind").and_then(Value::as_str) == Some("failed");
    Ok((
        called && failed && left == row,
        format!("delete {deleted:?}, revision {revised:?}, job {state:?}, row {left:?}"),
    ))
}

/// The component's revisions table, holding a savepoint's row, asked for by the application.
fn component(driven: &mut Driven, on: (u32, u32)) -> Result<Found, String> {
    // docs/spec/runtime/dispatch.yaml, Reached
    let id = call(driven, NOTE, [])?;
    call(driven, SAVE, [("id", id)])?;
    let read = watched(driven, on, COMPONENT_READ, []);
    let kept = call(driven, COMPONENT_KEPT, []);
    let words = "EMBEDDED_UNSUPPORTED Replicated functions cannot access revisions for \
                 non-replicated table __e_revisions.";
    let refused = kept.as_ref().is_err_and(|message| message.contains(words));
    Ok((
        read == Ok(Value::Array(Vec::new())) && refused,
        format!("read {read:?}, kept {kept:?}"),
    ))
}

/// A query handed no document to read catches its refused walk, then walks an empty range.
fn walked_past(driven: &mut Driven, on: (u32, u32)) -> Result<Found, String> {
    // docs/spec/runtime/dispatch.yaml, Metered
    let run = || ("run", Value::String("emptied".into()));
    let number = |number: u32| Value::Float64(f64::from(number));
    call(
        driven,
        BULK,
        [run(), ("from", number(0)), ("count", number(1))],
    )?;
    let said = watched(driven, on, HANDED_NONE, [run()]);
    let pass = said.as_ref().is_ok_and(|said| {
        said.as_array().is_some_and(|said| {
            said.len() == 2
                && said[0]
                    .as_str()
                    .is_some_and(|refused| refused.contains("Too many documents read"))
                && said[1] == number(0)
        })
    });
    Ok((pass, format!("{said:?}")))
}

/// A nested mutation that throws keeps what loading its module cost.
fn charged(driven: &mut Driven) -> Found {
    // docs/spec/runtime/meta.yaml, Nested
    let said = call(driven, CHARGED, []);
    let pass = said == Ok(Value::Array(vec![Value::Float64(1.0), Value::Float64(0.0)]));
    (pass, format!("{said:?}"))
}

/// A component's page of three revisions, handed the bytes it reads and one byte fewer, which its
/// third row passes.
fn listed(driven: &mut Driven, provider: u32) -> Result<Found, String> {
    // docs/spec/runtime/dispatch.yaml, Metered
    let id = call(driven, NOTE, [])?;
    for plain in ["a", "b", "c"] {
        let plain = Value::String(plain.repeat(1_000));
        call(driven, SET, [("id", id.clone()), ("plain", plain)])?;
        call(driven, SAVE, [("id", id.clone())])?;
    }
    let mut handed = |watch: u32, short: f64| {
        let args = [("id", id.clone()), ("short", Value::Float64(short))];
        watched(driven, (provider, watch), PAGED_REVISIONS, args)
    };
    let (fits, past) = (handed(20, 0.0), handed(21, 1.0));
    let refused = past
        .as_ref()
        .is_err_and(|message| message.contains("Too many bytes read"));
    Ok((
        fits == Ok(Value::Float64(3.0)) && refused,
        format!("handed all {fits:?}, one fewer {past:?}"),
    ))
}

/// A revision removed by a call handed a byte to read, less than its row holds, and the note's
/// revisions after.
fn narrowed(driven: &mut Driven, on: (u32, u32)) -> Result<Found, String> {
    // docs/spec/runtime/dispatch.yaml, Metered
    let id = call(driven, NOTE, [])?;
    let saved = call(driven, SAVE, [("id", id.clone())])?;
    let revision = saved.get("revId").cloned().ok_or("no revision")?;
    let removed = call(
        driven,
        REMOVE,
        [
            ("id", id.clone()),
            ("revId", revision),
            ("bytesRead", Value::Float64(1.0)),
        ],
    );
    let listed = watched(driven, on, REVISIONS, [("id", id)])?;
    let refused = removed.as_ref().is_err_and(|message| {
        message.contains("Too many bytes read in a single function execution (limit: 1 bytes)")
    });
    Ok((
        refused && listed.as_array().is_some_and(|listed| listed.len() == 1),
        format!("remove {removed:?}, revisions {listed:?}"),
    ))
}

/// A mutation cancels a job and deletes a file, schedules and stores others, and asks a stale and a
/// fresh query what there is.
fn restaged(driven: &mut Driven) -> Result<Found, String> {
    let old = call(driven, RESTAGE, [])?;
    let part = |of: &Value, name: &str| of.get(name).cloned().ok_or_else(|| format!("no {name}"));
    let answer = call(
        driven,
        RESTAGE,
        [("job", part(&old, "job")?), ("file", part(&old, "file")?)],
    )?;
    let lines = |lines: [&str; 6], walked: usize| {
        let lines = lines.into_iter().take(walked);
        Value::Array(lines.map(|line| Value::String(line.into())).collect())
    };
    let stale = lines(
        [
            "walked old job pending",
            "walked old file",
            "job pending",
            "job none",
            "file 6 6 url",
            "file none none none",
        ],
        6,
    );
    let fresh = Value::Array(
        [
            "walked old job canceled",
            "walked new job pending",
            "walked new file",
            "job canceled",
            "job pending",
            "file none none none",
            "file 6 6 url",
        ]
        .map(|line| Value::String(line.into()))
        .to_vec(),
    );
    Ok((
        part(&answer, "stale")? == stale && part(&answer, "fresh")? == fresh,
        format!("{answer:?}"),
    ))
}

/// Queries over twelve rows of 900,000 bytes, a page of eight of which leaves the transaction room
/// for no eleven more.
fn paged(driven: &mut Driven, provider: u32) -> Result<[(&'static str, Found); 3], String> {
    let run = || ("run", Value::String("totals".into()));
    let number = |number: u32| Value::Float64(f64::from(number));
    call(
        driven,
        BULK,
        [run(), ("from", number(0)), ("count", number(12))],
    )?;
    for n in 0..12 {
        let body = Value::String("x".repeat(900_000));
        call(driven, BUMP, [run(), ("n", number(n)), ("body", body)])?;
    }
    let mut watch = 0;
    let mut asked = |of: Function, args: Vec<(&'static str, Value)>| {
        watch += 1;
        watched(driven, (provider, watch), of, args)
    };
    let mut totals = |take: u32, first: bool| {
        let first = ("first", Value::Boolean(first));
        asked(TOTALS, vec![run(), ("take", number(take)), first])
    };
    let (before, after) = (totals(11, true), totals(11, false));
    let counted = totals(1, true);
    let refused = |answer: &Result<Value, String>, words: &str| {
        answer
            .as_ref()
            .is_err_and(|message| message.contains(words))
    };
    let used = match counted.as_ref().ok().and_then(|held| held.get("used")) {
        Some(Value::Float64(used)) => *used,
        _ => f64::NAN,
    };
    let whole = Value::Object(Object::from([
        ("used", Value::Float64(used)),
        ("remaining", Value::Float64(16_777_216.0 - used)),
    ]));
    let mut handed =
        |documents: u32| asked(HANDED, vec![run(), ("documentsRead", number(documents))]);
    let (fits, past) = (handed(10), handed(9));
    let shown = |answer: &Result<Value, String>| -> String {
        format!("{answer:?}").chars().take(200).collect()
    };
    Ok([
        (
            "meter: a page and a read past the bytes a query may read are refused in either order",
            (
                refused(&before, "Too many bytes read") && refused(&after, "Too many bytes read"),
                format!("page first {}, last {}", shown(&before), shown(&after)),
            ),
        ),
        (
            "meter: a query's metrics count its page's rows, its page reserve held past them",
            (used >= 8_100_000.0 && counted == Ok(whole), shown(&counted)),
        ),
        (
            "meter: a nested page past the documents its call is handed is refused",
            (
                fits == Ok(number(10)) && refused(&past, "Too many documents read"),
                format!("handed 10 {}, handed 9 {}", shown(&fits), shown(&past)),
            ),
        ),
    ])
}

/// Card `n` of `driven`, `kept` its note and its tag; answers its id.
fn carded(driven: &mut Driven, n: u32) -> Result<Value, String> {
    let n = || ("n", Value::Float64(f64::from(n)));
    let kept = || Value::String("kept".into());
    let id = call(driven, SEED_CARD, [n(), ("note", kept())])?;
    call(driven, TAG_CARD, [n(), ("tag", kept())])?;
    Ok(id)
}

/// A card's note and tag, `None` where no card is shown.
type Card = Option<(Option<String>, Option<String>)>;

fn card(driven: &mut Driven, at: (u32, u32), n: u32) -> Result<Card, String> {
    let n = [("n", Value::Float64(f64::from(n)))];
    let shown = watched(driven, at, CARD, n)?;
    let field = |name| shown.get(name).and_then(Value::as_str).map(str::to_owned);
    Ok((shown != Value::Null).then(|| (field("note"), field("tag"))))
}

/// Five cards of one device, each written by a nested call that catches its refusal, four of the
/// calls handed `documentsRead` 0.
fn caught(driven: &mut Driven, provider: u32) -> Result<[(&'static str, Found); 2], String> {
    let mut run = |n: u32, how: &str, documents: Option<f64>, retag: bool| {
        let mut args = vec![
            ("id", carded(driven, n)?),
            ("how", Value::String(how.into())),
            ("retag", Value::Boolean(retag)),
        ];
        args.extend(documents.map(|documents| ("documentsRead", Value::Float64(documents))));
        let before = queued(driven, NARROWED)?;
        let said = call(driven, NARROWED, args);
        let sent = queued(driven, NARROWED)? - before;
        Ok::<_, String>((said, card(driven, (provider, n), n)?, sent))
    };
    let refused = |said: &Result<Value, String>| {
        said.as_ref().is_ok_and(|said| {
            said.as_str()
                .is_some_and(|said| said.contains("Too many documents read"))
        })
    };
    let wrote = Ok(Value::String("wrote".into()));
    let held =
        |note: Option<&str>, tag: &str| Some((note.map(str::to_owned), Some(tag.to_owned())));
    let kept = held(Some("kept"), "kept");
    let free = run(1, "clear", None, false)?;
    let plain = run(2, "retag", Some(0.0), false)?;
    let deleted = run(3, "delete", Some(0.0), false)?;
    let cleared = run(4, "clear", Some(0.0), false)?;
    let patched = run(5, "clear", Some(0.0), true)?;
    Ok([
        (
            "meter: a clear of a collaborative field refused under the documents its call may read \
             writes nothing",
            (
                free.0 == wrote
                    && free.1 == held(None, "kept")
                    && [&plain, &deleted, &cleared]
                        .iter()
                        .all(|run| refused(&run.0) && run.1 == kept),
                format!(
                    "unlimited {free:?}, a plain patch {plain:?}, a delete {deleted:?}, \
                     the clear {cleared:?}"
                ),
            ),
        ),
        (
            "meter: a patch after a caught refused patch of the same row applies",
            (
                refused(&patched.0) && patched.1 == held(Some("kept"), "changed") && patched.2 == 1,
                format!("{patched:?}"),
            ),
        ),
    ])
}

/// What `cards:nearly` said on a device of its own, whether it shows the card it marks with or a
/// `pad` row it inserted, whether card 1 stands, and how many of its calls are queued.
type Nearly = (Result<Value, String>, bool, bool, usize);

fn nearly(pack: &str, dir: &Path, hows: &[&str], left: Option<f64>) -> Result<Nearly, String> {
    let (mut driven, provider) = opened(pack, dir)?;
    // What `spend` reads: a row near a document's bytes, and a small one.
    if hows.contains(&"spend") {
        for (n, bytes) in [(8, 1_000_000), (9, 2_000)] {
            carded(&mut driven, n)?;
            let tag = ("tag", Value::String("x".repeat(bytes)));
            call(
                &mut driven,
                TAG_CARD,
                [("n", Value::Float64(f64::from(n))), tag],
            )?;
        }
    }
    let words = hows.iter().map(|&how| Value::String(how.into()));
    let mut args = vec![
        ("id", carded(&mut driven, 1)?),
        ("hows", Value::Array(words.collect())),
    ];
    args.extend(left.map(|left| ("left", Value::Float64(left))));
    let said = call(&mut driven, NEARLY, args);
    let stands = card(&mut driven, (provider, 1), 1)?.is_some();
    let marked = card(&mut driven, (provider, 2), 500)?.is_some();
    let run = [("run", Value::String("refused".into()))];
    let padded = watched(&mut driven, (provider, 3), PADS, run)?
        .as_array()
        .is_some_and(|rows| !rows.is_empty());
    Ok((said, marked || padded, stands, queued(&driven, NEARLY)?))
}

fn described(of: &Nearly) -> String {
    let answer: String = format!("{:?}", of.0).chars().take(200).collect();
    format!("{answer} shows {} stands {} queued {}", of.1, of.2, of.3)
}

/// Every word said, the mutation committed and queued.
fn committed((said, shows, _, queued): &Nearly, words: &[&str]) -> bool {
    let said = said.as_ref().ok().and_then(Value::as_array);
    said.is_some_and(|said| {
        said.len() == words.len()
            && said
                .iter()
                .zip(words)
                .all(|(said, word)| said.as_str().is_some_and(|said| said.contains(word)))
    }) && *shows
        && *queued == 1
}

/// The mutation failed with `words`, showing nothing and queuing nothing.
fn failed((said, shows, _, queued): &Nearly, words: &str) -> bool {
    said.as_ref().is_err_and(|message| {
        message.starts_with("EMBEDDED_INADMISSIBLE") && message.contains(words)
    }) && !shows
        && *queued == 0
}

/// What only the forecast of a push refuses: `room` commits, and each of `caught`, its refusal
/// caught, fails its mutation.
fn whole(
    pack: &str,
    dir: &Path,
    (room, caught): (&[&str], &[&[&str]]),
    left: Option<f64>,
    words: &str,
) -> Result<Found, String> {
    let spare = nearly(pack, &dir.join("room"), room, None)?;
    let mut pass = committed(&spare, &vec!["wrote"; room.len()]);
    let mut found = format!("with room {}", described(&spare));
    for (at, hows) in caught.iter().enumerate() {
        let of = nearly(pack, &dir.join(format!("caught-{at}")), hows, left)?;
        pass &= failed(&of, words);
        found = format!("{found}, caught {}", described(&of));
    }
    Ok((pass, found))
}

/// Costs a transaction's limits refuse: what only the forecast of its push refuses, and what
/// Convex or a handed limit refuses.
fn forecast(pack: &str, dir: &Path) -> Result<[(&'static str, Found); 9], String> {
    let written = "Too many bytes written";
    let whole = |name: &str, hows, left, words| whole(pack, &dir.join(name), hows, left, words);
    let own = nearly(pack, &dir.join("own"), &["handed", "bare"], Some(1000.0))?;
    let after = nearly(pack, &dir.join("after"), &["bare", "delete"], Some(1000.0))?;
    Ok([
        (
            "meter: an insert its push's forecast refuses, caught, fails the mutation whole",
            whole(
                "insert",
                (&["insert"], &[&["insert"], &["nested insert"]]),
                Some(500.0),
                written,
            )?,
        ),
        (
            "meter: a delete its push's forecast refuses, caught, fails the mutation whole",
            whole(
                "delete",
                (&["delete"], &[&["delete"], &["nested delete"]]),
                Some(100.0),
                written,
            )?,
        ),
        (
            "meter: a plain patch after a held write its push's forecast refuses, caught, fails \
             the mutation whole",
            whole(
                "patch",
                (
                    &["note", "retag"],
                    &[&["note", "retag"], &["note", "nested retag"]],
                ),
                Some(3000.0),
                written,
            )?,
        ),
        (
            "meter: a schedule its push's forecast refuses, caught, fails the mutation whole",
            whole(
                "schedule",
                (
                    &["fill schedules"],
                    &[
                        &["fill schedules", "schedule"],
                        &["fill schedules", "nested schedule"],
                    ],
                ),
                None,
                "Too many functions scheduled",
            )?,
        ),
        (
            "meter: a stored file its push's forecast refuses, caught, fails the mutation whole",
            whole(
                "store",
                (
                    &["store"],
                    &[&["spend", "store"], &["spend", "nested store"]],
                ),
                None,
                "Too many bytes read",
            )?,
        ),
        // The nested call's write fits, and the seat of it as the call returns does not.
        (
            "meter: a seat its push's forecast refuses as a nested call returns, caught, fails the \
             mutation whole",
            whole(
                "seat",
                (&["nested both"], &[&["nested both"]]),
                Some(3500.0),
                written,
            )?,
        ),
        (
            "meter: a nested call its push's forecast refuses as it starts, caught, fails the \
             mutation whole",
            whole(
                "guard",
                (&["fill queries"], &[&["fill queries", "nested retag"]]),
                None,
                "Too many reads",
            )?,
        ),
        // A handed limit is named in bytes, Convex's own in MiB.
        (
            "meter: a refusal by a handed limit or Convex's own is caught, and the mutation commits",
            (
                committed(&own, &["bytes)", "(limit: 16 MiB)"]),
                described(&own),
            ),
        ),
        (
            "meter: a delete after a caught refused insert deletes nothing",
            (
                committed(&after, &[written, written]) && after.2,
                described(&after),
            ),
        ),
    ])
}

/// The `_id` of each of `rows`.
fn ids(rows: &Value) -> Vec<String> {
    let rows = rows.as_array().unwrap_or_default().iter();
    rows.filter_map(|row| row.get("_id").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

/// Whether `rows` stand in creation order, the older first or, `desc`, the newer.
fn created_order(rows: &Value, desc: bool) -> bool {
    let key = |row: &Value| match (row.get("_creationTime"), row.get("_id")) {
        (Some(Value::Float64(time)), Some(Value::String(id))) => Some((*time, id.clone())),
        _ => None,
    };
    let keys: Vec<_> = rows
        .as_array()
        .unwrap_or_default()
        .iter()
        .map(key)
        .collect();
    keys.windows(2)
        .all(|pair| pair.iter().all(Option::is_some) && (pair[0] < pair[1]) != desc)
}

/// A page of `table` as `local/files:systemPage` answers it: its rows, whether it is done and its
/// continue cursor.
fn page(
    driven: &mut Driven,
    (table, order, by_id): (&str, &str, bool),
    (size, cursor, end): (u32, Value, Option<Value>),
) -> Result<(Value, bool, Value), String> {
    let mut opts = Object::from([
        ("numItems", Value::Float64(f64::from(size))),
        ("cursor", cursor),
    ]);
    if let Some(end) = end {
        opts.insert("endCursor", end);
    }
    let answer = call(
        driven,
        PAGE,
        [
            ("table", Value::String(table.into())),
            ("order", Value::String(order.into())),
            ("byId", Value::Boolean(by_id)),
            ("paginationOpts", Value::Object(opts)),
        ],
    )?;
    let part = |name: &str| {
        answer
            .get(name)
            .cloned()
            .ok_or_else(|| format!("no {name}"))
    };
    Ok((
        part("page")?,
        part("isDone")? == Value::Boolean(true),
        part("continueCursor")?,
    ))
}

fn collected(driven: &mut Driven, table: &str, order: &str) -> Result<Value, String> {
    call(
        driven,
        ROWS,
        [
            ("table", Value::String(table.into())),
            ("order", Value::String(order.into())),
        ],
    )
}

/// Five files stored, answering their ids.
fn five(driven: &mut Driven) -> Result<Vec<String>, String> {
    (0..5)
        .map(|_| {
            let id = local(driven, STORE)?;
            id.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "no file id".to_owned())
        })
        .collect()
}

fn same(ids: &[String], held: &[String]) -> bool {
    let sorted = |ids: &[String]| {
        let mut ids = ids.to_vec();
        ids.sort();
        ids
    };
    sorted(ids) == sorted(held)
}

/// Five files walked in pages of two, each way, by creation time and by id.
fn files_paged(driven: &mut Driven, files: &[String]) -> Result<Found, String> {
    let mut found = Vec::new();
    for (order, by_id) in [
        ("asc", false),
        ("desc", false),
        ("asc", true),
        ("desc", true),
    ] {
        let (mut cursor, mut sizes, mut walked) = (Value::Null, Vec::new(), Vec::new());
        for _ in 0..files.len() {
            let at = ("_storage", order, by_id);
            let (rows, done, next) = page(driven, at, (2, cursor, None))?;
            cursor = next;
            sizes.push((ids(&rows).len(), done));
            walked.extend(rows.as_array().unwrap_or_default().to_vec());
            if done {
                break;
            }
        }
        let walked = Value::Array(walked);
        let stands = if by_id {
            let mut held = files.to_vec();
            held.sort();
            if order == "desc" {
                held.reverse();
            }
            ids(&walked) == held
        } else {
            same(&ids(&walked), files)
                && created_order(&walked, order == "desc")
                && walked == collected(driven, "_storage", order)?
        };
        found.push((
            sizes == [(2, false), (2, false), (1, true)] && stands,
            format!("{order} by_id {by_id} {sizes:?}"),
        ));
    }
    Ok((found.iter().all(|(pass, _)| *pass), format!("{found:?}")))
}

/// Each row's `_id` and the kind of its job state.
fn states(rows: &Value) -> Vec<(String, String)> {
    let rows = rows.as_array().unwrap_or_default().iter();
    rows.map(|row| {
        let text = |value: Option<&Value>| value.and_then(Value::as_str).unwrap_or("").to_owned();
        let state = row.get("state").and_then(|state| state.get("kind"));
        (text(row.get("_id")), text(state))
    })
    .collect()
}

/// A job scheduled by a call of its own.
fn scheduled(driven: &mut Driven) -> Result<String, String> {
    let id = call(driven, SCHEDULE, [("n", Value::Float64(1.0))])?;
    id.as_str()
        .map(str::to_owned)
        .ok_or_else(|| "no job id".to_owned())
}

/// The pages a mutation walks after it scheduled a job and deleted a stored file.
fn staged_paged(driven: &mut Driven, files: &[String], job: &str) -> Result<Found, String> {
    let file = Value::String(files[0].clone());
    let answer = call(driven, STAGED, [("file", file)])?;
    let part = |name: &str| {
        answer
            .get(name)
            .cloned()
            .ok_or_else(|| format!("no {name}"))
    };
    let added = part("added")?.as_str().unwrap_or("").to_owned();
    let pending = |id: &str| (id.to_owned(), "pending".to_owned());
    let (jobs, stored) = (part("jobs")?, part("files")?);
    let mut held = files[1..].to_vec();
    held.push(part("stored")?.as_str().unwrap_or("").to_owned());
    let walked = ids(&stored);
    let creation = same(&walked, &held) && created_order(&stored, false);
    held.sort();
    held.reverse();
    let by_id = ids(&part("byId")?);
    Ok((
        states(&jobs) == [pending(job), pending(&added)] && creation && by_id == held,
        format!(
            "jobs {:?}, files {}, by id {}",
            states(&jobs),
            walked.len(),
            by_id.len()
        ),
    ))
}

/// The pages a mutation walks after it canceled a pending job.
fn canceled_paged(driven: &mut Driven, job: &str) -> Result<Found, String> {
    let answer = call(driven, STAGED, [("job", Value::String(job.into()))])?;
    let jobs = answer.get("jobs").cloned().ok_or("no jobs")?;
    let held = jobs.as_array().unwrap_or_default().iter();
    let canceled = held
        .filter(|row| row.get("_id").and_then(Value::as_str) == Some(job))
        .all(|row| {
            row.get("completedTime").is_some()
                && row
                    .get("state")
                    .and_then(|state| state.get("kind"))
                    .and_then(Value::as_str)
                    == Some("canceled")
        });
    let states = states(&jobs);
    Ok((
        canceled && states.iter().any(|(id, _)| id == job) && created_order(&jobs, false),
        format!("jobs {states:?}"),
    ))
}

/// A page read again up to its continue cursor, a file stored since.
fn bounded_again(driven: &mut Driven) -> Result<Found, String> {
    let at = ("_storage", "asc", false);
    let (rows, _, end) = page(driven, at, (2, Value::Null, None))?;
    local(driven, STORE)?;
    let (again, done, _) = page(driven, at, (1, Value::Null, Some(end)))?;
    Ok((
        rows == again && ids(&rows).len() == 2 && !done,
        format!(
            "first {:?}, again {:?}, done {done}",
            ids(&rows),
            ids(&again)
        ),
    ))
}

/// Each table collected either way, and the files by id from strings shorter and longer than one.
fn collects(driven: &mut Driven, files: &[String], jobs: usize) -> Result<Found, String> {
    let mut pass = true;
    for order in ["asc", "desc"] {
        let desc = order == "desc";
        let stored = collected(driven, "_storage", order)?;
        let queued = collected(driven, "_scheduled_functions", order)?;
        pass &= same(&ids(&stored), files)
            && created_order(&stored, desc)
            && ids(&queued).len() == jobs
            && created_order(&queued, desc);
    }
    let mut held = files.to_vec();
    held.sort();
    let at = held[2].clone();
    let short = at[..at.len() - 1].to_owned();
    for (from, past) in [(short, false), (format!("{at}0"), true)] {
        let answer = call(
            driven,
            FROM,
            [
                ("from", Value::String(from.clone())),
                ("past", Value::Boolean(past)),
            ],
        )?;
        let expected: Vec<_> = (held.iter())
            .filter(|id| if past { **id > from } else { **id >= from })
            .cloned()
            .collect();
        pass &= ids(&answer) == expected;
    }
    Ok((pass, format!("{} files, {jobs} jobs", files.len())))
}

/// A page of at most four files that may read two rows, and the page after it.
fn rows_bounded(driven: &mut Driven, files: usize) -> Result<Found, String> {
    let asked = |driven: &mut Driven, cursor: Value| {
        let opts = Object::from([
            ("numItems", Value::Float64(4.0)),
            ("cursor", cursor),
            ("maximumRowsRead", Value::Float64(2.0)),
        ]);
        call(
            driven,
            PAGE,
            [
                ("table", Value::String("_storage".into())),
                ("order", Value::String("asc".into())),
                ("byId", Value::Boolean(false)),
                ("paginationOpts", Value::Object(opts)),
            ],
        )
    };
    let first = asked(driven, Value::Null)?;
    let cursor = first.get("continueCursor").cloned().ok_or("no cursor")?;
    let next = asked(driven, cursor)?;
    let part = |of: &Value, name: &str| of.get(name).cloned().unwrap_or(Value::Null);
    let rows: Vec<_> = [&first, &next]
        .into_iter()
        .flat_map(|page| ids(&part(page, "page")))
        .collect();
    let whole = ids(&collected(driven, "_storage", "asc")?);
    let status = Value::String("SplitRequired".into());
    Ok((
        files > 4
            && ids(&part(&first, "page")).len() == 2
            && part(&first, "pageStatus") == status
            && part(&first, "isDone") == Value::Boolean(false)
            && whole.starts_with(&rows)
            && rows.len() == 4,
        format!(
            "status {:?}, rows {}",
            part(&first, "pageStatus"),
            rows.len()
        ),
    ))
}

/// Walks of both system tables left open while their mutation adds, cancels and deletes rows.
fn left_open(pack: &str, dir: &Path) -> Result<Found, String> {
    let (mut driven, _) = opened(pack, dir)?;
    let job = scheduled(&mut driven)?;
    let file = local(&mut driven, STORE)?;
    let answer = call(
        &mut driven,
        OPEN,
        [("job", Value::String(job)), ("file", file)],
    )?;
    let part = |name: &str| {
        answer
            .get(name)
            .cloned()
            .ok_or_else(|| format!("no {name}"))
    };
    let kinds = |rows: &Value| {
        let states = states(rows).into_iter().map(|(_, kind)| kind);
        states.collect::<Vec<_>>()
    };
    let (jobs, after) = (kinds(&part("jobs")?), kinds(&part("jobsAfter")?));
    let files = ids(&part("files")?).len();
    let files_after = ids(&part("filesAfter")?).len();
    Ok((
        jobs == ["pending", "pending"]
            && after == ["pending", "canceled", "pending"]
            && files == 2
            && files_after == 1,
        format!("jobs {jobs:?} then {after:?}, files {files} then {files_after}"),
    ))
}

/// A table Convex does not have, read as a page, collected and by an index.
fn unknown(driven: &mut Driven) -> Result<Found, String> {
    let opts = Object::from([("numItems", Value::Float64(2.0)), ("cursor", Value::Null)]);
    let answer = call(driven, UNKNOWN, [("paginationOpts", Value::Object(opts))])?;
    let empty = Value::Array(Vec::new());
    let page = answer.get("page").ok_or("no page")?;
    let indexed = answer.get("indexed").and_then(Value::as_str).unwrap_or("");
    Ok((
        page.get("page") == Some(&empty)
            && page.get("isDone") == Some(&Value::Boolean(true))
            && answer.get("rows") == Some(&empty)
            && indexed.contains("Index _unknown.by_id not found."),
        format!("{answer:?}"),
    ))
}

/// The rows a mutation renders as it pages the `jobs` jobs it scheduled, ten at a time.
fn rendered(pack: &str, dir: &Path, jobs: u32) -> Result<(u64, Value), String> {
    let (mut driven, _) = opened(pack, dir)?;
    let before = storage::RENDERED.load(Ordering::Relaxed);
    let rows = call(&mut driven, MANY, [("n", Value::Float64(f64::from(jobs)))])?;
    Ok((storage::RENDERED.load(Ordering::Relaxed) - before, rows))
}

/// Whether a mutation paging its own jobs renders as much a page however many it scheduled.
fn flat(pack: &str, dir: &Path) -> Result<Found, String> {
    let mut pass = true;
    let mut found = Vec::new();
    for jobs in [100, 1_000] {
        let (renders, rows) = rendered(pack, &dir.join(format!("flat{jobs}")), jobs)?;
        pass &= renders == u64::from(jobs) && rows == Value::Float64(f64::from(jobs));
        found.push(format!("{jobs} jobs: {renders} renders"));
    }
    Ok((pass, found.join(", ")))
}

/// The system table cases, each over a device of its own.
fn systems(pack: &str, dir: &Path) -> Result<Vec<(&'static str, Found)>, String> {
    let failed = |error: String| (false, error);
    let (mut driven, _) = opened(pack, &dir.join("systems"))?;
    let files = five(&mut driven)?;
    let job = scheduled(&mut driven)?;
    let collects = collects(&mut driven, &files, 1).unwrap_or_else(failed);
    let paged = files_paged(&mut driven, &files).unwrap_or_else(failed);
    let staged = staged_paged(&mut driven, &files, &job).unwrap_or_else(failed);
    let pending = scheduled(&mut driven)?;
    let canceled = canceled_paged(&mut driven, &pending).unwrap_or_else(failed);
    let bounded = bounded_again(&mut driven).unwrap_or_else(failed);
    let limited = rows_bounded(&mut driven, files.len()).unwrap_or_else(failed);
    let absent = unknown(&mut driven).unwrap_or_else(failed);
    let open = left_open(pack, &dir.join("open")).unwrap_or_else(failed);
    let renders = flat(pack, dir).unwrap_or_else(failed);
    Ok(vec![
        (
            "systems: a page of stored files answers and its cursor continues",
            paged,
        ),
        (
            "systems: a page inside a mutation shows the job it scheduled and hides the file it deleted",
            staged,
        ),
        (
            "systems: a pending job canceled in its mutation pages as canceled",
            canceled,
        ),
        (
            "systems: a page bounded by its endCursor reads the same rows again",
            bounded,
        ),
        (
            "systems: collect of each table returns its rows in order",
            collects,
        ),
        (
            "systems: a page that may read two rows is cut there and continues",
            limited,
        ),
        (
            "systems: a table Convex does not have reads empty, its index not found",
            absent,
        ),
        (
            "systems: a walk left open reads what stood at its first read",
            open,
        ),
        (
            "systems: a mutation paging its own jobs renders each once",
            renders,
        ),
    ])
}

const DELETES: [(&str, Function, Ends); 6] = [
    (
        "files: an action's delete stays applied where it returns after",
        DROP,
        Ends::Returns,
    ),
    (
        "files: an action's delete stays applied where it throws after",
        DROP,
        Ends::Throws,
    ),
    (
        "files: a mutation's delete applies where it returns",
        DISCARD,
        Ends::Returns,
    ),
    (
        "files: a mutation's delete leaves the file where it throws",
        DISCARD,
        Ends::Throws,
    ),
    (
        "files: a local action's delete of a replicated file is refused",
        DROP,
        Ends::Shared,
    ),
    (
        "files: a local mutation's delete of a replicated file is refused",
        DISCARD,
        Ends::Shared,
    ),
];

pub(super) fn run(args: &[String]) -> ExitCode {
    let [pack, dir] = args else {
        eprintln!("usage: bench-core scale files <bench pack> <dir>");
        return ExitCode::FAILURE;
    };
    let cases = || {
        let (mut driven, provider) = opened(pack, &Path::new(dir).join("device"))?;
        let mut found: Vec<_> = DELETES
            .into_iter()
            .zip(1..)
            .map(|((gate, function, ends), watch)| {
                (
                    gate,
                    dropped(&mut driven, (provider, watch), function, ends),
                )
            })
            .collect();
        found.push((
            "meter: a component's delete past the bytes it may read is refused, not dropped",
            narrowed(&mut driven, (provider, 7)).unwrap_or_else(|error| (false, error)),
        ));
        found.push((
            "meter: a component's page past the bytes its call may read is refused, not cut short",
            listed(&mut driven, provider).unwrap_or_else(|error| (false, error)),
        ));
        let (mut own, provider) = opened(pack, &Path::new(dir).join("kinds"))?;
        found.push((
            "reach: an application reads nothing of the component's table and keeps no revision of it",
            component(&mut own, (provider, 1)).unwrap_or_else(|error| (false, error)),
        ));
        found.push((
            "meter: an empty walk after a caught refused read answers",
            walked_past(&mut own, (provider, 2)).unwrap_or_else(|error| (false, error)),
        ));
        found.push((
            "meter: a nested mutation that throws keeps its module's charge",
            charged(&mut own),
        ));
        // A device of its own, which stops replicating.
        let (mut jobs, _) = opened(pack, &Path::new(dir).join("reach"))?;
        found.push((
            "reach: a replicated mutation's delete and revision of a local table's row are refused",
            reached(&mut jobs).unwrap_or_else(|error| (false, error)),
        ));
        // A store of its own, whose uploads are the case's alone.
        let (mut driven, provider) = opened(pack, &Path::new(dir).join("alone"))?;
        found.extend(device_alone(&mut driven, provider)?);
        let (mut driven, _) = opened(pack, &Path::new(dir).join("views"))?;
        found.push((
            "stale: a stale query reads none of its mutation's staged jobs, files or deletes",
            restaged(&mut driven).unwrap_or_else(|error| (false, error)),
        ));
        let (mut driven, provider) = opened(pack, &Path::new(dir).join("totals"))?;
        found.extend(paged(&mut driven, provider)?);
        let (mut driven, provider) = opened(pack, &Path::new(dir).join("narrowed"))?;
        found.extend(caught(&mut driven, provider)?);
        found.extend(forecast(pack, &Path::new(dir).join("forecast"))?);
        found.extend(systems(pack, Path::new(dir))?);
        Ok::<_, String>(found)
    };
    let cases = match cases() {
        Ok(cases) => cases,
        Err(error) => {
            eprintln!("files: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut code = ExitCode::SUCCESS;
    for (gate, (pass, found)) in cases {
        println!(
            "gate {}",
            serde_json::json!({ "gate": gate, "pass": pass, "found": found })
        );
        if !pass {
            code = ExitCode::FAILURE;
        }
    }
    code
}
