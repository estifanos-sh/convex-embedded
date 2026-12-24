//! `driver`: the replication driver's scale gates, each run at `n` and `10n`, the
//! driver fed inputs as a host would and its effects read back, with no socket and no deployment.
//! Each gate prints one `gate` line, which `bench/run.ts --race scale` reads.
//!
//! - `sessions`: `n` sessions that each connect and lose their socket while a round trip waits.
//!   The waits outstanding after them stay those of one session (nothing names a request a dead
//!   session issued), the driver's resident bytes do not grow with the sessions it outlived, and a
//!   session's inputs cost the allocations they did at `n`. It also prints the stale completions
//!   it dropped (a frame of a socket never issued, one a session).
//! - `feeds`: `n` followed fields that each wait for a snapshot while the push of a record of the
//!   replica in them is unanswered: a frame that answers nothing costs the allocations it did with
//!   one, whatever the fields waiting hold (Principle 3: a wait ends on its event).
//! - `refused`: `n` fields whose snapshot the deployment refused under the capability they hold:
//!   a frame that answers nothing costs the allocations it did with one, each field waiting for a
//!   page to disclose another capability.
//! - `frame`: one inbound frame of `n` bytes, from the buffer it arrived in to the driver's answer:
//!   the bytes allocated stay those of a frame of one byte, the frame being lent and never copied.
//! - `placed record`: a store holding one record a co-member's frame placed in a held field, then
//!   opened with nothing queued and with one push queued, which the driver sends before its first
//!   turn of the held fields. The driver reads the status of the co-member's writer either way
//!   (docs/spec/sync/peers.yaml, Placed).
//! - `drain-fields`: the turn that settles one insert, answered as the deployment answers it, while
//!   `n` other fields are followed: it releases the fields the push resolved, whatever else is
//!   followed.
//! - `open`: a store following past the array limit of fields no page granted: each `open` names at
//!   most the limit, and every field once.
//! - `answers`: a watch's page of `n` rows arriving and its reader taking it up, as the rows lane
//!   takes a watch's answer: the allocations of the transition that holds it stay those of one
//!   row whatever `n` is, the bytes lent; the take-up decodes every row whole, and grows with the
//!   page, never faster (docs/spec/sync/pages.yaml, Watch).
//! - `scope`: a scope of `n` entries opening: the operations outstanding once its first pages are
//!   asked for are one read an entry, as Convex's client subscribes each query.
//! - `rows burst`: `n` held pages whose watches all answer twice in two transitions before any
//!   is taken up: the allocations to read every page's changed row and land it grow with the
//!   pages (at most 20x for 10x).
//! - `rows` and `answer`: one watched page of `n` rows with one row changed: the watch's
//!   arguments name nothing of its rows, and its answer carries every row whole, as a Convex
//!   query's result does (docs/spec/sync/pages.yaml, Watch); the turns that take the answer up
//!   decode the page whole, growing with it, never faster, and land its one changed row, which
//!   with the rest of the turn allocates within 1.2x as often as it did at `n`, and what the
//!   answer moved of the page's membership is named in bytes within 1.2x; their bytes
//!   allocated, and the decoding of the answer within them, grow with the page; the bytes the
//!   store writes for them stay within 2x, the changed row's alone (docs/spec/sync/pages.yaml,
//!   Unchanged).
//! - `dispatch`: the turn that sends a push while `n` mutations with large arguments are queued,
//!   and while each queued mutation wrote a row of `d` bytes: the bytes allocated grow with what
//!   the call carries (Convex's argument bound cuts it), never with what else is queued. The call
//!   names a row only by id, but each carried record keeps its decoded image for settlement: one
//!   copy of each row is the floor, so a byte of row data a carried record adds costs at most 1.6
//!   bytes allocated.
//! - `pending`: a pull answered with what remains pending while `n` pushed mutations are queued,
//!   each with its record unresolved: the entries the store's scans step onto and the allocations
//!   stay those of one pending mutation, whatever is pending.
//! - `acked`: the counter an identity read names while `n` pushed mutations are queued: the
//!   entries stepped stay those of the oldest one, whatever else is queued.
//! - `authenticate`: `n` held pages that all change while the session authenticates in place
//!   (docs/spec/sync/auth/switch.yaml, Paused): none is taken up before the identity read answers;
//!   an identity that keeps the store's partition takes every one up, and one that moves it ends
//!   the driver closed with none taken up. A count, held at `n` and `10n`. A push sent before the
//!   authentication is not sent again by a connection opened during it: an identity that moves
//!   the store sends it never, one that keeps it sends it once; the socket dropping during it
//!   opens one socket again and leaves the authentication's read waiting, the session kept. A
//!   mutation of the host's asked for before the new provider's token is in goes only after
//!   that token's `Authenticate`.
//! - `fenced`: the store moved to another partition under a session authenticating in place, an
//!   entry the application waits on scoped after it: no page is asked for on the wire, and the
//!   driver ends closed (docs/spec/sync/auth/partitions.yaml, Session).
//! - `remoteloss`: writes lost, misreported, stalled and applied twice (`remoteloss.rs`).
//! - `woken`: a file stored while the driver authenticates, is fenced, posts another file or
//!   backs off reaches the deployment once that phase ends (`remoteloss.rs`).
//! - `hosted`: `n` of the host's subscriptions to one deployment query of a few hundred rows, its
//!   result arriving once: the allocations, bytes allocated and peak bytes of the transition, and
//!   the bytes the driver keeps afterwards, stay those of one result whatever `n` is, and a
//!   subscriber joining late costs what an `Arc` costs, whatever the result holds.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use remote::driver::Part;
use remote::page::PageAnswer;
use remote::sync::{
    FunctionResult, LogLinesMessage, ServerMessage, StateModification, StateVersion, SyncClient,
    Timestamp, UdfPath,
};
use remote::{
    Command, DeploymentUrl, Effect, Input, Operations, RemoteConfig, RemoteDriver, RemoteScope,
    RemoteSubscription,
};
use storage::{
    AuthoritativeRow, EmbeddedStore, Epoch, RunEffects, RunFinish, RunPush, RunRoom, RunStart,
    RunWrite, StoreSchema, Value,
};
use value::Object;

use super::names::Driven;
use crate::HEAP;
use crate::fixture::device::schema;

/// The partition a deployment's signed-out identity answer names, which the gates' stores open in.
pub const SIGNED_OUT: &str = "unauthenticated";

#[expect(
    clippy::arc_with_non_send_sync,
    reason = "the store's held fields share their runs by `Rc`; a gate reaches its store on one thread"
)]
pub fn store(dir: &Path, name: &str) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
    let path = dir.join(name);
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let store_path = path.join("store").to_string_lossy().into_owned();
    let inputs =
        crate::fixture::inputs::Inputs::open(&store_path).map_err(|error| error.to_string())?;
    let mut entropy = value::Entropy::new(inputs.entropy);
    let store = EmbeddedStore::open(
        &store_path,
        "",
        SIGNED_OUT,
        entropy.read(),
        crate::KEY,
        value::Time::ZERO,
    )
    .map_err(|error| error.to_string())?;
    Ok((Arc::new(store), entropy))
}

/// A store as a host hands the driver one: its setup laid out for the bench schema
/// (docs/spec/storage/migration.md, Setup).
pub(super) fn laid(dir: &Path, name: &str) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
    let (store, entropy) = store(dir, name)?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    Ok((store, entropy))
}

/// Lays `store` out for `schema` as one that has read its epoch: a store sends no push
/// before an identity read names one (docs/spec/sync/reset.md, Pushed).
pub fn prepare(store: &EmbeddedStore, schema: &StoreSchema) -> Result<(), storage::StorageError> {
    store.migration().prepare(schema)?;
    store.deployment().epoch_write(&Epoch::Before)
}

pub fn open(
    store: Arc<EmbeddedStore>,
    entropy: value::Entropy,
    operations: Operations,
) -> Result<Driven, String> {
    let config = RemoteConfig::new(
        DeploymentUrl::parse("http://127.0.0.1:9").map_err(|error| error.to_string())?,
    );
    RemoteDriver::open(
        config,
        Arc::clone(&store),
        entropy,
        value::Time::ZERO,
        operations,
        0,
        false,
    )
    .map(|driver| Driven::new(driver, store))
    .map_err(|error| error.to_string())
}

/// Connects the socket `driver` opened for: the socket, and the frame that answers its opening
/// identity read signed out.
pub fn connecting(driver: &mut Driven) -> Result<(u32, String, Vec<Effect>), String> {
    let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
    driver.input(
        value::Time::ZERO,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    let flight = driver.effects();
    let (query, version) = identity_read(&flight).ok_or("the session read no identity")?;
    Ok((socket, moved_identity(query, version, false), flight))
}

/// [`connecting`], the identity answered: the session attached, as a core's start leaves it,
/// and every effect since the socket opened, its first flight among them.
fn attached(driver: &mut Driven) -> Result<(u32, Vec<Effect>), String> {
    let (socket, identity, mut effects) = connecting(driver)?;
    driver.input(
        value::Time::ZERO,
        Input::Frame {
            socket,
            text: &identity,
        },
    );
    effects.extend(driver.effects());
    Ok((socket, effects))
}

/// [`attached`], its socket then lost: the socket the driver opens next, not yet connected, on
/// which it sends again what the lost one left unanswered.
fn reconnecting(driver: &mut Driven) -> Result<u32, String> {
    let (socket, _) = attached(driver)?;
    driver.input(
        value::Time::ZERO,
        Input::Closed {
            socket,
            reason: "lost".to_owned(),
            code: None,
        },
    );
    if let Some(now) = driver
        .wake()
        .and_then(|wake| value::Time::decode(wake.at, wake.at))
    {
        driver.due(now);
    }
    connected(&driver.effects()).ok_or_else(|| "the driver did not connect again".to_owned())
}

/// The socket the driver's last `Connect` named.
pub fn connected(effects: &[Effect]) -> Option<u32> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Connect { socket, .. } => Some(*socket),
        _ => None,
    })
}

/// What `n` sessions leave: the operations outstanding, the driver's live bytes, the
/// allocations the last session's inputs took, and the stale completions dropped.
fn sessions(dir: &Path, n: usize) -> Result<(usize, i64, u64, usize), String> {
    let (store, mut entropy) = laid(dir, &format!("sessions-{n}"))?;
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let mut socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
    let before = HEAP.thread().live;
    let mut last = 0;
    for _ in 0..n {
        let (usage, next) = HEAP.measure(|| {
            driver.input(
                value::Time::ZERO,
                Input::Connected {
                    socket,
                    result: Ok(()),
                },
            );
            driver.input(
                value::Time::ZERO,
                Input::Frame {
                    socket: 0,
                    text: "{\"type\":\"Ping\"}",
                },
            );
            driver.input(
                value::Time::ZERO,
                Input::Closed {
                    socket,
                    reason: "lost".to_owned(),
                    code: None,
                },
            );
            if let Some(now) = driver
                .wake()
                .and_then(|wake| value::Time::decode(wake.at, wake.at))
            {
                driver.due(now);
            }
            connected(&driver.effects())
        });
        socket = next.ok_or("the driver did not connect again")?;
        last = usage.blocks;
    }
    let live = HEAP.thread().live - before;
    Ok((driver.outstanding(), live, last, driver.stale()))
}

/// The operations outstanding once a scope of `n` entries asked for its first page.
fn scope(dir: &Path, n: usize) -> Result<usize, String> {
    let (store, mut entropy) = laid(dir, &format!("scope-{n}"))?;
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    joined(&mut driver, n)?;
    driver.effects();
    Ok(driver.outstanding())
}

/// Queues one pushed mutation that inserts a row, its arguments naming `unresolved`, a local row
/// no hosted id maps, when it is given.
pub fn queue(
    store: &EmbeddedStore,
    mutation_id: &str,
    unresolved: Option<&str>,
) -> Result<(), storage::StorageError> {
    let mut row = Object::new();
    row.insert("body", Value::String("x".to_owned()));
    inserting(store, mutation_id, unresolved, row)
}

/// [`queue`] under [`tagging`]'s schema, whose `notes` require their held `tags`, as Convex
/// refuses an insert that leaves out a required field.
pub fn queue_tagged(store: &EmbeddedStore, mutation_id: &str) -> Result<(), storage::StorageError> {
    let mut row = Object::new();
    row.insert("body", Value::String("x".to_owned()));
    row.insert("tags", Value::Array(Vec::new()));
    inserting(store, mutation_id, None, row)
}

/// [`queue`], inserting `row`.
pub fn inserting(
    store: &EmbeddedStore,
    mutation_id: &str,
    unresolved: Option<&str>,
    row: Object,
) -> Result<(), storage::StorageError> {
    let mut args = Object::new();
    if let Some(id) = unresolved {
        args.insert("id", Value::String(id.to_owned()));
    }
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(args)),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation_id.to_owned(),
            function: "notes:add".to_owned(),
            id_paths: unresolved.map(|_| "/id".to_owned()).into_iter().collect(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    store.run().write(
        &RunWrite::Insert {
            table: "notes".to_owned(),
            id: crate::fixture::minted("notes", 0),
            root: true,
        },
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
            audience: None,
        },
        &Value::Object(row).encode(),
    )?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

/// A driver whose socket is connected.
pub fn linked(
    store: Arc<EmbeddedStore>,
    entropy: value::Entropy,
) -> Result<(Driven, u32, Vec<Effect>), String> {
    scoped(store, entropy, Vec::new())
}

pub fn listed() -> Arc<RemoteSubscription> {
    Arc::new(RemoteSubscription {
        pull_fn: "notes:list".into(),
        pull_args: Value::Object(Object::new()),
        result_cache_key: "notes:list".into(),
        cursor: None,
        end: None,
    })
}

/// docs/spec/sync/pages.yaml, `CatchUp`
pub fn scoped(
    store: Arc<EmbeddedStore>,
    mut entropy: value::Entropy,
    hold: Vec<Arc<RemoteSubscription>>,
) -> Result<(Driven, u32, Vec<Effect>), String> {
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    if !hold.is_empty() {
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 0,
                command: Command::Scope(RemoteScope {
                    hold,
                    leave: Vec::new(),
                }),
            },
        );
    }
    let (socket, effects) = attached(&mut driver)?;
    Ok((driver, socket, effects))
}

/// The id of the mutation the driver last put on the wire.
pub fn requested(effects: &[Effect]) -> Option<u64> {
    effects.iter().rev().find_map(|effect| {
        let Effect::Send { frame, .. } = effect else {
            return None;
        };
        let frame: serde_json::Value = serde_json::from_str(frame).ok()?;
        if frame["type"] != "Mutation" {
            return None;
        }
        frame["requestId"].as_u64()
    })
}

/// The bytes of a pushed mutation's arguments in `dispatch: large envelopes`: a call carries about
/// fifteen of them within Convex's argument bound.
const ENVELOPE_ARGS: usize = 1 << 20;

/// The bytes of the row each pushed mutation inserts in `dispatch: a row's size`.
const ROW_BYTES: usize = 16 << 10;

/// Queues `n` pushed mutations, each with arguments of `args` bytes and inserting its own row,
/// its merge field written and a plain field of `row` bytes.
pub(super) fn queued(
    store: &EmbeddedStore,
    schema: &StoreSchema,
    (n, args, row): (usize, usize, usize),
) -> Result<(), String> {
    (|| {
        prepare(store, schema)?;
        let room = RunRoom {
            read: usize::MAX,
            written: usize::MAX,
            audience: None,
        };
        for at in 0..n {
            let mut call = Object::new();
            call.insert("blob", Value::String("a".repeat(args)));
            store.run().start(RunStart {
                device: false,
                args: Some(Value::Object(call)),
                call: None,
                push: Some(RunPush {
                    mutation_id: format!("c{at}"),
                    function: "notes:add".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                    handed: storage::Handed::Unnamed,
                    declared: Vec::new(),
                    parked: false,
                }),
            })?;
            let table = "notes";
            let mut fields = Object::new();
            fields.insert("body", Value::String("b".to_owned()));
            fields.insert("plain", Value::String("p".repeat(row)));
            store.run().write(
                &RunWrite::Insert {
                    table: table.to_owned(),
                    id: crate::fixture::minted(table, at),
                    root: true,
                },
                room,
                &Value::Object(fields).encode(),
            )?;
            store.run().finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })?;
        }
        Ok::<_, storage::StorageError>(())
    })()
    .map_err(|error| error.to_string())
}

/// The bytes allocated by the turn that connects while `n` pushed mutations are queued, each with
/// arguments of `args` bytes and inserting its own row with a plain field of `row` bytes, every
/// one sendable, and the records its call carried.
fn carried(dir: &Path, n: usize, args: usize, row: usize) -> Result<(u64, u64), String> {
    let (store, mut entropy) = store(dir, &format!("carried-{n}-{args}-{row}"))?;
    queued(&store, &schema(), (n, args, row))?;
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let socket = reconnecting(&mut driver)?;
    bench_trace::phased();
    let (usage, ()) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Connected {
                socket,
                result: Ok(()),
            },
        );
    });
    let phases = bench_trace::phases::take();
    let records = driver
        .effects()
        .iter()
        .find_map(|effect| {
            let Effect::Send { frame, .. } = effect else {
                return None;
            };
            let frame: serde_json::Value = serde_json::from_str(frame).ok()?;
            frame["args"][0]["request"]["records"]
                .as_array()
                .map(Vec::len)
        })
        .ok_or("the connecting turn sent no push")?;
    println!(
        "driver: dispatch of {n} queued ({args} B arguments, {row} B row): {records} carried, {} B allocated, {} allocations",
        usage.allocated, usage.blocks
    );
    for (phase, [entries, blocks, bytes]) in &phases {
        println!(
            "driver: dispatch of {n} queued ({args} B arguments, {row} B row): phase {phase}: {entries} entries, {blocks} allocations, {bytes} bytes allocated"
        );
    }
    Ok((usage.allocated, u64::try_from(records).unwrap_or(u64::MAX)))
}

/// `bench-driver scale resident`: the held subscriptions' resident row alone.
pub fn resident() -> ExitCode {
    let dir = std::env::temp_dir().join(format!("remote-resident-{}", std::process::id()));
    let ran = residents(&dir);
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            println!("resident: {error}");
            ExitCode::FAILURE
        }
    }
}

/// A sync timestamp as the endpoint spells it: its eight little-endian bytes in base64.
/// docs/spec/sync/status.yaml, Hosted: the `trace` a push call's answer carries, one that spent
/// nothing.
pub const TRACE: &str = r#""trace":{"segments":[],"read":0,"written":0,"contexts":0}"#;

/// The request a query set's `add` carries: an `embedded:pull`'s, or a page read's with its query
/// and arguments beside it as the pull carried them (docs/spec/sync/pages.yaml, Transport).
#[must_use]
pub fn request(add: &serde_json::Value) -> serde_json::Value {
    let args = &add["args"][0];
    let Some(query) = add["udfPath"]
        .as_str()
        .and_then(|path| path.strip_prefix("_embedded/read/"))
    else {
        return args["request"].clone();
    };
    let mut request = args["embeddedRead"].clone();
    let named = if request["kind"] == "open" {
        "functionName"
    } else {
        "query"
    };
    request[named] = query.into();
    request["args"] = args["args"].clone();
    request
}

/// `answer`, a page answer, as a read answers it: in one chunk, its lists whole and its result
/// as Convex JSON text (docs/spec/sync/pages.yaml, Chunked).
#[must_use]
pub fn chunked(answer: &str) -> String {
    serde_json::json!({ "text": texted(answer) }).to_string()
}

/// `answer`, a page answer, as a read's chunks spell it: its lists whole and its result as Convex
/// JSON text (docs/spec/sync/pages.yaml, Chunked).
#[must_use]
pub fn texted(answer: &str) -> String {
    let Ok(mut page) = serde_json::from_str::<serde_json::Value>(answer) else {
        return answer.to_owned();
    };
    for name in ["changes", "files"] {
        if page.get(name).is_some() {
            page[name] = serde_json::Value::Array(items(&page, name));
        }
    }
    if let Some(result) = page.get("result").map(serde_json::Value::to_string) {
        page["result"] = result.into();
    }
    page.to_string()
}

pub fn timestamp(ts: u64) -> String {
    base64(&ts.to_le_bytes())
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` in base64, as Convex's JSON spells bytes (`{"$bytes": ...}`) and timestamps.
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let word = chunk.iter().enumerate().fold(0_u32, |word, (at, byte)| {
            word | u32::from(*byte) << (16 - 8 * at)
        });
        for at in 0..=chunk.len() {
            out.push(char::from(DIGITS[(word >> (18 - 6 * at) & 63) as usize]));
        }
        for _ in chunk.len() + 1..4 {
            out.push('=');
        }
    }
    out
}

/// `text`, base64, read back to its bytes.
pub fn unbase64(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut word, mut bits) = (0_u32, 0);
    for digit in text
        .bytes()
        .filter_map(|byte| DIGITS.iter().position(|at| *at == byte))
    {
        word = word << 6 | u32::try_from(digit).unwrap_or(0);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from(word >> bits & 0xff).unwrap_or(0));
            word &= (1 << bits) - 1;
        }
    }
    out
}

/// The items of the list `name` of `page`, which goes in pages of at most Convex's 8,192 items an
/// array (docs/spec/sync/pages.yaml, Lean).
pub fn items(page: &serde_json::Value, name: &str) -> Vec<serde_json::Value> {
    page[name]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_array)
        .flatten()
        .cloned()
        .collect()
}

/// `page` with what changed in it taken in: the rows it removed gone, each row it carries put,
/// and its part when it carries one.
fn merged(page: &mut serde_json::Value, changed: &serde_json::Value) {
    let named = |row: &serde_json::Value| (row["table"].clone(), row["rowId"].clone());
    let gone = changed["removed"]
        .as_array()
        .into_iter()
        .flatten()
        .map(named)
        .collect::<Vec<_>>();
    let mut rows = items(page, "changes");
    rows.retain(|row| !gone.contains(&named(row)));
    for change in items(changed, "changes") {
        match rows.iter_mut().find(|row| named(row) == named(&change)) {
            Some(row) => *row = change,
            None => rows.push(change),
        }
    }
    page["changes"] = serde_json::json!([rows]);
    if let Some(files) = changed.get("files") {
        page["files"] = files.clone();
    }
    if changed.get("result").is_some() {
        for name in [
            "result",
            "resultRows",
            "resultKeys",
            "resultItems",
            "withheld",
        ] {
            match changed.get(name) {
                Some(value) => page[name] = value.clone(),
                None => {
                    if let Some(page) = page.as_object_mut() {
                        page.remove(name);
                    }
                }
            }
        }
    }
}

/// Each page a deployment holds as it reads now, every row whole, by page id.
pub type Pages = BTreeMap<String, serde_json::Value>;

/// A deployment for the rows lane: it answers the driver's frames as the sync endpoint does, one
/// page of one row per scope entry, and later changes every page whose watch it answers in one
/// transition.
pub struct Deployment {
    pub(super) driver: Driven,
    /// The driver's store, read beside it.
    pub store: Arc<EmbeddedStore>,
    pub(super) socket: u32,
    pub version: (u32, u64),
    /// Each page read (an open, a watch or a re-run, all `kind: "open"`) and the page it reads.
    pub watching: Vec<(u64, String)>,
    pub(super) reads: BTreeMap<u64, serde_json::Value>,
    pages: Pages,
    /// The session's `embedded:pull identity` read, once it asks.
    pub identity: Option<u64>,
    /// The gate's own `Authenticate` calls, whose identity reads it answers itself: the read a
    /// driver opens with is answered as it is asked, keeping the store's partition.
    authenticates: usize,
    /// The changes a watch answered with its page whole.
    pub fetches: usize,
    /// The fields each `open` named.
    opened: Vec<usize>,
    /// The console lines every answer's run writes, and how many have been printed.
    pub lines: Vec<String>,
    pub printed: usize,
    /// Each printed answer's lines with the client they route to.
    pub logged: Vec<(remote::Route, remote::sync::Logged)>,
    /// Each query the driver reported refused, by its cache key, in order.
    pub refused: Vec<String>,
    /// Each diagnostic the driver's ticks reported, in order.
    pub causes: Vec<remote::RemoteMutationCause>,
    /// Each row the driver's ticks reported changed, by its local id, in order.
    pub rows: Vec<String>,
    /// The `rejected` revisions the driver's ticks reported kept.
    pub revisions: usize,
    /// Each revision the driver's ticks reported, by its archived id.
    pub revised: Vec<String>,
    /// The revisions a tick reported beside a change of the row they were kept of: the row
    /// rendered without the refused record in the turn that kept it.
    pub rendered: usize,
    /// The pushes on the wire, answered only by `commit`.
    pub pushes: Vec<u64>,
    /// The records each push the driver sent carried, in order.
    pub carried: Vec<usize>,
    /// The driver's last pending counts.
    pub pending: Option<remote::RemoteWork>,
    /// The pages whose open or re-run was answered, in order.
    pub answered: Vec<String>,
    /// The bytes of the last page read's arguments.
    fetched: usize,
    pub added: usize,
    pub removed: usize,
    pub opens: usize,
    pub blocks: u64,
    pub allocated: u64,
    /// The rows the driver's ticks applied, settled rows released among them.
    pub applied: usize,
    pub wide: usize,
    pub results: usize,
    pub mints: BTreeMap<String, String>,
    pub feeds: Vec<String>,
    /// The ends the driver reported.
    pub ended: usize,
    /// The code of the failure the driver last ended with.
    pub exit: Option<&'static str>,
    /// The reconnect clock's fires [`Self::retry`] and [`Self::reopen`] played.
    pub clocked: usize,
    /// The body the pages it opens carry.
    pub body: Body,
    /// The held fields' reads open, each with its request.
    pub held: BTreeMap<u64, serde_json::Value>,
    /// The answer a markers read the driver adds is given at once; none leaves it unanswered for
    /// the transition a gate plays, as a follow is.
    pub markers: Option<&'static str>,
    /// The request of each push the driver sent, in order.
    pub requests: Vec<serde_json::Value>,
    /// The op of each GET of a hosted file the driver asked, in order.
    pub downloads: Vec<u32>,
    /// The most reads one `_embedded/keyrings:reads` run answers, as one whose next read would not
    /// fit the transaction's limits answers (docs/spec/sync/remote.yaml, Keyrings).
    pub cut: Option<usize>,
    /// The keys each live `_embedded/keyrings:reads` subscription asks.
    pub keyed: BTreeMap<u64, Vec<String>>,
    /// Whether a page read stands unanswered until a transition a gate plays answers it.
    pub withheld: bool,
}

/// The kind of the body a [`Deployment`]'s pages carry.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Body {
    Text,
    Logged,
}

impl Deployment {
    /// Lets go of what the harness keeps of the deployment's side (its pages, the reads it was
    /// asked, the answers and requests it logged), so what stays live is the device's alone.
    pub fn shed(&mut self) {
        drop((
            std::mem::take(&mut self.watching),
            std::mem::take(&mut self.reads),
            std::mem::take(&mut self.pages),
            std::mem::take(&mut self.opened),
            std::mem::take(&mut self.lines),
            std::mem::take(&mut self.logged),
            std::mem::take(&mut self.pushes),
            std::mem::take(&mut self.carried),
            std::mem::take(&mut self.answered),
            std::mem::take(&mut self.refused),
            std::mem::take(&mut self.mints),
        ));
        drop((
            std::mem::take(&mut self.feeds),
            std::mem::take(&mut self.held),
            std::mem::take(&mut self.requests),
        ));
    }

    pub fn retire(self) -> Operations {
        self.driver.retire()
    }

    /// The store stage the driver's GET `op` writes into, while the driver holds it.
    #[must_use]
    pub fn stage(&self, op: u32) -> Option<u64> {
        self.driver.operations().stage(op)
    }

    /// A deployment answering `driver`, whose socket `socket` it has yet to connect.
    pub fn new(driver: Driven, store: Arc<EmbeddedStore>, socket: u32) -> Self {
        Self {
            driver,
            store,
            socket,
            version: (0, 0),
            watching: Vec::new(),
            reads: BTreeMap::new(),
            pages: BTreeMap::new(),
            identity: None,
            authenticates: 0,
            fetches: 0,
            opened: Vec::new(),
            lines: Vec::new(),
            printed: 0,
            logged: Vec::new(),
            refused: Vec::new(),
            causes: Vec::new(),
            rows: Vec::new(),
            revisions: 0,
            revised: Vec::new(),
            rendered: 0,
            pushes: Vec::new(),
            carried: Vec::new(),
            pending: None,
            answered: Vec::new(),
            fetched: 0,
            added: 0,
            removed: 0,
            opens: 0,
            blocks: 0,
            allocated: 0,
            applied: 0,
            wide: 1,
            results: 0,
            mints: BTreeMap::new(),
            feeds: Vec::new(),
            ended: 0,
            exit: None,
            clocked: 0,
            body: Body::Text,
            held: BTreeMap::new(),
            markers: Some("{}"),
            requests: Vec::new(),
            downloads: Vec::new(),
            cut: None,
            keyed: BTreeMap::new(),
            withheld: false,
        }
    }

    /// The page read that watches the page `id` now.
    pub fn watch(&self, id: &str) -> Option<u64> {
        self.watching
            .iter()
            .rev()
            .find(|(_, page)| page == id)
            .map(|(query, _)| *query)
    }

    pub fn stall(&self) -> String {
        self.driver.stall()
    }

    /// The held fields' pairs the driver took from page answers.
    pub fn paged(&self) -> u64 {
        self.driver.paged()
    }

    /// The chunk answers the driver held back for a copy's rows, and those still held back.
    pub fn deferred(&self) -> (u64, usize) {
        self.driver.deferred()
    }

    pub fn discard(&mut self, page_id: &str) -> Result<(), String> {
        self.driver
            .discard(page_id)
            .map_err(|error| error.to_string())
    }

    /// The store and the pages as they read now, the driver closed, for a store opened again.
    pub fn close(self) -> (Arc<EmbeddedStore>, Pages) {
        (self.store, self.pages)
    }

    /// The deployment answering with `pages` as they read now.
    #[must_use]
    pub fn holding(mut self, pages: Pages) -> Self {
        self.pages = pages;
        self
    }

    /// Notes the identity read `query`, and answers the one the driver opened with for the
    /// partition the store stands in.
    fn identified(&mut self, query: u64) -> Option<(u64, String)> {
        self.identity = Some(query);
        if self.authenticates > 0 {
            return None;
        }
        let key = self.store.standing().key();
        if key == SIGNED_OUT {
            return Some((query, signed_out()));
        }
        Some((
            query,
            format!(
                r#"{{"contractId":"{}","identityKey":"{key}","identity":{{"tokenIdentifier":"{key}"}},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
                storage::CURRENT_WIRE_CONTRACT_ID
            ),
        ))
    }

    /// The keyring reads `reads` handed to the driver as the core's keys want them, `reloaded`
    /// when those keys were loaded afresh since they last asked.
    pub fn keyrings(&mut self, reads: BTreeMap<String, remote::KeyringRead>, reloaded: bool) {
        self.driver
            .keyrings(value::Time::ZERO, whole(reads), Vec::new(), reloaded);
    }

    /// `appends` handed to the driver as the core's keys hand it their appends.
    pub fn append(&mut self, appends: Vec<remote::KeyringAppend>) {
        self.driver.keyrings(
            value::Time::ZERO,
            remote::KeyringReads::default(),
            appends,
            false,
        );
    }

    /// The driver ended as its host ends one that panicked (docs/spec/sync/remote.yaml, Ended).
    pub fn end(&mut self) {
        self.driver
            .panicked(remote::RemoteExit::panic(&"ended", None));
    }

    /// Every keyring answer the driver gave since the core last took them.
    pub fn keyring_answers(&mut self) -> Vec<remote::KeyringAnswer> {
        self.driver.keyring_answers()
    }

    /// `input` given to the driver, its allocations counted as a frame's are.
    pub fn input(&mut self, input: Input<'_>) {
        self.authenticates += usize::from(matches!(
            input,
            Input::Call {
                command: Command::Authenticate { .. },
                ..
            }
        ));
        let (usage, ()) = HEAP.measure(|| self.driver.input(value::Time::ZERO, input));
        self.blocks += usage.blocks;
        self.allocated += usage.allocated;
    }

    pub fn feed(&mut self, text: &str) {
        let (usage, ()) = HEAP.measure(|| {
            self.driver.input(
                value::Time::ZERO,
                Input::Frame {
                    socket: self.socket,
                    text,
                },
            );
        });
        self.blocks += usage.blocks;
        self.allocated += usage.allocated;
    }

    /// What the page read `query` answers once `answer`, what changed in its page, is taken in:
    /// the page whole as it reads now (docs/spec/sync/pages.yaml, Watch); any other answer as it
    /// is.
    fn spanning(&mut self, query: u64, answer: &str) -> String {
        let (Some((_, id)), true) = (
            self.watching.iter().find(|(span, _)| *span == query),
            self.reads.contains_key(&query),
        ) else {
            return answer.to_owned();
        };
        let Ok(changed) = serde_json::from_str::<serde_json::Value>(answer) else {
            return answer.to_owned();
        };
        let Some(page) = self
            .pages
            .get_mut(id)
            .filter(|_| changed.get("pageId").is_some())
        else {
            return answer.to_owned();
        };
        merged(page, &changed);
        self.fetches += 1;
        page.to_string()
    }

    /// docs/spec/fields/lineage.yaml, Inline: each page row this deployment's replay inserted
    /// under a minted id names that id as its lineage, as the deployment's rows carry it.
    fn lineaged(&self, answer: &str) -> String {
        fn name(value: &mut serde_json::Value, lineages: &BTreeMap<&str, &str>) {
            match value {
                serde_json::Value::Object(fields) => {
                    let lineage = fields
                        .get("rowId")
                        .and_then(serde_json::Value::as_str)
                        .filter(|_| fields.contains_key("fields"))
                        .and_then(|row| lineages.get(row));
                    if let Some(lineage) = lineage {
                        let lineage = serde_json::Value::String((*lineage).to_owned());
                        fields.insert("lineage".to_owned(), lineage);
                    }
                    for inner in fields.values_mut() {
                        name(inner, lineages);
                    }
                }
                serde_json::Value::Array(items) => {
                    for inner in items {
                        name(inner, lineages);
                    }
                }
                _ => {}
            }
        }
        if self.mints.is_empty() {
            return answer.to_owned();
        }
        let Ok(mut value) = serde_json::from_str::<serde_json::Value>(answer) else {
            return answer.to_owned();
        };
        let lineages = self
            .mints
            .iter()
            .map(|(minted, hosted)| (hosted.as_str(), minted.as_str()))
            .collect();
        name(&mut value, &lineages);
        value.to_string()
    }

    /// Holds `page`, an open's or a re-run's page answer, as the page `at` reads now.
    pub fn keep(&mut self, at: usize, page: &str) {
        if let Ok(page) = serde_json::from_str(page) {
            self.pages.insert(format!("pg{at}"), page);
        }
    }

    pub fn transition(&mut self, query_set: u32, updates: &[(u64, String)]) {
        self.transition_to(query_set, updates, self.version.1 + 1);
    }

    /// A transition ending at the deployment time `end`.
    pub fn transition_to(&mut self, query_set: u32, updates: &[(u64, String)], end: u64) {
        let (set, ts) = self.version;
        let lines = serde_json::to_string(&self.lines).unwrap_or_else(|_| "[]".to_owned());
        let modifications = updates
            .iter()
            .map(|(query, value)| {
                let spanned = self.spanning(*query, value);
                let value = self.lineaged(&spanned);
                let value = if self.reads.contains_key(query) {
                    chunked(&value)
                } else {
                    value
                };
                format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":{lines}}}"#
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{query_set},"identity":0,"ts":"{}"}},"modifications":[{modifications}]}}"#,
            timestamp(ts),
            timestamp(end)
        );
        self.version = (query_set, end);
        self.feed(&text);
    }

    /// An open's page, or what changed in the page `page_id`; either carries its result, the one
    /// row, whole.
    pub fn page(page_id: Option<&str>, at: usize, hash: &str, body: &str) -> String {
        Self::framed(page_id, at, hash, &format!(r#""{body}""#))
    }

    /// [`Self::page`], its body of [`Self::body`]'s kind.
    pub fn bodied(&self, page_id: Option<&str>, at: usize, hash: &str, body: &str) -> String {
        match self.body {
            Body::Text => Self::page(page_id, at, hash, body),
            Body::Logged => Self::framed(page_id, at, hash, &format!(r#"[{{"text":"{body}"}}]"#)),
        }
    }

    fn framed(page_id: Option<&str>, at: usize, hash: &str, body: &str) -> String {
        let named = page_id.map_or_else(String::new, |id| {
            format!(r#""pageId":"{id}","removed":[],"#)
        });
        format!(
            r#"{{{named}"changes":[[{{"table":"notes","rowId":"r{at}","fields":{{"body":{body}}}}}]],"files":[],"result":{{"page":[null],"isDone":true,"continueCursor":"{hash}{at}"}},"resultRows":[{{"path":"/page/0","table":"notes","rowId":"r{at}"}}]}}"#
        )
    }

    pub fn wide(at: usize, rows: usize, hash: &str, changed: Option<usize>) -> String {
        let id = |at_row: usize| {
            if at_row == 0 {
                format!("r{at}")
            } else {
                format!("r{at}x{at_row}")
            }
        };
        let list =
            |item: &dyn Fn(usize) -> String| (0..rows).map(item).collect::<Vec<_>>().join(",");
        let carried = list(&|at_row| {
            let title = if changed == Some(at_row) {
                "changed"
            } else {
                "x"
            };
            format!(
                r#"{{"table":"notes","rowId":"{}","fields":{{"body":"x","title":"{title}"}}}}"#,
                id(at_row)
            )
        });
        let result = list(&|_| "null".to_owned());
        let listed = list(&|at_row| {
            format!(
                r#"{{"path":"/page/{at_row}","table":"notes","rowId":"{}"}}"#,
                id(at_row)
            )
        });
        format!(
            r#"{{"changes":[[{carried}]],"files":[],"result":{{"page":[{result}],"isDone":true,"continueCursor":"{hash}{at}"}},"resultRows":[{listed}]}}"#
        )
    }

    pub fn hold_page(&mut self, at: usize, page: &str) {
        self.keep(at, page);
    }

    /// The socket lost and opened again, as the deployment's queries start over on it.
    pub fn reconnect(&mut self) -> Result<(), String> {
        self.reopen()?;
        self.drain()
    }

    /// As [`Self::reconnect`], leaving what the driver sends on the new socket unread.
    pub fn reopen(&mut self) -> Result<(), String> {
        self.driver.input(
            value::Time::ZERO,
            Input::Closed {
                socket: self.socket,
                reason: "lost".to_owned(),
                code: None,
            },
        );
        if let Some(wake) = self.driver.wake() {
            self.clocked += usize::from(wake.cause == remote::Cause::Reconnect);
            if let Some(now) = value::Time::decode(wake.at, wake.at) {
                self.driver.due(now);
            }
        }
        self.socket =
            connected(&self.driver.effects()).ok_or("the driver did not connect again")?;
        self.version = (0, 0);
        self.watching.clear();
        self.reads.clear();
        self.input(Input::Connected {
            socket: self.socket,
            result: Ok(()),
        });
        Ok(())
    }

    /// The reconnect clock fires, if the driver waits on it.
    pub fn retry(&mut self) {
        if let Some(now) = self
            .driver
            .wake()
            .filter(|wake| wake.cause == remote::Cause::Reconnect)
            .and_then(|wake| value::Time::decode(wake.at, wake.at))
        {
            self.clocked += 1;
            self.driver.due(now);
        }
    }

    /// Answers every push on the wire with `record`, committed at the next transition's time.
    pub fn commit(&mut self, record: &str) {
        self.commit_at(record, self.version.1 + 1);
    }

    /// Answers every push on the wire with `record`, committed at `at`.
    pub fn commit_at(&mut self, record: &str, at: u64) {
        for request in std::mem::take(&mut self.pushes) {
            self.feed(&format!(
                r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{record}],{TRACE}}},"ts":"{}"}}"#,
                timestamp(at)
            ));
        }
    }

    pub fn drain(&mut self) -> Result<(), String> {
        loop {
            let frames = self.sent();
            if frames.is_empty() {
                return Ok(());
            }
            self.reply(&frames)?;
        }
    }

    pub fn sent(&mut self) -> Vec<String> {
        let effects = self.driver.effects();
        let mut frames = Vec::new();
        for effect in effects {
            match effect {
                Effect::Send { frame, .. } => frames.push(frame),
                Effect::Tick(tick) if tick.pending.is_some() => {
                    self.caused(&tick);
                    self.refused(&tick);
                    self.revisions += Self::revisions(&tick);
                    self.revised(&tick);
                    self.results += Self::results(&tick);
                    self.applied += tick.rows_applied;
                    self.pending = tick.pending;
                }
                Effect::Log { route, logged } => {
                    self.printed += logged.lines.len();
                    self.logged.push((route, logged));
                }
                Effect::Ended(ended) => {
                    self.ended += 1;
                    self.exit = ended.err().map(|exit| exit.code);
                }
                Effect::Download { op, .. } => self.downloads.push(op),
                Effect::Tick(tick) => {
                    self.caused(&tick);
                    self.refused(&tick);
                    self.revisions += Self::revisions(&tick);
                    self.revised(&tick);
                    self.results += Self::results(&tick);
                    self.applied += tick.rows_applied;
                }
                _ => {}
            }
        }
        frames
    }

    fn caused(&mut self, tick: &remote::RemoteTick) {
        for event in &tick.events {
            match event {
                remote::TickEvent::Diagnostic(cause) => self.causes.push(cause.clone()),
                remote::TickEvent::Row(row) => self.rows.push(row.id.clone()),
                _ => {}
            }
        }
    }

    fn revised(&mut self, tick: &remote::RemoteTick) {
        for event in &tick.events {
            let remote::TickEvent::Revision(revision, _) = event else {
                continue;
            };
            self.revised.push(revision.archived_rev_id.clone());
            let shown = tick.events.iter().any(|event| {
                matches!(event, remote::TickEvent::Row(row)
                    if row.table == revision.table && row.id == revision.local_document_id)
            });
            self.rendered += usize::from(shown);
        }
    }

    pub fn reply(&mut self, frames: &[String]) -> Result<(), String> {
        for frame in frames {
            let frame: serde_json::Value =
                serde_json::from_str(frame).map_err(|e| e.to_string())?;
            self.added += frame["modifications"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|add| {
                    add["type"] == "Add"
                        && !matches!(request(add)["kind"].as_str(), Some("identity" | "contract"))
                })
                .count();
            self.removed += frame["modifications"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|modification| modification["type"] == "Remove")
                .count();
            self.answer(&frame);
        }
        Ok(())
    }

    /// The page the open `open` reads, as the deployment holds it, or a fresh one the first time
    /// it is asked (docs/spec/sync/pages.yaml, Watch).
    fn opened(&mut self, open: &serde_json::Value, hash: &str) -> (String, String) {
        let at = open["args"]["n"].as_u64().unwrap_or(0);
        let at = usize::try_from(at).unwrap_or(0);
        let id = format!("pg{at}");
        self.answered.push(id.clone());
        if let Some(page) = self.pages.get(&id) {
            return (id, page.to_string());
        }
        self.opens += 1;
        let page = if self.wide > 1 {
            Self::wide(at, self.wide, hash, None)
        } else {
            self.bodied(None, at, hash, "x")
        };
        self.keep(at, &page);
        (id, page)
    }

    pub(super) fn revisions(tick: &remote::RemoteTick) -> usize {
        tick.events
            .iter()
            .filter(|event| matches!(event, remote::TickEvent::Revision(..)))
            .count()
    }

    fn refused(&mut self, tick: &remote::RemoteTick) {
        self.refused
            .extend(tick.events.iter().filter_map(|event| match event {
                remote::TickEvent::Refusal(refusal) => Some(refusal.result_cache_key.clone()),
                _ => None,
            }));
    }

    /// A handler's refusal of a page's run.
    pub const REFUSED: &'static str = r#"{"refused":"no","code":"EMBEDDED_INVALID_ARGUMENT"}"#;

    fn results(tick: &remote::RemoteTick) -> usize {
        tick.events
            .iter()
            .filter(|event| matches!(event, remote::TickEvent::Result(_)))
            .count()
    }

    fn pushed(&mut self, frame: &serde_json::Value) {
        let request = &frame["args"][0]["request"];
        if request["kind"] == "open" {
            self.opened
                .push(request["fields"].as_array().map_or_default(Vec::len));
        }
        self.pushes.push(frame["requestId"].as_u64().unwrap_or(0));
        self.carried
            .push(request["records"].as_array().map_or_default(Vec::len));
        self.requests.push(request.clone());
    }

    /// The answer of the keyring reads the core's keys hold, each a `find`: no keyring of that
    /// name (docs/spec/sync/remote.yaml, Keyrings).
    fn keyring(&mut self, add: &serde_json::Value, query: u64) -> Option<(u64, String)> {
        (add["udfPath"] == "_embedded/keyrings:reads").then(|| {
            let reads = add["args"][0]["reads"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            self.keyed.insert(
                query,
                reads
                    .iter()
                    .filter_map(|read| read["key"].as_str().map(str::to_owned))
                    .collect(),
            );
            let answers: Vec<serde_json::Value> = reads
                .iter()
                .take(self.cut.unwrap_or(usize::MAX))
                .map(|read| serde_json::json!({ "key": read["key"], "value": [] }))
                .collect();
            (query, serde_json::Value::Array(answers).to_string())
        })
    }

    /// Whether a keyring batch holds a read keyed `fail:`, whose run fails the whole batch query
    /// as a read or byte limit inside one read does.
    fn failing(add: &serde_json::Value) -> bool {
        add["udfPath"] == "_embedded/keyrings:reads"
            && add["args"][0]["reads"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|read| {
                    read["key"]
                        .as_str()
                        .is_some_and(|key| key.starts_with("fail:"))
                })
    }

    /// The queries `failed` failed, in one transition after the current version.
    pub(super) fn failed(&mut self, failed: &[u64]) {
        if failed.is_empty() {
            return;
        }
        let (set, ts) = self.version;
        let modifications = failed
            .iter()
            .map(|query| {
                format!(
                    r#"{{"type":"QueryFailed","queryId":{query},"errorMessage":"Too many bytes read in a single function execution","logLines":[]}}"#
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{modifications}]}}"#,
            timestamp(ts),
            timestamp(ts + 1)
        );
        self.version = (set, ts + 1);
        self.feed(&text);
    }

    fn answer(&mut self, frame: &serde_json::Value) {
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = u32::try_from(frame["newVersion"].as_u64().unwrap_or(0)).unwrap_or(0);
                let mut updates = Vec::new();
                let mut failed = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    if add["type"] == "Remove" {
                        self.keyed.remove(&query);
                        self.watching.retain(|(watched, _)| *watched != query);
                        self.reads.remove(&query);
                        self.held.remove(&query);
                    }
                    if add["type"] != "Add" {
                        continue;
                    }
                    let request = &request(add);
                    match request["kind"].as_str() {
                        Some("open") => {
                            let (id, answer) = self.opened(request, "h");
                            self.fetched = request.to_string().len();
                            self.watching.push((query, id));
                            self.reads.insert(query, request.clone());
                            if !self.withheld {
                                updates.push((query, answer));
                            }
                        }
                        Some("identity") => updates.extend(self.identified(query)),
                        Some("markers") => {
                            self.held.insert(query, request.clone());
                            updates.extend(self.markers.map(|answer| (query, answer.to_owned())));
                        }
                        Some("follow" | "status" | "owed" | "tail") => {
                            self.held.insert(query, request.clone());
                        }
                        _ if Self::failing(add) => failed.push(query),
                        _ => updates.extend(self.keyring(add, query)),
                    }
                }
                self.transition(new, &updates);
                self.failed(&failed);
            }
            Some("Mutation") if frame["udfPath"] == "embedded:push" => self.pushed(frame),
            Some("Mutation") => {
                let request = &frame["args"][0]["request"];
                let id = frame["requestId"].as_u64().unwrap_or(0);
                let result = match request["kind"].as_str() {
                    Some("remove") => "null",
                    _ => "{}",
                };
                let text = format!(
                    r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{result}}}"#
                );
                self.feed(&text);
            }
            _ => {}
        }
    }
}

/// The allocations of the turns that take up two transitions that change each of `n` watched
/// pages, the second arriving while the first's acknowledgements are unanswered.
fn burst(dir: &Path, n: usize) -> Result<u64, String> {
    let mut deployment = watching(dir, &format!("burst-{n}"), n, None)?;
    let updates = deployment
        .watching
        .iter()
        .map(|(query, id)| {
            let at = id.trim_start_matches("pg").parse::<usize>().unwrap_or(0);
            (*query, Deployment::page(Some(id), at, "g", "y"))
        })
        .collect::<Vec<_>>();
    let query_set = deployment.version.0;
    deployment.transition(query_set, &updates);
    let again = deployment
        .watching
        .iter()
        .map(|(query, id)| {
            let at = id.trim_start_matches("pg").parse::<usize>().unwrap_or(0);
            (*query, Deployment::page(Some(id), at, "k", "z"))
        })
        .collect::<Vec<_>>();
    deployment.transition(query_set, &again);
    deployment.drain()?;
    if deployment.fetches < n {
        return Err(format!(
            "{} of {n} changed pages were read",
            deployment.fetches
        ));
    }
    Ok(deployment.blocks)
}

/// What one watched page of `n` rows costs when one of its rows changes.
struct Changed {
    /// The bytes of the arguments of the watch that answers the change.
    frame: u64,
    /// The bytes of the watch's answer as the subscription carries it.
    wire: u64,
    /// The driver's allocations and bytes allocated over the turns that take the watch's answer
    /// up.
    turn: (u64, u64),
    /// Of those, decoding the transition that carries the watch's answer and the answer itself.
    decode: (u64, u64),
    /// Of the turn's allocations, the rows lane's decoding of the page (`rows: fetched`) and its
    /// landing of the changed rows (`rows: apply`).
    phased: (u64, u64),
    /// The bytes allocated to name what the answer moved of the page's membership
    /// (`rows: unchanged`).
    membership: u64,
    /// The bytes the store's files grew by over those turns.
    written: u64,
}

/// What changed in page `id` as the deployment's rows move: the first `changed` rows put with
/// bodies `hash`, the merge manifest of each of the first `merged` rows (every row is
/// collaborative: its `body` a text, held at seq 0), and, while `whole`, the page's result, a
/// list of its `n` rows each spliced in whole.
fn watch_answer(id: &str, n: usize, changed: usize, hash: &str, whole: bool) -> String {
    let puts = (0..changed)
        .map(|at| format!(r#"{{"table":"notes","rowId":"r{at}","fields":{{"title":"{hash}"}}}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let part = if whole {
        let skeleton = vec!["null"; n].join(",");
        let rows = (0..n)
            .map(|at| format!(r#"{{"path":"/page/{at}","table":"notes","rowId":"r{at}"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            r#","result":{{"page":[{skeleton}],"isDone":true,"continueCursor":"c"}},"resultRows":[{rows}]"#
        )
    } else {
        String::new()
    };
    format!(r#"{{"pageId":"{id}","removed":[],"changes":[[{puts}]],"files":[]{part}}}"#)
}

/// A transition updating query `query` to `value`, as the deployment frames one.
fn probe(query: u64, value: &str) -> String {
    format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":0,"identity":0,"ts":"{at}"}},"endVersion":{{"querySet":0,"identity":0,"ts":"{at}"}},"modifications":[{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}]}}"#,
        at = timestamp(0)
    )
}

/// The page answers transition `probe` carries, each read as page `id`'s, where all decode.
fn answers(probe: &str, id: &str) -> Option<Vec<PageAnswer>> {
    let Ok(ServerMessage::Transition { modifications, .. }) = ServerMessage::decode(probe) else {
        return None;
    };
    modifications
        .into_iter()
        .map(|modification| match modification {
            StateModification::QueryUpdated { value, .. } => {
                PageAnswer::decode(value.shared(), id.to_owned(), Value::Null).ok()
            }
            _ => None,
        })
        .collect()
}

/// The page reads the device asks once a watch of its one-row page answers that row as its
/// member alone, under the print the page holds but another row's id (docs/spec/sync/pages.yaml,
/// Known): read again, never held.
fn forged(dir: &Path) -> Result<usize, String> {
    let (mut deployment, query_set, update) = forging(dir, "forged")?;
    let before = deployment.answered.len();
    deployment.transition(query_set, &[update]);
    deployment.drain()?;
    Ok(deployment.answered.len() - before)
}

/// A watched one-row page, its query set, and the watch's answer naming that row as its member
/// alone under another row's id.
pub(super) fn forging(dir: &Path, name: &str) -> Result<(Deployment, u32, (u64, String)), String> {
    let mut deployment = watching(dir, name, 1, None)?;
    let (query, id) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let query_set = deployment.version.0;
    deployment.transition(
        query_set,
        &[(query, Deployment::page(Some(&id), 1, "n", "x"))],
    );
    deployment.drain()?;
    let mut page = deployment
        .pages
        .get(&id)
        .cloned()
        .ok_or("the deployment holds no page")?;
    let members = answers(&probe(query, &texted(&page.to_string())), &id)
        .into_iter()
        .flatten()
        .find_map(|answer| match answer {
            PageAnswer::Rows { page, .. } => Some(page.members),
            _ => None,
        })
        .ok_or("the held page names no row")?;
    let changes = members
        .iter()
        .enumerate()
        .map(|(at, member)| {
            serde_json::json!({
                "table": &*member.table,
                "rowId": if at == 0 { "r9" } else { &*member.id },
                "print": { "$bytes": base64(&member.print) },
            })
        })
        .collect::<Vec<_>>();
    if let Some(fields) = page.as_object_mut() {
        fields.remove("pageId");
    }
    page["changes"] = serde_json::json!([changes]);
    Ok((deployment, query_set, (query, page.to_string())))
}

fn changed(dir: &Path, n: usize) -> Result<Changed, String> {
    bench_trace::phased();
    let name = format!("rows-{n}");
    let path = dir.join(&name).join("store").to_string_lossy().into_owned();
    let mut deployment = watching(dir, &name, 1, None)?;
    let (query, id) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let query_set = deployment.version.0;
    deployment.transition(query_set, &[(query, watch_answer(&id, n, n, "g", true))]);
    deployment.drain()?;
    let whole = deployment.fetches;
    deployment.blocks = 0;
    deployment.allocated = 0;
    let template = watch_answer(&id, n, 1, "k", false);
    let query = deployment
        .watch(&id)
        .ok_or("the changed page is not watched again")?;
    let mut page = deployment
        .pages
        .get(&id)
        .cloned()
        .ok_or("the deployment holds no page")?;
    merged(
        &mut page,
        &serde_json::from_str(&template).map_err(|error| error.to_string())?,
    );
    let span = texted(&page.to_string());
    let probe = probe(query, &span);
    let (decoded, read) = HEAP.measure(|| answers(&probe, &id).is_some());
    if !read {
        return Err("the changed page's answer does not decode".to_owned());
    }
    let before = super::store::files(&path);
    bench_trace::phases::clear();
    deployment.transition(query_set, &[(query, template)]);
    deployment.drain()?;
    let (mut phased, mut membership) = ((0, 0), 0);
    for (phase, [entries, blocks, bytes]) in bench_trace::phases::take() {
        match phase {
            "rows: fetched" => phased.0 += blocks,
            "rows: apply" => phased.1 += blocks,
            "rows: unchanged" => membership += bytes,
            _ => {}
        }
        println!(
            "answer: the turn at {n} rows: phase {phase}: {entries} entries, {blocks} allocations, {bytes} bytes allocated"
        );
    }
    let written = super::store::files(&path).saturating_sub(before);
    if whole != 1 || deployment.fetches != 2 {
        return Err(format!(
            "{} of 2 changed pages were read",
            deployment.fetches
        ));
    }
    Ok(Changed {
        frame: deployment.fetched as u64,
        wire: span.len() as u64,
        turn: (deployment.blocks, deployment.allocated),
        decode: (decoded.blocks, decoded.allocated),
        phased,
        membership,
        written,
    })
}

/// The store keys the turn touches that takes up a watched page of `n` rows answered again
/// whole, as a held read's open answers every rerun (docs/spec/sync/pages.yaml, Watch): every row
/// in its changes and its result, one row's title changed (docs/spec/sync/pages.yaml, Unchanged).
fn rewhole(dir: &Path, n: usize) -> Result<(u64, u64), String> {
    let mut deployment = watching(dir, &format!("whole-{n}"), 1, None)?;
    let (query, id) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let query_set = deployment.version.0;
    deployment.transition(query_set, &[(query, watch_answer(&id, n, n, "g", true))]);
    deployment.drain()?;
    let again = watch_answer(&id, n, n, "g", true).replacen(r#""title":"g""#, r#""title":"k""#, 1);
    let query = deployment
        .watch(&id)
        .ok_or("the page is not watched again")?;
    lsm::counted::TOUCHED.record();
    deployment.transition(query_set, &[(query, again)]);
    deployment.drain()?;
    let touched = lsm::counted::TOUCHED.take();
    let count = |touch| touched.iter().filter(|(at, _)| *at == touch).count() as u64;
    let mut visited = std::collections::BTreeMap::<String, u64>::new();
    for (_, key) in touched
        .iter()
        .filter(|(at, _)| *at == lsm::counted::Touch::Visited)
    {
        *visited
            .entry(storage::label(key).unwrap_or_else(|_| "unbounded".to_owned()))
            .or_default() += 1;
    }
    println!(
        "answer: a whole page of {n} rows, one changed: {} keys read, {} written, {} scans, \
         entries visited {}",
        count(lsm::counted::Touch::Read),
        count(lsm::counted::Touch::Write),
        count(lsm::counted::Touch::Scan),
        visited
            .iter()
            .map(|(table, count)| format!("{table} {count}"))
            .collect::<Vec<_>>()
            .join(", "),
    );
    let visits = count(lsm::counted::Touch::Visited);
    Ok((touched.len() as u64 - visits, visits))
}

/// Page `id`'s answer of the rows `ids`, each carrying one room unit `body` with no cells, whole, the
/// first `changed` titled `hash` and the rest `g`, or an error where the driver would not read the
/// unit's bytes.
pub(super) fn roomed_answer(
    id: &str,
    ids: &[String],
    changed: usize,
    hash: &str,
) -> Result<String, String> {
    let unit: &[u8] = &[1, 4, b'b', b'o', b'd', b'y', 1, 0, 1, 0, 0];
    remote::link::room::units([("notes", "", unit)]).map_err(|error| format!("{error:?}"))?;
    let puts = ids
        .iter()
        .enumerate()
        .map(|(at, row)| {
            let title = if at < changed { hash } else { "g" };
            format!(
                r#"{{"table":"notes","rowId":"{row}","fields":{{"title":"{title}"}},"units":{{"$bytes":"{}"}}}}"#,
                base64(unit)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let skeleton = vec!["null"; ids.len()].join(",");
    let rows = ids
        .iter()
        .enumerate()
        .map(|(at, row)| format!(r#"{{"path":"/page/{at}","table":"notes","rowId":"{row}"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    Ok(format!(
        r#"{{"pageId":"{id}","removed":[],"changes":[[{puts}]],"files":[],"result":{{"page":[{skeleton}],"isDone":true,"continueCursor":"c"}},"resultRows":[{rows}]}}"#
    ))
}

/// The rows a whole page of `n` roomed rows hands its rooms when answered again with one row
/// changed, after the device's room cleared the rows `cleared` names
/// (docs/spec/sync/pages.yaml, Unchanged).
fn reroomed(dir: &Path, n: usize, cleared: &[usize]) -> Result<Vec<String>, String> {
    let mut deployment = watching(dir, &format!("roomed-{n}-{}", cleared.len()), 1, None)?;
    let (query, id) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let ids: Vec<String> = (1..=n).map(crate::fixture::convex_id).collect();
    let query_set = deployment.version.0;
    deployment.transition(query_set, &[(query, roomed_answer(&id, &ids, n, "g")?)]);
    deployment.drain()?;
    if deployment.driver.rooms().len() != n {
        return Err("the first answer did not hand every roomed row".to_owned());
    }
    let rows: Vec<(String, String)> = cleared
        .iter()
        .map(|at| ("notes".to_owned(), ids[*at].clone()))
        .collect();
    if !rows.is_empty() {
        let me = sequence::room::Author {
            account: 1,
            device: 1,
        };
        let unprinted = deployment
            .store
            .rooms()
            .event(|event| event.clear("room", me, &rows))
            .map_err(|error| error.to_string())?;
        deployment.driver.unprint(value::Time::ZERO, &unprinted);
    }
    let query = deployment
        .watch(&id)
        .ok_or("the page is not watched again")?;
    deployment.transition(query_set, &[(query, roomed_answer(&id, &ids, 1, "k")?)]);
    deployment.drain()?;
    let mut handed: Vec<String> = deployment
        .driver
        .rooms()
        .into_iter()
        .map(|(_, row, _)| row)
        .collect();
    handed.sort();
    println!(
        "answer: a whole page of {n} roomed rows, one changed, {} cleared: {} rows handed to rooms",
        cleared.len(),
        handed.len()
    );
    Ok(handed)
}

/// A row leaves a page's membership when the page's answer removes it after another page's answer
/// rewrote the row and so dropped this page's print of it (docs/spec/sync/pages.yaml, Rewritten,
/// Unchanged): the row removed, and the rows the page holds afterwards.
fn unprinted(dir: &Path) -> Result<(String, Vec<String>), String> {
    let failed = |error: storage::StorageError| error.to_string();
    let rows = |deployment: &Deployment, subscription: &str| -> Result<Vec<String>, String> {
        let mut rows = deployment
            .store
            .remote()
            .held()
            .members(subscription)
            .map_err(failed)?
            .into_iter()
            .map(|member| member.server_document_id)
            .collect::<Vec<_>>();
        rows.sort();
        Ok(rows)
    };
    let mut deployment = watching(dir, "unprinted", 2, None)?;
    let pages = deployment.watching.clone();
    let [(first, first_id), (second, second_id)] = pages.as_slice() else {
        return Err("two pages are not watched".to_owned());
    };
    let mut subscription = None;
    for page in deployment.store.remote().held().list().map_err(failed)? {
        if rows(&deployment, &page.subscription)? == ["r0"] {
            subscription = Some(page.subscription);
        }
    }
    let subscription = subscription.ok_or("no page holds r0 alone")?;
    let query_set = deployment.version.0;
    deployment.transition(
        query_set,
        &[(*first, watch_answer(first_id, 2, 2, "g", true))],
    );
    deployment.drain()?;
    let query = deployment.watch(second_id).unwrap_or(*second);
    deployment.transition(
        query_set,
        &[(query, watch_answer(second_id, 1, 1, "h", true))],
    );
    deployment.drain()?;
    let printed = deployment
        .store
        .remote()
        .held()
        .prints(&subscription)
        .map_err(failed)?
        .iter()
        .filter(|print| !print.rewritten)
        .map(|print| print.id.to_string())
        .collect::<Vec<_>>();
    let gone = rows(&deployment, &subscription)?
        .into_iter()
        .find(|row| !printed.contains(row))
        .ok_or("no other page's rewrite dropped a print of the first page")?;
    let kept = if gone == "r0" { "r1" } else { "r0" };
    let left = format!(
        r#"{{"pageId":"{first_id}","removed":[{{"table":"notes","rowId":"{gone}"}}],"changes":[[]],"files":[],"result":{{"page":[null],"isDone":true,"continueCursor":"c"}},"resultRows":[{{"path":"/page/0","table":"notes","rowId":"{kept}"}}]}}"#
    );
    let query = deployment
        .watch(first_id)
        .ok_or("the first page is not watched again")?;
    deployment.transition(query_set, &[(query, left)]);
    deployment.drain()?;
    let held = rows(&deployment, &subscription)?;
    println!(
        "answer: a page that removes {gone}, whose print another page dropped, holds {}",
        held.join(", ")
    );
    Ok((gone, held))
}

/// The membership rows: a page answered again moves only the members it changes, and a row
/// another page rewrote, a kept write held or a lower print replaced still leaves when it should
/// (docs/spec/sync/pages.yaml, Unchanged, Rewritten).
fn membered(dir: &Path) -> Result<bool, String> {
    let (small, large) = (rewhole(dir, 100)?, rewhole(dir, 1_000)?);
    let mut held = super::flat(
        "L2",
        "answer: a whole page answered again, one row changed",
        "store keys touched",
        100,
        small.0,
        large.0,
    );
    held &= super::flat(
        "L2",
        "answer: a whole page answered again, one row changed: its scans",
        "entries scanned",
        100,
        small.1,
        large.1,
    );
    let (small, large) = (reroomed(dir, 100, &[])?, reroomed(dir, 1_000, &[])?);
    held &= super::flat(
        "L2",
        "answer: a whole page of roomed rows answered again, one row changed",
        "rows handed to rooms",
        100,
        small.len() as u64,
        large.len() as u64,
    );
    let handed = reroomed(dir, 3, &[1])?;
    let cleared = crate::fixture::convex_id(2);
    held &= report(
        "answer: a row its room cleared lands again on the page's next answer",
        "rows handed to rooms",
        2,
        as_i64(handed.len()),
        as_i64(handed.len()),
        "2: the changed row and the cleared one",
        handed.len() == 2 && handed.contains(&cleared),
    );
    let (gone, kept) = unprinted(dir)?;
    held &= report(
        "answer: a row another page rewrote leaves a page that removes it",
        "rows held",
        2,
        as_i64(kept.len()),
        as_i64(kept.len()),
        "one, not the removed row",
        kept.len() == 1 && !kept.contains(&gone),
    );
    let unlisted = refused_kept(dir)?;
    held &= report(
        "answer: a row a kept write held leaves the page's next answer that omits it",
        "rows held past the answer",
        1,
        as_i64(unlisted.len()),
        as_i64(unlisted.len()),
        "0",
        unlisted.is_empty(),
    );
    let [held_prints, stored_prints] = refused_reopened(dir)?;
    held &= report(
        "answer: a page kept by a refused write as its store opens again, then answered as it was",
        "prints the driver holds, those the store holds not rewritten",
        4,
        as_i64(held_prints),
        as_i64(stored_prints),
        "4 and 4, both pages'",
        held_prints == 4 && stored_prints == 4,
    );
    let reprinted = reprinted(dir)?;
    held &= report(
        "answer: a row reprinted lower loses its print when another page rewrites it",
        "prints kept",
        1,
        as_i64(reprinted),
        as_i64(reprinted),
        "0",
        reprinted == 0,
    );
    Ok(held)
}

/// The receipts [`held_land`] gives its writes, one each.
static RECEIPTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// One held write of page `subscription`, as the driver lands an answer: `members` its membership,
/// and `rows` the rows it carries, each with its plain hash.
fn held_land(
    store: &EmbeddedStore,
    subscription: &str,
    members: (storage::Membership, bool),
    rows: &[(&str, char)],
) -> Result<(), String> {
    let record = storage::RemoteHeldPage {
        subscription: subscription.to_owned(),
        scope: "scope".to_owned(),
        function: "notes:list".to_owned(),
        args: Value::Null,
        position: String::new(),
        answered: true,
        cursor: None,
        last: None,
        result_key: String::new(),
        part: None,
        owed: false,
        seam: None,
        journal: None,
    };
    held_record(store, record, members, rows)
}

/// As [`held_land`], the page's record written whole.
fn held_record(
    store: &EmbeddedStore,
    record: storage::RemoteHeldPage,
    (members, kept): (storage::Membership, bool),
    rows: &[(&str, char)],
) -> Result<(), String> {
    let subscription = record.subscription.clone();
    let member = |id: &str| storage::RemoteMember {
        table: "notes".to_owned(),
        server_document_id: id.to_owned(),
    };
    let page = storage::RemotePageWrite {
        subscription: subscription.clone(),
        members,
        projections: rows
            .iter()
            .map(|(id, hash)| {
                let mut row = Object::new();
                row.insert("_creationTime", Value::Float64(1.0));
                storage::AuthoritativeRow {
                    pairs: storage::Packed::default(),
                    table: "notes".to_owned(),
                    local_document_id: None,
                    server_document_id: (*id).to_owned(),
                    plain_hash: hash.to_string().repeat(64),
                    row: Some(value::Shared::from(&Value::Object(row))),
                    logical_clock: Some(1),
                    received_time: 1,
                }
            })
            .collect(),
        holdings: rows
            .iter()
            .map(|(id, _)| storage::PageRow {
                member: member(id),
                grants: Vec::new(),
            })
            .collect(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
        carried: Vec::new(),
    };
    let write = storage::RemoteHeldWrite {
        lent: None,
        page,
        receipt: storage::RemotePageReceipt {
            page_id: format!(
                "{:064x}",
                RECEIPTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ),
        },
        record,
    };
    match store
        .remote()
        .held()
        .write(&[std::slice::from_ref(&write)])
        .map_err(|error| error.to_string())?
        .as_slice()
    {
        [storage::HeldWritten::Landed(_)] => Ok(()),
        _ => Err(format!("the held write of {subscription} did not land")),
    }
}

/// The rows a page holds after a refused write kept it (docs/spec/queries/watches.yaml,
/// `StoreRefused`), its prints let go, and its next answer then omits a row it held before
/// (docs/spec/sync/pages.yaml, Unchanged).
fn refused_kept(dir: &Path) -> Result<Vec<String>, String> {
    let (store, _) = store(dir, "refused-kept")?;
    queued(&store, &schema(), (0, 0, 0))?;
    let (one, two) = (super::store::convex_id(1), super::store::convex_id(2));
    let spell = |rows: &[(u8, &str)], rewritten| -> Arc<[storage::RemotePrint]> {
        rows.iter()
            .map(|(print, id)| storage::RemotePrint {
                print: [*print; 8],
                table: "notes".into(),
                id: (*id).into(),
                rewritten,
            })
            .collect()
    };
    let rows = [(1, one.as_str()), (2, two.as_str())];
    held_land(
        &store,
        "s",
        (storage::Membership::Whole(spell(&rows, false)), false),
        &[(&one, '1'), (&two, '1')],
    )?;
    let none = storage::Membership::Whole(Arc::from([]));
    held_land(&store, "s", (none, true), &[])?;
    held_land(
        &store,
        "s",
        (
            storage::Membership::Changed {
                entered: Arc::from([]),
                moved: spell(&rows[..1], false),
                exited: spell(&rows[1..], true),
                items: 0,
            },
            false,
        ),
        &[],
    )?;
    let mut held = store
        .remote()
        .held()
        .members("s")
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|member| member.server_document_id)
        .collect::<Vec<_>>();
    held.sort();
    println!(
        "answer: after a kept write, an answer omitting {two} leaves {} held",
        held.join(", ")
    );
    Ok(held.into_iter().filter(|id| *id != one).collect())
}

/// The prints the driver holds, and those the store holds not rewritten, once a store holding a
/// scope's two pages, the write of the second never taken, opens again, the scope is subscribed
/// and both pages are answered as they were: the second is kept by a write of no row
/// (docs/spec/queries/watches.yaml, `StoreRefused`), which marks its fingerprints in the store
/// and the driver alike (docs/spec/sync/pages.yaml, Rewritten).
fn refused_reopened(dir: &Path) -> Result<[usize; 2], String> {
    let failed = |error: storage::StorageError| error.to_string();
    let (deployment, ..) = grown(dir, "refused-reopened", 1)?;
    let (store, pages) = deployment.close();
    let first = store
        .remote()
        .held()
        .list()
        .map_err(failed)?
        .pop()
        .ok_or("the deployment's page is not held")?;
    let prints = store
        .remote()
        .held()
        .prints(&first.subscription)
        .map_err(failed)?;
    let second = storage::RemoteHeldPage {
        subscription: format!("{}-second", first.subscription),
        position: "z".to_owned(),
        ..first
    };
    let subscription = second.subscription.clone();
    held_record(
        &store,
        second,
        (storage::Membership::Whole(prints), false),
        &[],
    )?;
    store
        .remote()
        .page()
        .attempt()
        .write(&subscription, &"f".repeat(64))
        .map_err(failed)?;
    let mut deployment = entered(store, value::Entropy::new([9; 32]), 1)?.holding(pages);
    deployment.drain()?;
    let held = deployment.store.remote().held();
    let mut stored = 0;
    for page in held.list().map_err(failed)? {
        let prints = held.prints(&page.subscription).map_err(failed)?;
        stored += prints.iter().filter(|print| !print.rewritten).count();
    }
    Ok([
        deployment.driver.spelled(&deployment.driver.names).len(),
        stored,
    ])
}

/// The prints page `a` keeps of a row after its print was replaced by one that sorts lower and
/// another page's answer then rewrote the row (docs/spec/sync/pages.yaml, Rewritten).
fn reprinted(dir: &Path) -> Result<usize, String> {
    let (store, _) = store(dir, "reprinted")?;
    queued(&store, &schema(), (0, 0, 0))?;
    let one = super::store::convex_id(1);
    let spell = |print: [u8; 8]| -> Arc<[storage::RemotePrint]> {
        Arc::from([storage::RemotePrint {
            print,
            table: "notes".into(),
            id: one.as_str().into(),
            rewritten: false,
        }])
    };
    let (high, low) = ([0x80; 8], [0x10; 8]);
    let whole = |print| (storage::Membership::Whole(spell(print)), false);
    held_land(&store, "a", whole(high), &[(&one, '1')])?;
    held_land(
        &store,
        "a",
        (
            storage::Membership::Changed {
                entered: Arc::from([]),
                moved: spell(low),
                exited: Arc::from([]),
                items: 0,
            },
            false,
        ),
        &[(&one, '2')],
    )?;
    held_land(&store, "b", whole([0x40; 8]), &[(&one, '3')])?;
    let kept = store
        .remote()
        .held()
        .prints("a")
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|print| !print.rewritten)
        .count();
    println!("answer: a row reprinted lower, then rewritten by another page, keeps {kept} prints");
    Ok(kept)
}

/// docs/spec/fields/log.yaml, Landed
fn capped(dir: &Path, n: usize) -> Result<usize, String> {
    let (store, entropy) = store(dir, &format!("capped-{n}"))?;
    queued(&store, &schema(), (n, 0, 0))?;
    let mut deployment = entered(store, entropy, 0)?;
    deployment.drain()?;
    Ok(deployment.opened.iter().sum())
}

/// The changed pages taken up while `n` held pages all change during an in-place authentication:
/// before the identity read answers, after an answer that keeps the store's partition, and after
/// one that moves it, which must end the driver closed.
fn authenticate(dir: &Path, n: usize) -> Result<(usize, usize, usize), String> {
    let parts = |deployment: &Deployment| -> Result<BTreeMap<String, Option<String>>, String> {
        Ok(deployment
            .store
            .remote()
            .held()
            .list()
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|page| (page.subscription, page.part))
            .collect())
    };
    let mut taken = [0; 3];
    for (moves, key) in [(false, ""), (true, "user|moved")] {
        let name = format!("authenticate-{n}-{moves}");
        let mut deployment = watching(dir, &name, n, Some("unauthenticated"))?;
        let held = parts(&deployment)?;
        let took = |deployment: &Deployment| -> Result<usize, String> {
            Ok(parts(deployment)?
                .iter()
                .filter(|(page, part)| held.get(*page) != Some(*part))
                .count())
        };
        deployment.input(Input::Call {
            call: 3,
            command: Command::Authenticate { provider: None },
        });
        deployment.drain()?;
        let identity = deployment
            .identity
            .ok_or("the session read no identity as it authenticated")?;
        let updates = deployment
            .watching
            .iter()
            .map(|(query, id)| {
                let at = id.trim_start_matches("pg").parse::<usize>().unwrap_or(0);
                (*query, Deployment::page(Some(id), at, "a", "w"))
            })
            .collect::<Vec<_>>();
        let query_set = deployment.version.0;
        deployment.transition(query_set, &updates);
        deployment.drain()?;
        taken[0] += took(&deployment)?;
        let named = if moves {
            r#"{"tokenIdentifier":"moved"}"#
        } else {
            "null"
        };
        let answer = format!(
            r#"{{"contractId":"{}","identityKey":"{key}","identity":{named},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
            storage::CURRENT_WIRE_CONTRACT_ID
        );
        deployment.transition(query_set, &[(identity, answer)]);
        if moves {
            let effects = deployment.driver.effects();
            let ended = effects
                .iter()
                .any(|effect| matches!(effect, Effect::Ended(Ok(()))));
            if !ended {
                return Err("an identity that moved the store left the driver running".to_owned());
            }
            taken[2] += effects
                .iter()
                .filter(|effect| matches!(effect, Effect::Send { frame, .. } if frame.contains(r#""kind":"rows""#)))
                .count();
        } else {
            deployment.drain()?;
            taken[1] += took(&deployment)?;
        }
    }
    Ok((taken[0], taken[1], taken[2]))
}

/// What `embedded:pull identity` answers a session that names `key`, or no one.
fn named_identity(key: Option<&str>) -> String {
    let (key, named) = key.map_or_else(
        || (String::new(), "null".to_owned()),
        |key| (key.to_owned(), format!(r#"{{"tokenIdentifier":"{key}"}}"#)),
    );
    format!(
        r#"{{"contractId":"{}","identityKey":"{key}","identity":{named},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
        storage::CURRENT_WIRE_CONTRACT_ID
    )
}

/// What `embedded:pull identity` answers a session that names no one.
pub fn signed_out() -> String {
    named_identity(None)
}

/// The mutation frames among `effects`.
pub fn moved_identity(query: u64, version: u64, moves: bool) -> String {
    let (key, named) = if moves {
        ("user|moved", r#"{"tokenIdentifier":"moved"}"#)
    } else {
        ("", "null")
    };
    format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":0,"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{version},"identity":0,"ts":"{}"}},"modifications":[{{"type":"QueryUpdated","queryId":{query},"value":{{"contractId":"{}","identityKey":"{key}","identity":{named},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}},"logLines":[]}}]}}"#,
        timestamp(0),
        timestamp(1),
        storage::CURRENT_WIRE_CONTRACT_ID
    )
}

fn mutations(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Send { frame, .. } if frame.contains(r#""type":"Mutation""#)))
        .count()
}

/// The mutation frames a driver sends while it authenticates in place with a push unanswered, its
/// socket dropping and opening again during the pause, then the pushes and opens once the identity
/// read answers, keeping the store's partition or, with `moves`, moving it; and the sockets it
/// opened meanwhile. The push goes again on the new socket, once (docs/spec/sync/auth/switch.yaml,
/// Paused).
/// The authentication's own read carries the session through the drop: it neither ends nor
/// answers before the deployment does, as the kernel's session goes on only while it waits.
fn resent(dir: &Path, moves: bool) -> Result<(usize, [usize; 2], usize), String> {
    let (store, entropy) = store(dir, &format!("resent-{moves}"))?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)?;
        queue(&store, "pushed", None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, socket, flight) = linked(store, entropy)?;
    if mutations(&flight) == 0 {
        return Err("the driver sent no push before it authenticated".to_owned());
    }
    let now = value::Time::ZERO;
    driver.input(
        now,
        Input::Call {
            call: 3,
            command: Command::Authenticate { provider: None },
        },
    );
    driver.input(
        now,
        Input::Closed {
            socket,
            reason: "dropped".to_owned(),
            code: None,
        },
    );
    driver.input(now, Input::Network(true));
    let mut effects = driver.effects();
    let socket = connected(&effects).ok_or("the driver did not connect again")?;
    driver.input(
        now,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    effects.append(&mut driver.effects());
    if effects
        .iter()
        .any(|effect| matches!(effect, Effect::Ended(_) | Effect::Answer { call: 3, .. }))
    {
        return Err("the authentication's read ended as its socket dropped".to_owned());
    }
    let paused = mutations(&effects);
    let connects = effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Connect { .. }))
        .count();
    let (query, version) = identity_read(&effects).ok_or("the session read no identity")?;
    let text = moved_identity(query, version, moves);
    driver.input(
        now,
        Input::Frame {
            socket,
            text: &text,
        },
    );
    let effects = driver.effects();
    if !effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Answer {
                call: 3,
                answer: Ok(remote::Answered::Identity(_))
            }
        )
    }) {
        return Err("the authentication's read went unanswered".to_owned());
    }
    let ended = effects
        .iter()
        .any(|effect| matches!(effect, Effect::Ended(Ok(()))));
    if ended != moves {
        return Err(format!(
            "the driver ended {ended} for an identity that moved {moves}"
        ));
    }
    let sent = mutations(&effects);
    let kinds = ["push", "open"].map(|kind| {
        let kind = format!(r#""kind":"{kind}""#);
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Send { frame, .. } if frame.contains(&kind)))
            .count()
    });
    println!(
        "resent moves={moves}: {paused} sent during, {sent} after ({} pushes, {} opens), {connects} connects",
        kinds[0], kinds[1]
    );
    Ok((paused, kinds, connects))
}

/// The identity read's query in the last query set among `effects` that adds it, and that set's
/// version.
pub fn identity_read(effects: &[Effect]) -> Option<(u64, u64)> {
    effects
        .iter()
        .rev()
        .filter_map(|effect| match effect {
            Effect::Send { frame, .. } => serde_json::from_str::<serde_json::Value>(frame).ok(),
            _ => None,
        })
        .filter(|frame| frame["type"] == "ModifyQuerySet")
        .find_map(|frame| {
            let added = frame["modifications"]
                .as_array()?
                .iter()
                .find(|add| add["args"][0]["request"]["kind"] == "identity")?;
            Some((added["queryId"].as_u64()?, frame["newVersion"].as_u64()?))
        })
}

/// The host's mutation asked for right after an authentication under a provider whose token is
/// still out: the frames of it the driver sends before the token comes, and whether, once it
/// comes, the mutation follows the new token's `Authenticate` on the socket.
fn ordered(dir: &Path) -> Result<(usize, bool), String> {
    let (store, entropy) = store(dir, "ordered")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, _, _) = linked(store, entropy)?;
    let now = value::Time::ZERO;
    driver.input(
        now,
        Input::Call {
            call: 3,
            command: Command::Authenticate { provider: Some(1) },
        },
    );
    driver.input(
        now,
        Input::Call {
            call: 4,
            command: Command::Mutation {
                path: "notes:add".to_owned(),
                args: Object::new(),
                request: None,
                receipt: None,
                forward: None,
            },
        },
    );
    let effects = driver.effects();
    let op = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Auth { op, .. } => Some(*op),
            _ => None,
        })
        .ok_or("the authentication asked for no token")?;
    let hosted = |effects: &[Effect]| {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Send { frame, .. } => serde_json::from_str::<serde_json::Value>(frame).ok(),
                _ => None,
            })
            .filter(|frame| frame["type"] == "Authenticate" || frame["type"] == "Mutation")
            .map(|frame| frame["type"] == "Authenticate")
            .collect::<Vec<_>>()
    };
    let early = hosted(&effects).iter().filter(|auth| !**auth).count();
    driver.input(
        now,
        Input::Token {
            op,
            result: Ok(Some("b".to_owned())),
        },
    );
    let after = hosted(&driver.effects());
    Ok((early, after == [true, false]))
}

/// An authentication whose first, unforced, token comes back empty: the link asks once more,
/// forced, and sends no `Authenticate` before that answer (docs/spec/runtime/kernel.yaml,
/// Admitted; Convex's client asks a null token again forced before it judges the session signed
/// out). Whether the row held.
fn reasked(dir: &Path) -> Result<bool, String> {
    let (store, entropy) = store(dir, "reasked")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, _, _) = linked(store, entropy)?;
    let now = value::Time::ZERO;
    driver.input(
        now,
        Input::Call {
            call: 3,
            command: Command::Authenticate { provider: Some(1) },
        },
    );
    let asked = |effects: &[Effect]| {
        effects.iter().find_map(|effect| match effect {
            Effect::Auth {
                op, force_refresh, ..
            } => Some((*op, *force_refresh)),
            _ => None,
        })
    };
    let authenticated = |effects: &[Effect]| {
        effects
            .iter()
            .filter(|effect| {
                matches!(effect, Effect::Send { frame, .. } if frame.contains(r#""type":"Authenticate""#))
            })
            .count()
    };
    let (op, forced) = asked(&driver.effects()).ok_or("the authentication asked for no token")?;
    if forced {
        return Err("the first token ask was forced".to_owned());
    }
    driver.input(
        now,
        Input::Token {
            op,
            result: Ok(None),
        },
    );
    let effects = driver.effects();
    let again = asked(&effects).is_some_and(|(_, forced)| forced);
    let sent = authenticated(&effects);
    Ok(report(
        "authenticate: an unforced empty token asked again forced",
        "Authenticate frames before the forced answer",
        1,
        as_i64(sent),
        i64::from(!again),
        "none (then a forced ask)",
        again && sent == 0,
    ))
}

/// A file the device stores, its upload owed.
fn stored(store: &EmbeddedStore) -> Result<storage::FileMetadata, storage::StorageError> {
    let stage = store.stage().open()?.stage;
    store.stage().append(stage, b"uploaded")?;
    store.file().write(
        stage,
        storage::FileStoreInput {
            storage_id: value::Minted {
                table: "_storage",
                bits: [1; 16],
            }
            .text(),
            content_type: None,
            sha256: None,
            created_time: 1,
            updated_time: 1,
        },
    )
}

/// A stored file deleted or not while its reservation is on the wire, which the deployment then
/// rejects (docs/spec/files/upload.yaml, Bind; docs/spec/files/storage.yaml, Delete): the uploads
/// the store still owes, and whether it holds the file's bytes.
fn rejected(dir: &Path, deleted: bool) -> Result<(usize, bool), String> {
    let (store, entropy) = store(dir, &format!("rejected-{deleted}"))?;
    let file = (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)?;
        stored(&store)
    })()
    .map_err(|error| error.to_string())?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 0, Operations::default())?;
    deployment.drain()?;
    super::tails::woken(&mut deployment, 9)?;
    let request = *deployment
        .pushes
        .first()
        .ok_or("the driver reserved no upload")?;
    if deleted {
        (|| {
            store.run().start(RunStart {
                device: false,
                args: None,
                call: None,
                push: None,
            })?;
            store.run().finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects {
                    file_deletes: vec![file.storage_id.clone()],
                    ..RunEffects::default()
                },
                changes: false,
            })
        })()
        .map_err(|error: storage::StorageError| error.to_string())?;
    }
    deployment.feed(&format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"rejected","logLines":[],"errorData":{{"code":"EMBEDDED_REJECTED"}}}}"#
    ));
    deployment.drain()?;
    let held = |error: storage::StorageError| error.to_string();
    let owed = store.remote().pending().read().map_err(held)?.uploads;
    let bytes = store.file().body(&file.sha256).map_err(held)?.is_some();
    Ok((owed, bytes))
}

/// The gate over [`rejected`].
fn unowed(dir: &Path) -> Result<bool, String> {
    let (deleted, kept) = (rejected(dir, true)?, rejected(dir, false)?);
    Ok(report(
        "uploads: a file deleted while its reservation is on the wire, which is then rejected",
        "files held or uploads owed",
        1,
        as_i64(deleted.0 + usize::from(deleted.1)),
        i64::from(kept == (0, true)),
        "none (then one, its bytes kept, where no one deletes it)",
        deleted == (0, false) && kept == (0, true),
    ))
}

/// A query's page holding a file, its result then read under another key and the page answered
/// again: the files the store keeps under the key it left and under the key it reads
/// (docs/spec/sync/remote.yaml, Restored; docs/spec/files/hosted.yaml, Leaves).
fn refiled(dir: &Path) -> Result<(usize, usize), String> {
    const MOVED: &str = "notes:list:moved";
    let (store, entropy) = store(dir, "rekeyed")?;
    prepare(&store, &super::counter::schema()).map_err(|error| error.to_string())?;
    let told = |key: &str| {
        let files = store.file().told(key);
        files
            .map(|files| files.len())
            .map_err(|error| error.to_string())
    };
    let file = format!(
        r#""files":[[{{"storageId":"{}","file":{{"sha256":"{}","size":1,"served":{{"url":"https://files/f0","seal":"plain"}}}}}}]]"#,
        crate::fixture::numbered_id(10_003, 0),
        "ab".repeat(32)
    );
    let page = super::tails::page(0, "A", "h").replace(r#""files":[]"#, &file);
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &page);
    deployment.drain()?;
    let entry = super::tails::entry(0);
    if told(&entry.result_cache_key)? != 1 {
        return Err("the store holds no file of the page".to_owned());
    }
    deployment.input(Input::Call {
        call: 31,
        command: Command::Scope(RemoteScope {
            hold: vec![Arc::new(RemoteSubscription {
                result_cache_key: MOVED.into(),
                ..(*entry).clone()
            })],
            leave: Vec::new(),
        }),
    });
    deployment.drain()?;
    let query = super::tails::watched(&deployment, 0)?;
    let set = deployment.version.0;
    deployment.transition(set, &[(query, page)]);
    deployment.drain()?;
    super::tails::woken(&mut deployment, 34)?;
    Ok((told(&entry.result_cache_key)?, told(MOVED)?))
}

/// The gate over [`refiled`].
fn unfiled(dir: &Path) -> Result<bool, String> {
    let (left, read) = refiled(dir)?;
    Ok(report(
        "restored: a retained result no page files and no query reads, its page answered under another key",
        "files kept under it",
        1,
        as_i64(left),
        i64::from(read != 1),
        "none (then one under the key read)",
        left == 0 && read == 1,
    ))
}

/// The upload calls a driver sends while it authenticates in place, the identity read it was asked
/// for never answered, as a stalled sync worker leaves it, for a file stored during the pause
/// (docs/spec/sync/auth/switch.yaml, Paused; docs/spec/files/upload.yaml, Partitioned).
fn uploaded(dir: &Path) -> Result<usize, String> {
    let (store, entropy) = store(dir, "uploaded")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, _, _) = linked(Arc::clone(&store), entropy)?;
    let now = value::Time::ZERO;
    driver.input(
        now,
        Input::Call {
            call: 3,
            command: Command::Authenticate { provider: None },
        },
    );
    drop(driver.effects());
    stored(&store).map_err(|error| error.to_string())?;
    driver.input(
        now,
        Input::Call {
            call: 4,
            command: Command::Pull {
                local_progress: true,
            },
        },
    );
    let effects = driver.effects();
    if effects
        .iter()
        .any(|effect| matches!(effect, Effect::Answer { call: 3, .. }))
    {
        return Err("the authentication answered before its identity read".to_owned());
    }
    Ok(effects
        .iter()
        .filter(|effect| {
            matches!(effect, Effect::Send { frame, .. }
                if frame.contains(r#""type":"Mutation""#) && frame.contains(r#""kind":"upload""#))
        })
        .count())
}

/// The pushes a driver sends once its in-place authentication's identity is accepted in the
/// partition it stood in, when the push on the wire was answered `unbound` during the pause, as a
/// token authenticated between two in-place sign-ins runs it (docs/spec/mutations/admission.yaml,
/// Unbound; docs/spec/sync/auth/switch.yaml, Paused).
fn rebound(dir: &Path) -> Result<usize, String> {
    let (store, entropy) = store(dir, "rebound")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)?;
        queue(&store, "pushed", None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, socket, flight) = linked(store, entropy)?;
    let request = requested(&flight).ok_or("the driver sent no push")?;
    let now = value::Time::ZERO;
    driver.input(
        now,
        Input::Call {
            call: 3,
            command: Command::Authenticate { provider: None },
        },
    );
    let effects = driver.effects();
    let (query, version) = identity_read(&effects).ok_or("the session read no identity")?;
    let text = format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{{"outcome":"unbound","readyThrough":-1,"rows":[]}}],"unbound":true,{TRACE}}}}}"#
    );
    driver.input(
        now,
        Input::Frame {
            socket,
            text: &text,
        },
    );
    if mutations(&driver.effects()) != 0 {
        return Err("the driver pushed again before its identity was accepted".to_owned());
    }
    let (_, opened) = identity_read(&flight).ok_or("the session read no identity")?;
    let text = format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":{opened},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{version},"identity":1,"ts":"{}"}},"modifications":[{{"type":"QueryUpdated","queryId":{query},"value":{{"contractId":"{}","identityKey":"","identity":null,"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}},"logLines":[]}}]}}"#,
        timestamp(1),
        timestamp(2),
        storage::CURRENT_WIRE_CONTRACT_ID
    );
    driver.input(
        now,
        Input::Frame {
            socket,
            text: &text,
        },
    );
    let effects = driver.effects();
    if !effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Answer {
                call: 3,
                answer: Ok(_)
            }
        )
    }) {
        return Err("the authentication's read went unanswered".to_owned());
    }
    Ok(mutations(&effects))
}

/// docs/spec/sync/auth/switch.yaml, Ends: an identity read, in place or not, answering another
/// partition while the store withdraws its write of it (docs/spec/storage/outbox.md, Withdrawn):
/// whether the driver ended with the failure, the store stayed in its partition, and the next
/// session waits on the reconnect clock.
fn unadopted(dir: &Path) -> Result<(bool, bool, bool), String> {
    let (store, entropy) = store(dir, "unadopted")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let mut entropy = entropy;
    let mut driver = open(
        Arc::clone(&store),
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let now = value::Time::ZERO;
    let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
    driver.input(
        now,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    let (query, version) =
        identity_read(&driver.effects()).ok_or("the session read no identity")?;
    driver.refuse_write();
    let text = moved_identity(query, version, true);
    driver.input(
        now,
        Input::Frame {
            socket,
            text: &text,
        },
    );
    let effects = driver.effects();
    let failed = effects
        .iter()
        .any(|effect| matches!(effect, Effect::Ended(Err(exit)) if exit.ending == remote::Halt::Transient));
    let stayed = store.standing().key() == "unauthenticated";
    let waits = !driver.retire().startable(now);
    Ok((failed, stayed, waits))
}

/// A driver whose scope holds `n` pages, every one watched, its store standing in `partition`
/// when one is named.
pub fn watching(
    dir: &Path,
    name: &str,
    n: usize,
    partition: Option<&str>,
) -> Result<Deployment, String> {
    let mut deployment = entries(dir, name, n, partition)?;
    deployment.drain()?;
    if deployment.watching.len() != n {
        return Err(format!(
            "{} of {n} pages are watched",
            deployment.watching.len()
        ));
    }
    deployment.fetches = 0;
    deployment.blocks = 0;
    deployment.allocated = 0;
    Ok(deployment)
}

pub fn entries(
    dir: &Path,
    name: &str,
    n: usize,
    partition: Option<&str>,
) -> Result<Deployment, String> {
    entries_under(dir, name, n, partition, &schema())
}

pub(super) fn entries_under(
    dir: &Path,
    name: &str,
    n: usize,
    partition: Option<&str>,
    schema: &StoreSchema,
) -> Result<Deployment, String> {
    let (store, entropy) = store(dir, name)?;
    prepare(&store, schema).map_err(|error| error.to_string())?;
    if let Some(partition) = partition {
        store
            .identity()
            .write(partition, None, None)
            .map_err(|error| error.to_string())?;
    }
    entered(store, entropy, n)
}

/// A driver over `store` whose scope holds `n` entries, nothing answered yet.
pub fn entered(
    store: Arc<EmbeddedStore>,
    entropy: value::Entropy,
    n: usize,
) -> Result<Deployment, String> {
    carrying(store, entropy, n, Operations::default())
}

/// As [`entered`], on the table of operations a retired driver left.
pub fn carrying(
    store: Arc<EmbeddedStore>,
    mut entropy: value::Entropy,
    n: usize,
    operations: Operations,
) -> Result<Deployment, String> {
    let reader = Arc::clone(&store);
    let mut driver = open(store, value::Entropy::new(entropy.read()), operations)?;
    let socket = joined(&mut driver, n)?;
    Ok(Deployment::new(driver, reader, socket))
}

/// A driver over a fresh store named `name` whose scope holds `hold`, nothing answered yet.
pub(super) fn holding_scope(
    dir: &Path,
    name: &str,
    hold: Vec<Arc<RemoteSubscription>>,
) -> Result<Deployment, String> {
    let (store, mut entropy) = store(dir, name)?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let reader = Arc::clone(&store);
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let socket = scoping(&mut driver, hold)?;
    Ok(Deployment::new(driver, reader, socket))
}

/// `n` list queries scoped and pulled on `driver`, and the socket it asked for connected.
fn joined(driver: &mut Driven, n: usize) -> Result<u32, String> {
    let hold = (0..n)
        .map(|at| RemoteSubscription {
            pull_fn: "notes:list".into(),
            pull_args: Value::Object(
                std::iter::once((
                    "n".to_owned(),
                    Value::Float64(f64::from(u32::try_from(at).unwrap_or(0))),
                ))
                .collect(),
            ),
            result_cache_key: format!("notes:list:{at}").into(),
            cursor: None,
            end: None,
        })
        .map(Arc::new)
        .collect();
    scoping(driver, hold)
}

/// `hold` scoped and pulled on `driver`, and the socket it asked for connected.
pub(super) fn scoping(
    driver: &mut Driven,
    hold: Vec<Arc<RemoteSubscription>>,
) -> Result<u32, String> {
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Scope(RemoteScope {
                hold,
                leave: Vec::new(),
            }),
        },
    );
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 2,
            command: Command::Pull {
                local_progress: false,
            },
        },
    );
    let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
    driver.input(
        value::Time::ZERO,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    Ok(socket)
}

fn owners(dir: &Path, n: usize) -> Result<(usize, i64, usize), String> {
    let (store, mut entropy) = laid(dir, &format!("owners-{n}"))?;
    let mut operations = Operations::default();
    let mut previous = 0;
    let mut stale = 0;
    let mut outstanding = 0;
    let before = HEAP.thread().live;
    for _ in 0..n {
        operations.discard();
        let mut driver = open(
            Arc::clone(&store),
            value::Entropy::new(entropy.read()),
            operations,
        )?;
        let socket =
            connected(&driver.effects()).ok_or("the replacement driver asked for no socket")?;
        if socket <= previous {
            return Err("a replacement driver reused an operation id".to_owned());
        }
        driver.input(
            value::Time::ZERO,
            Input::Connected {
                socket: previous,
                result: Ok(()),
            },
        );
        outstanding = outstanding.max(driver.outstanding());
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 2,
                command: Command::Close,
            },
        );
        if !driver.ended() {
            return Err("the retiring driver did not end".to_owned());
        }
        stale = driver.stale();
        operations = driver.retire();
        previous = socket;
    }
    Ok((outstanding, HEAP.thread().live - before, stale))
}

/// One gate line: `small` at `n`, `large` at `10n`, holding when `holds` does.
pub fn report(
    gate: &str,
    unit: &str,
    n: usize,
    small: i64,
    large: i64,
    bound: &str,
    holds: bool,
) -> bool {
    println!(
        "{}",
        super::gate(
            "L2",
            gate,
            unit,
            (n as u64, 10 * n as u64),
            (small, large),
            bound,
            holds
        )
    );
    holds
}

/// The gates of a dispatch's large envelopes and of the rows they wrote.
fn dispatches(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let ((small, _), (large, _)) = (
        carried(dir, 20, ENVELOPE_ARGS, 16)?,
        carried(dir, 200, ENVELOPE_ARGS, 16)?,
    );
    held &= report(
        "dispatch: large envelopes",
        "bytes allocated",
        20,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    let ((small, few), (large, many)) = (
        carried(dir, 10, 16, ROW_BYTES)?,
        carried(dir, 10, 16, 10 * ROW_BYTES)?,
    );
    let row = ROW_BYTES as u64;
    let added = (10 * row * many).saturating_sub(row * few);
    held &= report(
        "dispatch: a row's size",
        "bytes allocated",
        ROW_BYTES,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 1.6 a byte of row data a carried record adds (floor: 1 copy)",
        5 * large.saturating_sub(small) <= 8 * added,
    );
    held &= blamed(dir)?;
    let (idle, queued) = (reopened(dir, false)?, reopened(dir, true)?);
    held &= report(
        "a placed record's writer named by a driver opened with nothing queued and with a push queued",
        "follows naming it",
        1,
        as_i64(idle.follows),
        as_i64(queued.follows),
        "1 each, no status read",
        [idle, queued]
            .iter()
            .all(|read| read.follows == 1 && read.statuses == 0),
    );
    Ok(held)
}

/// A co-member's record placed in the held `tags` of row `id`, as a room frame's render files it.
fn roomed(store: &EmbeddedStore, id: &str, writer: sequence::Writer) -> Result<(), String> {
    let failed = |error: storage::StorageError| error.to_string();
    let list = |item: &str| Value::Array(vec![Value::String(item.to_owned())]);
    let kind = sequence::Kind::List(Box::new(sequence::Kind::Value));
    let mut field = storage::held::Field::seed(&kind, Some(&list("x"))).map_err(failed)?;
    field.write_as(writer).map_err(failed)?;
    let counter = field
        .write(
            &list("m"),
            field.sequence(),
            (0, storage::held::Mutation::default()),
            &mut || Ok(true),
        )
        .map_err(failed)?
        .ok_or("the co-member's write minted no record")?;
    let rows = field
        .framed(counter)
        .map_err(failed)?
        .ok_or("the co-member's record frames no rows")?;
    let author = |account| sequence::room::Author { account, device: 1 };
    let render = storage::room::Render {
        whose: storage::room::Whose::Own,
        standing: true,
        table: "notes".to_owned(),
        row: id.to_owned(),
        id: id.to_owned(),
        cells: vec![(
            "tags".to_owned(),
            storage::room::Shown::Held {
                principal: sequence::chunk::rank::Rank::roomed("room"),
                placed: vec![storage::room::Placed {
                    writer,
                    counter,
                    rank: sequence::room::Rank {
                        era: sequence::room::Era {
                            successions: 0,
                            removals: 0,
                        },
                        depth: 1,
                        author: author(2),
                        turn: 1,
                        op: 0,
                    },
                    rows,
                    index: None,
                    seed: field.origin(),
                }],
                taken: Vec::new(),
                dropped: Vec::new(),
            },
        )],
    };
    let scope = sequence::room::Scope::Audience {
        audience: "room".to_owned(),
    };
    let handle = store
        .rooms()
        .seat(storage::room::Room::new(author(1), scope));
    let rendered = store
        .rooms()
        .event(|event| {
            event.order((handle, "room"), |order| {
                order.facts.render(std::slice::from_ref(&render))
            })
        })
        .map_err(failed)?;
    store.rooms().close(handle);
    match rendered {
        Some((_, rendered)) if rendered.placed.len() == 1 => Ok(()),
        _ => Err("the frame placed no record".to_owned()),
    }
}

/// The harness's schema, its `notes` holding a held list `tags`, and the revisions table.
pub(super) fn tagging() -> StoreSchema {
    let mut schema = schema();
    for table in &mut schema.tables {
        let table = Arc::make_mut(table);
        table.merge_fields.push(storage::MergeFieldDef {
            field: "tags".to_owned(),
            kind: storage::MergeFieldKind::List,
            optional: true,
            validator: None,
            shape: storage::json::value(r#"{"kind":"list"}"#)
                .ok()
                .map(|shape| value::Encoded::from(&shape)),
            member: None,
        });
    }
    schema
        .tables
        .push(bench_trace::fixture::device::revisions());
    schema
}

/// A store closed holding one row the device minted, whose held `tags` its page disclosed, the row
/// and the pages.
pub(super) fn tagged(
    dir: &Path,
    name: &str,
) -> Result<(Arc<EmbeddedStore>, Pages, String), String> {
    let schema = tagging();
    let page = r#"{"changes":[[{"table":"notes","rowId":"ROW","lineage":"MINTED","fields":{"body":"x","tags":["x"]},"caps":[{"field":"tags","tag":"A"}]}]],"files":[],"result":{"page":[null],"isDone":true,"continueCursor":"c"},"resultRows":[{"path":"/page/0","table":"notes","rowId":"ROW"}],"upTo":1}"#
        .replace("ROW", &super::store::convex_id(1))
        .replace("MINTED", &crate::fixture::minted("notes", 1));
    let mut deployment = entries_under(dir, name, 1, None, &schema)?;
    deployment.hold_page(0, &page);
    deployment.drain()?;
    let row = deployment
        .rows
        .first()
        .cloned()
        .ok_or("the page changed no row")?;
    let (store, pages) = deployment.close();
    Ok((store, pages, row))
}

/// How a reopened driver learns a placed record's writer's index: the follow of its field names the
/// writer and answers it, and no status read asks it (docs/spec/sync/peers.yaml, Tied).
#[derive(Clone, Copy)]
struct Named {
    follows: usize,
    statuses: usize,
}

/// The follows and the status reads naming a placed record's writer once its store is opened again,
/// `queued` with a push unsent.
fn reopened(dir: &Path, queued: bool) -> Result<Named, String> {
    let (store, pages, row) = tagged(dir, &format!("reopened-{queued}"))?;
    let writer = sequence::Writer([2; sequence::WRITER]);
    roomed(&store, &row, writer)?;
    if queued {
        queue_tagged(&store, "q0").map_err(|error| error.to_string())?;
    }
    let mut deployment = carrying(
        store,
        value::Entropy::new([5; 32]),
        1,
        Operations::default(),
    )?
    .holding(pages);
    deployment.drain()?;
    let named = value::Hex::encode(&writer.0);
    if queued == deployment.pushes.is_empty() {
        return Err(format!(
            "{} pushes sent, {queued} queued",
            deployment.pushes.len()
        ));
    }
    let held = || deployment.held.values();
    let naming = |request: &&serde_json::Value| {
        request["rows"].as_array().into_iter().flatten().any(|row| {
            row["fields"].as_array().into_iter().flatten().any(|field| {
                field["members"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|member| member == named.as_str())
            })
        })
    };
    Ok(Named {
        follows: held()
            .filter(|request| request["kind"] == "follow")
            .filter(naming)
            .count(),
        statuses: held()
            .filter(|request| request["kind"] == "status" && request["writer"] == named.as_str())
            .count(),
    })
}

/// The gates of the turn that settles one insert while `n` other fields are followed, and its
/// allocations by phase.
fn drained(dir: &Path, n: usize) -> Result<bool, String> {
    let mut held = true;
    let at = |count: u64| as_i64(usize::try_from(count).unwrap_or(usize::MAX));
    let ((small, small_phases), (large, large_phases)) = (settled(dir, n)?, settled(dir, 10 * n)?);
    for (size, phases) in [(n, &small_phases), (10 * n, &large_phases)] {
        for (phase, [entries, blocks, bytes]) in phases {
            println!(
                "drain-fields {size} fields: phase {phase}: {entries} entries, {blocks} allocations, {bytes} bytes allocated"
            );
        }
    }
    held &= report(
        "drain-fields: a settled insert",
        "allocations",
        n,
        at(small),
        at(large),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    // Of the 168, 4 carry the matched row's collaborative field through the driver and the store
    // (docs/spec/sync/push.yaml, Answered) and 2 read the stored row's field to judge whether the
    // answer moved it (docs/spec/fields/base.yaml, Unwritten).
    let held_total = small <= 168 && large <= 168;
    println!(
        "{}",
        super::gate(
            "S8",
            "drain-fields: a settled insert",
            "allocations",
            (n as u64, 10 * n as u64),
            (small, large),
            "<= 168",
            held_total,
        )
    );
    held &= held_total;
    Ok(held)
}

/// The gates of followed fields: a frame's cost beside what the replica holds otherwise.
fn followed(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let mut held = watched(dir)?;
    held &= residents(dir)?;
    let at = |count: u64| as_i64(usize::try_from(count).unwrap_or(usize::MAX));
    held &= drained(dir, n)?;
    held &= digests();
    // The refused write is kept whole as a rejected revision (docs/spec/mutations/revisions.yaml,
    // Kept), so its data is copied once into each of: the encoded revision row (1), the outbox
    // item record and its LZ4 pack (3), the keyed document row (1), the staged arena and its
    // doubling on the next staged write (3), the outbox index (1), the commit's batch and memtable
    // (3) and dispatch's answer (1): 13 copies, 14.3 B a byte measured.
    let (small, large) = (rejecting(dir, 16 << 10)?, rejecting(dir, 160 << 10)?);
    held &= report(
        "push: a rejected answer's data",
        "allocated bytes",
        16 << 10,
        at(small),
        at(large),
        "<= 14.5 a byte of data added",
        (large - small) * 2 <= 29 * ((160 << 10) - (16 << 10)),
    );
    let (small, large) = (dispatched(dir, n)?, dispatched(dir, 10 * n)?);
    held &= report(
        "dispatch: a call",
        "allocations",
        n,
        at(small),
        at(large),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    let (small, large) = (answered(dir, 10 * n)?, answered(dir, 100 * n)?);
    held &= report(
        "settle: a row",
        "allocations",
        10 * n,
        at(small),
        at(large),
        "<= 40 a row",
        small <= 40 * 10 * n as u64 && large <= 40 * 100 * n as u64,
    );
    let ((steps, blocks), (steps_m, blocks_m)) = (pending(dir, n)?, pending(dir, 10 * n)?);
    held &= report(
        "pending: a pull's answer",
        "entries stepped",
        n,
        at(steps),
        at(steps_m),
        "<= 2x",
        steps_m <= 2 * steps.max(1),
    );
    held &= report(
        "pending: a pull's answer",
        "allocations",
        n,
        at(blocks),
        at(blocks_m),
        "<= 2x",
        blocks_m <= 2 * blocks.max(1),
    );
    let (small, large) = (fronted(dir, n)?, fronted(dir, 10 * n)?);
    held &= report(
        "acked: the oldest queued record",
        "entries stepped",
        n,
        at(small),
        at(large),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    let (small, large) = (framed(dir, 1_000)?, framed(dir, 10_000)?);
    held &= report(
        "frame: an inbound frame",
        "allocated bytes",
        1_000,
        at(small),
        at(large),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    Ok(held)
}

pub fn crowded(
    dir: &Path,
    name: &str,
    n: usize,
) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
    crowded_under(dir, name, n, &schema())
}

/// [`crowded`], its store laid out for `schema`.
fn crowded_under(
    dir: &Path,
    name: &str,
    n: usize,
    schema: &StoreSchema,
) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
    let (store, entropy) = store(dir, name)?;
    queued(&store, schema, (n, 16, 16))?;
    Ok((store, entropy))
}

pub fn response(request: u64, answers: &str) -> String {
    format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{answers}],{TRACE}}}}}"#
    )
}

pub const NONE: &str = r#"{"outcome":"none","readyThrough":0,"rows":[],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#;

fn accepted(driver: &mut Driven) -> Result<(), String> {
    driver
        .effects()
        .iter()
        .any(|effect| matches!(effect, Effect::Tick(tick) if tick.push_accepted == 1))
        .ok_or_else(|| "the push did not settle".to_owned())
}

pub fn granted(store: &EmbeddedStore, n: usize) -> Result<(), storage::StorageError> {
    let ids: Vec<String> = (1..=n).map(super::store::convex_id).collect();
    store.remote().page().write(storage::RemotePageWrite {
        subscription: "s".to_owned(),
        members: storage::Membership::whole(ids.iter().map(|id| ("notes", &**id, "0"))),
        projections: ids
            .iter()
            .map(|id| {
                let mut row = Object::new();
                row.insert("_creationTime", Value::Float64(1.0));
                storage::AuthoritativeRow {
                    pairs: storage::Packed::default(),
                    table: "notes".to_owned(),
                    local_document_id: None,
                    server_document_id: id.clone(),
                    plain_hash: "0".repeat(64),
                    row: Some(value::Shared::from(&Value::Object(row))),
                    logical_clock: Some(1),
                    received_time: 1,
                }
            })
            .collect(),
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
        carried: Vec::new(),
    })?;
    let grants: Vec<_> = ids
        .iter()
        .map(|id| {
            (
                "notes".to_owned(),
                id.clone(),
                "body".to_owned(),
                "cap".to_owned(),
                1,
            )
        })
        .collect();
    store.fields().grant_all(&grants)
}

/// The allocations of the turn that settles one insert, and the allocations of its phases: the
/// driver's dispatch of the answer, its settlement, and the store's.
fn settled(dir: &Path, n: usize) -> Result<(u64, bench_trace::phases::Totals), String> {
    bench_trace::phased();
    let (store, entropy) = crowded(dir, &format!("drain-{n}"), 1)?;
    granted(&store, n).map_err(|error| error.to_string())?;
    let (mut driver, socket, flight) = linked(store, entropy)?;
    let request = requested(&flight).ok_or("the driver sent no push")?;
    // docs/spec/sync/push.yaml, Answered: a matched row holding a collaborative field is named
    // with that field, never by its place alone.
    let text = format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{{"effects":{{"inserts":[["{}"]]}},"outcome":"none","rows":[[{{"at":0,"fields":{{"body":"b"}}}}]],"stamp":1000}}],{TRACE}}},"ts":"{}"}}"#,
        super::store::convex_id(n + 1),
        timestamp(5)
    );
    bench_trace::phases::clear();
    let (usage, ()) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket,
                text: &text,
            },
        );
    });
    let phases = bench_trace::phases::take();
    accepted(&mut driver)?;
    Ok((usage.blocks, phases))
}

/// docs/spec/sync/pages.yaml, Rejected: the refused push keeps a `rejected` revision, so its store
/// holds the revisions table every store schema does.
fn rejecting(dir: &Path, data: usize) -> Result<u64, String> {
    let mut schema = schema();
    schema
        .tables
        .push(bench_trace::fixture::device::revisions());
    let (store, entropy) = crowded_under(dir, &format!("reject-{data}"), 1, &schema)?;
    let (mut driver, socket, flight) = linked(store, entropy)?;
    let request = requested(&flight).ok_or("the driver sent no push")?;
    let text = response(
        request,
        &format!(
            r#"{{"outcome":"rejected","readyThrough":0,"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"no","data":"{}"}}}}"#,
            "x".repeat(data)
        ),
    );
    let (usage, ()) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket,
                text: &text,
            },
        );
    });
    let failed = driver
        .effects()
        .iter()
        .any(|effect| matches!(effect, Effect::Tick(tick) if tick.push_failed == 1));
    if !failed {
        return Err("the push was not rejected".to_owned());
    }
    Ok(usage.allocated)
}

/// The gates of an untyped failure's blame: a call with no record is sent again however often it
/// fails, and a record is refused only once it failed alone (docs/spec/sync/push.yaml, Resent,
/// Untyped).
fn blamed(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for (name, answer, failing) in [
        ("unbound", "an unbound answer", Failure::Unbound),
        ("untyped", "an untyped failure", Failure::Untyped),
        ("limited", "a close naming a Convex limit", Failure::Limited),
    ] {
        let once = unsealed(dir, name, failing, 1)?;
        held &= report(
            &format!("sealed: a call naming a retired writer after {answer}"),
            "calls, endings of replication",
            1,
            as_i64(once.calls),
            as_i64(once.ended),
            ">= 1, 0",
            once.calls >= 1 && once.ended == 0,
        );
    }
    for (name, answer, failing) in [
        ("untyped", "untyped failures", Failure::Untyped),
        ("limited", "closes naming a Convex limit", Failure::Limited),
    ] {
        let (few, many) = (
            unsealed(dir, &format!("{name}-few"), failing, FAILURES)?,
            unsealed(dir, &format!("{name}-many"), failing, 10 * FAILURES)?,
        );
        held &= report(
            &format!("sealed: a call naming a retired writer again after each of n {answer}"),
            "calls",
            FAILURES,
            as_i64(few.calls),
            as_i64(many.calls),
            "n, no ending",
            few.calls == FAILURES && many.calls == 10 * FAILURES && few.ended + many.ended == 0,
        );
        let strays = |run: &Unsealed| run.strays() + usize::from(!backed(0, run.after));
        held &= report(
            &format!("sealed: the waits after {answer} in a row, and after an answer"),
            "waits off Convex's backoff",
            FAILURES,
            as_i64(strays(&few)),
            as_i64(strays(&many)),
            "0",
            strays(&few) + strays(&many) == 0,
        );
    }
    let kept = unsealed(dir, "untyped-kept", Failure::Untyped, FAILURES)?;
    held &= report(
        "sealed: a held page's queries once the sealing call failed untyped 8 times on their session",
        "queries subscribed again, calls sent again",
        1,
        as_i64(kept.queries),
        as_i64(kept.calls),
        "0, 8",
        kept.queries == 0 && kept.calls == FAILURES,
    );
    let (lone, after) = accompanied(dir)?;
    held &= report(
        "resent: a record failed untyped beside a retired writer to seal, then sent alone and answered",
        "retired writers named by its lone call, then after its answer",
        1,
        as_i64(lone),
        as_i64(after),
        "0, 1",
        lone == 0 && after == 1,
    );
    held &= sizes(dir)?;
    let again = restaled(dir)?;
    held &= report(
        "resent: a record prepared again after `stale`, its session closed naming a Convex limit",
        "refusals it is sent as, before it fails alone and after",
        1,
        as_i64(again.shared),
        as_i64(again.alone),
        "0, 1",
        again.shared == 0 && again.alone == 1,
    );
    held &= report(
        "resent: a record prepared again after `stale`, sent alone once its session closed",
        "calls prepared, queries beside it",
        1,
        as_i64(again.prepared),
        as_i64(again.queries),
        "1, 0",
        again.prepared == 1 && again.queries == 0,
    );
    Ok(held)
}

/// How the deployment fails the call that seals a retired writer and carries no record.
#[derive(Clone, Copy)]
enum Failure {
    /// Answered `unbound`, the socket then lost.
    Unbound,
    /// Answered with an error no handler threw.
    Untyped,
    /// The socket closed 1011 naming a Convex limit, as any call or query of the session closes it.
    Limited,
}

/// The calls among `effects` naming a retired writer.
fn naming(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { frame, .. } => serde_json::from_str::<serde_json::Value>(frame).ok(),
            _ => None,
        })
        .filter(|frame| {
            frame["type"] == "Mutation"
                && frame["args"][0]["request"]["retired"]
                    .as_array()
                    .is_some_and(|retired| !retired.is_empty())
        })
        .count()
}

/// The failures in a row of `dispatches`' sealing calls, past the last wait that doubles.
const FAILURES: usize = 8;

/// Whether `wait`, in milliseconds, is one Convex's client draws after `failures` in a row: a
/// second doubled for each, at most 16, by up to half either way (docs/spec/sync/remote.yaml,
/// Clocked).
fn backed(failures: usize, wait: f64) -> bool {
    let mut middle = 1_000.0_f64;
    for _ in 0..failures.min(4) {
        middle *= 2.0;
    }
    (middle / 2.0..=middle * 1.5).contains(&wait)
}

/// What a driver did while the call that seals its retired writer failed.
struct Unsealed {
    /// The calls naming the retired writer after a failure.
    calls: usize,
    /// The times replication ended.
    ended: usize,
    /// The queries subscribed again after a failure.
    queries: usize,
    /// The wait after each failure, in milliseconds.
    waits: Vec<f64>,
    /// The wait after a socket lost once a later call was answered.
    after: f64,
}

impl Unsealed {
    fn strays(&self) -> usize {
        let waits = self.waits.iter().enumerate();
        waits.filter(|(at, wait)| !backed(*at, **wait)).count()
    }
}

/// The queries the query sets among `effects` add.
fn readded(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { frame, .. } => serde_json::from_str::<serde_json::Value>(frame).ok(),
            _ => None,
        })
        .filter(|frame| frame["type"] == "ModifyQuerySet")
        .filter_map(|frame| frame["modifications"].as_array().cloned())
        .flatten()
        .filter(|modification| modification["type"] == "Add")
        .count()
}

/// The driver once the wait it is in ended, on `socket` or on the one it then dialed, its identity
/// read answered: its socket, the wait and what it did since.
fn redialed(
    driver: &mut Driven,
    now: &mut value::Time,
    socket: u32,
) -> Option<(u32, f64, Vec<Effect>)> {
    let at = driver
        .wake()
        .and_then(|wake| value::Time::decode(wake.at, wake.at))?;
    let wait = at.mono_ms() - now.mono_ms();
    *now = at;
    driver.due(at);
    let fired = driver.effects();
    let Some(socket) = connected(&fired) else {
        return Some((socket, wait, fired));
    };
    driver.input(
        at,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    let mut effects = driver.effects();
    if let Some((query, version)) = identity_read(&effects) {
        driver.input(
            at,
            Input::Frame {
                socket,
                text: &moved_identity(query, version, false),
            },
        );
        effects.extend(driver.effects());
    }
    Some((socket, wait, effects))
}

/// What a driver does whose store retired a writer unsealed with nothing queued, the call that
/// seals it alone failing `times` in a row as `failing` says and then answered
/// (docs/spec/sync/reclaim.yaml, Sealed; docs/spec/mutations/admission.yaml, Partitioned;
/// docs/spec/sync/push.yaml, Resent, Untyped).
fn unsealed(dir: &Path, name: &str, failing: Failure, times: usize) -> Result<Unsealed, String> {
    let (store, entropy) = laid(dir, name)?;
    store.replica().id().map_err(|error| error.to_string())?;
    store.replica().fresh().map_err(|error| error.to_string())?;
    let (mut driver, mut socket, mut flight) = scoped(store, entropy, vec![listed()])?;
    if naming(&flight) == 0 {
        return Err("no call named the retired writer".to_owned());
    }
    let mut run = Unsealed {
        calls: 0,
        ended: 0,
        queries: 0,
        waits: Vec::new(),
        after: 0.0,
    };
    let ends = |effects: &[Effect]| {
        let ended = |effect: &&Effect| matches!(effect, Effect::Ended(Err(_)));
        effects.iter().filter(ended).count()
    };
    let lose = |driver: &mut Driven, now, socket, reason: &str, code| {
        driver.input(
            now,
            Input::Closed {
                socket,
                reason: reason.to_owned(),
                code,
            },
        );
    };
    let mut now = value::Time::ZERO;
    for _ in 0..times {
        let Some(request) = requested(&flight) else {
            return Ok(run);
        };
        let answer = match failing {
            Failure::Unbound => Some(format!(
                r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[],"unbound":true,{TRACE}}}}}"#
            )),
            Failure::Untyped => Some(format!(
                r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"Too many reads in a single function execution"}}"#
            )),
            Failure::Limited => None,
        };
        match &answer {
            Some(text) => driver.input(now, Input::Frame { socket, text }),
            None => lose(&mut driver, now, socket, "TooManyReads", Some(1011)),
        }
        if let Failure::Unbound = failing {
            lose(&mut driver, now, socket, "lost", None);
        }
        run.ended += ends(&driver.effects());
        let Some((dialed, wait, effects)) = redialed(&mut driver, &mut now, socket) else {
            return Ok(run);
        };
        run.waits.push(wait);
        run.calls += naming(&effects);
        run.queries += readded(&effects);
        run.ended += ends(&effects);
        (socket, flight) = (dialed, effects);
    }
    let Some(request) = requested(&flight) else {
        return Ok(run);
    };
    let text = format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[],{TRACE}}}}}"#
    );
    driver.input(
        now,
        Input::Frame {
            socket,
            text: &text,
        },
    );
    lose(&mut driver, now, socket, "lost", None);
    run.ended += ends(&driver.effects());
    if let Some((_, wait, effects)) = redialed(&mut driver, &mut now, socket) {
        run.after = wait;
        if naming(&effects) > 0 {
            return Err("a sealed writer was named again".to_owned());
        }
    }
    Ok(run)
}

/// The calls naming a retired writer while a record that failed untyped beside it goes alone, and
/// once that record is answered (docs/spec/sync/push.yaml, Resent; docs/spec/sync/reclaim.yaml,
/// Sealed).
fn accompanied(dir: &Path) -> Result<(usize, usize), String> {
    let (store, entropy) = laid(dir, "accompanied")?;
    store.replica().id().map_err(|error| error.to_string())?;
    store.replica().fresh().map_err(|error| error.to_string())?;
    queue(&store, "beside", None).map_err(|error| error.to_string())?;
    let (mut driver, socket, flight) = linked(store, entropy)?;
    if naming(&flight) != 1 || records(&flight).len() != 1 {
        return Err("no one call carried the record and named the retired writer".to_owned());
    }
    let now = value::Time::ZERO;
    let request = requested(&flight).ok_or("the driver sent no push")?;
    let text = format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"Too many reads in a single function execution"}}"#
    );
    driver.input(
        now,
        Input::Frame {
            socket,
            text: &text,
        },
    );
    let socket = connected(&driver.effects()).ok_or("the driver left no session")?;
    driver.input(
        now,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    let lone = driver.effects();
    if records(&lone).len() != 1 {
        return Err("the record did not go alone".to_owned());
    }
    let request = requested(&lone).ok_or("the driver sent no push")?;
    let text = format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{{"outcome":"none","readyThrough":0,"effects":{{"inserts":[["hosted0"]]}}}}],{TRACE}}}}}"#
    );
    driver.input(
        now,
        Input::Frame {
            socket,
            text: &text,
        },
    );
    Ok((naming(&lone), naming(&driver.effects())))
}

/// The verdicts of [`sized`]: whether each holds.
fn sizes(dir: &Path) -> Result<bool, String> {
    let sizes = sized(dir, "halved", (8, 5), &[None, None])?;
    let halved = report(
        "resent: a push of 8 records failed whole twice, 5 more made between, then every push answered",
        "records each push carried, fewest and most once it failed",
        1,
        as_i64(sizes.iter().skip(2).copied().min().unwrap_or(0)),
        as_i64(sizes.iter().skip(2).copied().max().unwrap_or(0)),
        "8, 4, then 2 a push until all 13 are filed",
        sizes == [8, 4, 2, 2, 2, 2, 2, 2, 1],
    );
    let sizes = sized(dir, "fitted", (40, 0), &[Some(3), Some(3)])?;
    let fitted = report(
        "sized: a push of 40 records filed 3, the next filed 3, then every push filed whole",
        "records the push after the first carried, and the last",
        1,
        as_i64(sizes.get(1).copied().unwrap_or(0)),
        as_i64(sizes.last().copied().unwrap_or(0)),
        "40, then twice what the last filed: 6, 6, 12, and the 16 left",
        sizes == [40, 6, 6, 12, 16],
    );
    Ok(halved && fitted)
}

/// The records each push carried of a device that queued `queued.0`, and `queued.1` more before its
/// second push was answered: the deployment filed as many of the first pushes' records as `filed`
/// says, none where it failed the push whole, and every record of each push after those
/// (docs/spec/sync/push.yaml, Sized).
fn sized(
    dir: &Path,
    name: &str,
    queued: (usize, usize),
    filed: &[Option<usize>],
) -> Result<Vec<usize>, String> {
    let (store, entropy) = laid(dir, name)?;
    let fill = |from: usize, to: usize| {
        (from..to).try_for_each(|at| {
            queue(&store, &format!("s{at}"), None).map_err(|error| error.to_string())
        })
    };
    fill(0, queued.0)?;
    let (mut driver, socket, mut flight) = linked(Arc::clone(&store), entropy)?;
    let mut sizes = Vec::new();
    while let Some(request) = requested(&flight) {
        let carried = records(&flight);
        sizes.push(carried.len());
        let filed = filed.get(sizes.len() - 1).copied();
        let result = if let Some(None) = filed {
            r#""success":false,"result":"Server Error""#.to_owned()
        } else {
            let answers: Vec<String> = carried
                .iter()
                .take(filed.flatten().unwrap_or(usize::MAX))
                .map(|record| {
                    let counter = record["c"].as_i64().unwrap_or(-1);
                    format!(
                        r#"{{"outcome":"none","readyThrough":{counter},"effects":{{"inserts":[["hosted{counter}"]]}}}}"#
                    )
                })
                .collect();
            format!(
                r#""success":true,"result":{{"answers":[{}],{TRACE}}}"#,
                answers.join(",")
            )
        };
        if sizes.len() == 2 {
            fill(queued.0, queued.0 + queued.1)?;
        }
        let text = format!(r#"{{"type":"MutationResponse","requestId":{request},{result}}}"#);
        driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket,
                text: &text,
            },
        );
        flight = driver.effects();
    }
    Ok(sizes)
}

/// How a record prepared again after `stale` goes once a socket closed under it.
struct Restaled {
    /// The refusals it is sent as after its shared session closed.
    shared: usize,
    /// Its prepared calls on the session after that.
    prepared: usize,
    /// The query sets sent on that session.
    queries: usize,
    /// The refusals it is sent as after the session it was alone on closed too.
    alone: usize,
}

/// The records the calls among `effects` carry.
fn records(effects: &[Effect]) -> Vec<serde_json::Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { frame, .. } => serde_json::from_str::<serde_json::Value>(frame).ok(),
            _ => None,
        })
        .filter(|frame| frame["type"] == "Mutation")
        .filter_map(
            |mut frame| match frame["args"][0]["request"]["records"].take() {
                serde_json::Value::Array(records) => Some(records),
                _ => None,
            },
        )
        .flatten()
        .collect()
}

/// A held page's device whose record the deployment answered `stale`: the record prepared again, its
/// socket closed 1011 naming a limit, as the page's query past it closes one, and closed so again
/// (docs/spec/sync/push.yaml, Resent).
fn restaled(dir: &Path) -> Result<Restaled, String> {
    let (store, entropy) = laid(dir, "restaled")?;
    queue(&store, "stale", None).map_err(|error| error.to_string())?;
    let (mut driver, socket, flight) = scoped(store, entropy, vec![listed()])?;
    let request = requested(&flight).ok_or("the driver sent no push")?;
    let mut now = value::Time::ZERO;
    let text = format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{{"outcome":"stale"}}],{TRACE}}}}}"#
    );
    driver.input(
        now,
        Input::Frame {
            socket,
            text: &text,
        },
    );
    let refusals = |effects: &[Effect]| {
        let sent = records(effects);
        sent.iter().filter(|sent| !sent["x"].is_null()).count()
    };
    let prepared = |effects: &[Effect]| {
        let sent = records(effects);
        sent.iter().filter(|sent| sent["v"] == true).count()
    };
    if prepared(&driver.effects()) != 1 {
        return Err("the record did not go again prepared".to_owned());
    }
    let mut close = |driver: &mut Driven, socket| {
        driver.input(
            now,
            Input::Closed {
                socket,
                reason: "TooManyReads".to_owned(),
                code: Some(1011),
            },
        );
        let mut effects = driver.effects();
        let (socket, _, opened) =
            redialed(driver, &mut now, socket).ok_or("the driver ended on the close")?;
        effects.extend(opened);
        // A record that goes alone leaves the session that dialed.
        let Some(dialed) = connected(&effects).filter(|dialed| *dialed != socket) else {
            return Ok((socket, effects));
        };
        driver.input(
            now,
            Input::Connected {
                socket: dialed,
                result: Ok(()),
            },
        );
        effects.extend(driver.effects());
        Ok::<_, String>((dialed, effects))
    };
    let (socket, first) = close(&mut driver, socket)?;
    let (_, second) = close(&mut driver, socket)?;
    let sets = |effect: &&Effect| {
        matches!(effect, Effect::Send { socket: on, frame }
            if *on == socket && frame.contains(r#""type":"ModifyQuerySet""#))
    };
    Ok(Restaled {
        shared: refusals(&first),
        prepared: prepared(&first),
        queries: first.iter().filter(sets).count(),
        alone: refusals(&second),
    })
}

fn dispatched(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, mut entropy) = store(dir, &format!("dispatch-{n}"))?;
    (|| {
        prepare(&store, &schema())?;
        queue(&store, "q0", None)?;
        let unsettled = crate::fixture::minted("notes", 0);
        for at in 1..n {
            queue(&store, &format!("q{at}"), Some(&unsettled))?;
        }
        Ok::<_, storage::StorageError>(())
    })()
    .map_err(|error| error.to_string())?;
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let socket = reconnecting(&mut driver)?;
    let (usage, ()) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Connected {
                socket,
                result: Ok(()),
            },
        );
    });
    let records = driver
        .effects()
        .iter()
        .find_map(|effect| {
            let Effect::Send { frame, .. } = effect else {
                return None;
            };
            let frame: serde_json::Value = serde_json::from_str(frame).ok()?;
            frame["args"][0]["request"]["records"]
                .as_array()
                .map(Vec::len)
        })
        .ok_or("the connecting turn sent no push")?;
    Ok(usage.blocks / u64::try_from(records).unwrap_or(u64::MAX))
}

fn answered(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, entropy) = crowded(dir, &format!("settle-{n}"), 1)?;
    let (mut driver, socket, flight) = linked(store, entropy)?;
    let request = requested(&flight).ok_or("the driver sent no push")?;
    let rows = (0..n)
        .map(|at| format!(r#"{{"table":"notes","rowId":"k{at}","fields":{{"body":"x"}}}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let text = response(
        request,
        &format!(
            r#"{{"outcome":"none","readyThrough":0,"rows":[[{rows}]],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
        ),
    );
    let (usage, ()) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket,
                text: &text,
            },
        );
    });
    accepted(&mut driver)?;
    let frame = u64::try_from(text.len()).unwrap_or(u64::MAX).max(1);
    let per = usage.allocated * 100 / frame;
    println!(
        "settle: a row at {n} rows: {frame} frame bytes, {} allocations, {} bytes allocated, {}.{:02} B allocated a frame byte, peak {} B, left live {} B",
        usage.blocks,
        usage.allocated,
        per / 100,
        per % 100,
        usage.peak,
        usage.live
    );
    Ok(usage.blocks)
}

const NAMES: [&str; 12] = [
    "_id",
    "_creationTime",
    "body",
    "title",
    "tags",
    "",
    "a",
    "é",
    "日本",
    "𝄞",
    "_x",
    "z",
];

const COLLABORATIVE: [&str; 2] = ["body", "tags"];

fn drawn(random: &mut crate::fixture::Random, depth: usize) -> Value {
    let kinds = if depth >= 4 { 9 } else { 11 };
    match random.next() % kinds {
        0 => Value::Null,
        1 => Value::Boolean(random.next() % 2 == 0),
        2 => Value::Int64(match random.next() % 5 {
            0 => i64::MIN,
            1 => i64::MAX,
            2 => 0,
            3 => -1,
            _ => random.next().cast_signed(),
        }),
        3 => Value::Float64(match random.next() % 9 {
            0 => -0.0,
            1 => 0.0,
            2 => f64::NAN,
            3 => f64::INFINITY,
            4 => f64::NEG_INFINITY,
            5 => f64::MIN_POSITIVE / 4.0,
            6 => 1.0,
            _ => f64::from_bits(random.next()),
        }),
        4 => Value::String(NAMES[(random.next() % 12) as usize].to_owned()),
        5 => Value::String(crate::fixture::minted(
            ["notes", "t", "日本"][(random.next() % 3) as usize],
            (random.next() % 1000) as usize,
        )),
        6 => Value::Bytes(
            (0..random.next() % 9)
                .map(|_| random.next().to_le_bytes()[0])
                .collect(),
        ),
        7 => Value::CommitTs,
        8 => Value::String("x".repeat((random.next() % 300) as usize)),
        9 => Value::Array(
            (0..random.next() % 4)
                .map(|_| drawn(random, depth + 1))
                .collect(),
        ),
        _ => {
            let mut object = Object::new();
            for _ in 0..random.next() % 5 {
                let name = NAMES[(random.next() % 12) as usize];
                object.insert(name, drawn(random, depth + 1));
            }
            Value::Object(object)
        }
    }
}

fn row(random: &mut crate::fixture::Random) -> Object {
    let mut object = Object::new();
    if random.next() % 8 != 0 {
        object.insert(
            "_id",
            Value::String(crate::fixture::minted(
                "notes",
                (random.next() % 1000) as usize,
            )),
        );
        object.insert(
            "_creationTime",
            Value::Float64(f64::from(
                u32::try_from(random.next() % 1_000_000).unwrap_or_default(),
            )),
        );
    }
    for _ in 0..random.next() % 6 {
        let name = NAMES[(random.next() % 12) as usize];
        object.insert(name, drawn(random, 0));
    }
    object
}

/// Convex's JSON of `value`, `None` for one JSON has no spelling of.
fn spelled(value: &Value, out: &mut String) -> Option<()> {
    let special = |bytes: [u8; 8], key: &str| format!(r#"{{"${key}":"{}"}}"#, base64(&bytes));
    match value {
        Value::Null => out.push_str("null"),
        Value::Boolean(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Int64(number) => out.push_str(&special(number.to_le_bytes(), "integer")),
        Value::Float64(number) => {
            if number.is_finite() && (*number != 0.0 || number.is_sign_positive()) {
                out.push_str(&number.to_string());
            } else {
                out.push_str(&special(number.to_le_bytes(), "float"));
            }
        }
        Value::String(text) => out.push_str(&serde_json::to_string(text).ok()?),
        Value::Bytes(bytes) => {
            out.push_str(r#"{"$bytes":""#);
            out.push_str(&base64(bytes));
            out.push_str(r#""}"#);
        }
        Value::CommitTs => return None,
        Value::Array(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                spelled(item, out)?;
            }
            out.push(']');
        }
        Value::Object(object) => {
            out.push('{');
            for (at, (name, item)) in object.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(name).ok()?);
                out.push(':');
                spelled(item, out)?;
            }
            out.push('}');
        }
    }
    Some(())
}

/// The mismatches of `rows` drawn rows, hashed as a tree by `plain` and read off their encoding by
/// `plain_encoded`: on the row's own encoding, on its Convex JSON read by `storage::json::encode`,
/// and on `rows` single-byte corruptions of the encoding that the reader still accepts, which must
/// be the canonical encoding of what they decode to. Answers `(mismatches, accepted corruptions,
/// rows spelled in JSON)`.
fn digested(rows: usize, seed: u64) -> (usize, usize, usize) {
    let mut random = crate::fixture::Random(seed);
    let (mut wrong, mut accepted, mut json) = (0, 0, 0);
    let collaborative = COLLABORATIVE.as_slice();
    let check = |bytes: &[u8]| -> Option<bool> {
        let tree = Value::decode(bytes).ok()?;
        let Value::Object(object) = &tree else {
            return None;
        };
        let entries = value::Entries::new(bytes).ok()?;
        Some(
            AuthoritativeRow::plain(Some(object), collaborative)
                == AuthoritativeRow::plain_encoded(Some(entries), collaborative)
                && tree.encode() == bytes,
        )
    };
    for _ in 0..rows {
        let object = row(&mut random);
        let tree = Value::Object(object);
        let bytes = tree.encode();
        wrong += usize::from(check(&bytes) != Some(true));
        wrong += usize::from(
            AuthoritativeRow::plain(None, collaborative)
                != AuthoritativeRow::plain_encoded(None, collaborative),
        );
        let mut text = String::new();
        if spelled(&tree, &mut text).is_some() {
            json += 1;
            wrong += usize::from(storage::json::encode(&text).ok().as_deref() != Some(&bytes[..]));
        }
        let mut broken = bytes;
        for _ in 0..=random.next() % 2 {
            let at = usize::try_from(random.next() % broken.len() as u64).unwrap_or_default();
            broken[at] = random.next().to_le_bytes()[0];
        }
        if value::Entries::new(&broken).is_ok() {
            accepted += 1;
            wrong += usize::from(check(&broken) == Some(false));
        }
    }
    (wrong, accepted, json)
}

fn digests() -> bool {
    let (small, large) = (digested(2_000, 0x9E37_79B9), digested(20_000, 0x85EB_CA6B));
    println!(
        "plain digest: 2,000 rows {} mismatches ({} corruptions accepted, {} spelled in JSON); 20,000 rows {} mismatches ({} accepted, {} JSON)",
        small.0, small.1, small.2, large.0, large.1, large.2
    );
    report(
        "settle: plain digest of an answered row",
        "mismatches against the tree's",
        2_000,
        as_i64(small.0),
        as_i64(large.0),
        "== 0",
        small.0 == 0 && large.0 == 0 && small.1 > 0 && small.2 > 0,
    )
}

fn pending(dir: &Path, n: usize) -> Result<(u64, u64), String> {
    let (store, mut entropy) = crowded(dir, &format!("pending-{n}"), n)?;
    let mut driver = open(
        Arc::clone(&store),
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    attached(&mut driver)?;
    driver.effects();
    let pull = |call| Input::Call {
        call,
        command: Command::Pull {
            local_progress: false,
        },
    };
    driver.input(value::Time::ZERO, pull(2));
    driver.effects();
    let before = store.maintenance().steps();
    let (usage, ()) = HEAP.measure(|| driver.input(value::Time::ZERO, pull(3)));
    let steps = store.maintenance().steps() - before;
    let mutations = driver.effects().iter().find_map(|effect| match effect {
        Effect::Answer {
            call: 3,
            answer: Ok(remote::Answered::Tick(tick)),
        } => tick.pending.as_ref().map(|pending| pending.mutations),
        _ => None,
    });
    if mutations != Some(n) {
        return Err(format!("the pull answered {mutations:?} pending, not {n}"));
    }
    Ok((steps, usage.blocks))
}

fn fronted(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, _) = crowded(dir, &format!("front-{n}"), n)?;
    let before = store.maintenance().steps();
    store.fields().acked().map_err(|error| error.to_string())?;
    Ok(store.maintenance().steps() - before)
}

fn framed(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, entropy) = crowded(dir, &format!("frame-{n}"), 0)?;
    let (mut driver, socket, _) = linked(store, entropy)?;
    let mut text = "{\"type\":\"Ping\"}".to_owned();
    text.extend(std::iter::repeat_n(' ', n));
    let mut writer = value::Writer::new();
    writer.str(&text);
    let buffer = writer.finish();
    let (usage, ()) = HEAP.measure(|| {
        let mut reader = value::Reader::new(&buffer);
        if let Ok(text) = reader.text() {
            driver.input(value::Time::ZERO, Input::Frame { socket, text });
        }
    });
    Ok(usage.allocated)
}

/// The allocations of a transition that holds a page of `n` rows, and of taking that page up as a
/// watch answer, every row whole (docs/spec/sync/pages.yaml, Watch).
fn answer(n: usize) -> Result<(u64, u64), String> {
    let mut client = SyncClient::new();
    let path: UdfPath = "embedded:pull".parse().map_err(|_| "a function path")?;
    let subscriber = client.subscribe(path, Object::new());
    let row = |at: usize, fields: Option<Value>| {
        let mut row = Object::new();
        row.insert("table", Value::String("notes".into()));
        row.insert("rowId", Value::String(format!("r{at}")));
        if let Some(fields) = fields {
            row.insert("fields", fields);
        }
        Value::Object(row)
    };
    let mut body = Object::new();
    body.insert("body", Value::String("x".into()));
    let mut result = Object::new();
    result.insert("page", Value::Array(vec![Value::Null; n]));
    result.insert("isDone", Value::Boolean(true));
    result.insert("continueCursor", Value::String("c".into()));
    let mut page = Object::new();
    page.insert(
        "changes",
        Value::Array(
            (0..n)
                .map(|at| row(at, Some(Value::Object(body.clone()))))
                .collect(),
        ),
    );
    page.insert("files", Value::Array(Vec::new()));
    page.insert(
        "result",
        Value::String(storage::json::text(&Value::Object(result))),
    );
    let end = StateVersion {
        query_set: 1,
        identity: 0,
        ts: Timestamp::decode(1).map_err(|error| error.to_string())?,
    };
    let transition = ServerMessage::Transition {
        start_version: StateVersion {
            query_set: 0,
            identity: 0,
            ts: Timestamp::MIN,
        },
        end_version: end,
        modifications: vec![StateModification::QueryUpdated {
            query_id: subscriber.query(),
            value: remote::sync::Returned::written(&Value::Object(page)),
            log_lines: LogLinesMessage(Vec::new()),
            journal: None,
        }],
        client_clock_skew: None,
        server_ts: None,
    };
    let (received, applied) = HEAP.measure(|| client.receive_message(transition));
    applied?;
    let (taken, watched) = HEAP.measure(|| match client.lift(subscriber) {
        Some(FunctionResult::Value(value)) => {
            PageAnswer::decode(value.shared(), "page".to_owned(), Value::Null).map(drop)
        }
        _ => Ok(()),
    });
    watched.map_err(|error| error.to_string())?;
    Ok((received.blocks, taken.blocks))
}

/// The gates of the turn that takes up one changed row's answer at `n` and `10n` rows: the page
/// decoded whole grows with it (docs/spec/sync/pages.yaml, Watch); the changed row landed and the
/// rest of the turn stay within 1.2x, and so do the bytes naming what the answer moved of the
/// page's membership (docs/spec/sync/pages.yaml, Unchanged).
fn turned(small: &Changed, large: &Changed) -> bool {
    let mut held = true;
    held &= super::linear(
        "L2",
        "answer: the turn: the page decoded (rows: fetched)",
        "allocations",
        100,
        small.phased.0,
        large.phased.0,
    );
    let rest = |changed: &Changed| {
        changed
            .turn
            .0
            .saturating_sub(changed.phased.0 + changed.phased.1)
    };
    for (gate, at, at_m) in [
        (
            "answer: the turn: the changed row landed (rows: apply)",
            small.phased.1,
            large.phased.1,
        ),
        (
            "answer: the turn: the rest of the turn",
            rest(small),
            rest(large),
        ),
    ] {
        held &= report(
            gate,
            "allocations",
            100,
            i64::try_from(at).unwrap_or(i64::MAX),
            i64::try_from(at_m).unwrap_or(i64::MAX),
            "<= 1.2x",
            5 * at_m <= 6 * at,
        );
    }
    held &= report(
        "answer: the turn: the page's membership moved (rows: unchanged)",
        "bytes allocated",
        100,
        i64::try_from(small.membership).unwrap_or(i64::MAX),
        i64::try_from(large.membership).unwrap_or(i64::MAX),
        "<= 1.2x",
        5 * large.membership <= 6 * small.membership,
    );
    held
}

/// The gates of a burst of changed watched pages, and of one page's acknowledgement.
fn watched(dir: &Path) -> Result<bool, String> {
    let (small, large) = (burst(dir, 200)?, burst(dir, 2_000)?);
    let mut held = super::linear(
        "L2",
        "rows burst: a changed page",
        "allocations",
        200,
        small,
        large,
    );
    let (small, large) = (changed(dir, 100)?, changed(dir, 1_000)?);
    held &= super::flat(
        "L2",
        "rows: one changed row's watch",
        "bytes",
        100,
        small.frame,
        large.frame,
    );
    held &= super::linear(
        "L2",
        "rows: one changed row's answer",
        "bytes",
        100,
        small.wire,
        large.wire,
    );
    held &= turned(&small, &large);
    for (gate, unit, at, at_m) in [
        (
            "answer: the turn",
            "bytes allocated",
            small.turn.1,
            large.turn.1,
        ),
        (
            "answer: decoding",
            "allocations",
            small.decode.0,
            large.decode.0,
        ),
        (
            "answer: decoding",
            "bytes allocated",
            small.decode.1,
            large.decode.1,
        ),
    ] {
        held &= super::linear("L2", gate, unit, 100, at, at_m);
    }
    held &= super::flat(
        "L2",
        "answer: store",
        "bytes written",
        100,
        small.written,
        large.written,
    );
    held &= membered(dir)?;
    let limit = value::Limits::ARRAY_ITEMS;
    let opened = capped(dir, limit + 8)?;
    held &= report(
        "open: no capability, no call",
        "fields",
        limit + 8,
        as_i64(limit + 8),
        as_i64(opened),
        "= 0",
        opened == 0,
    );
    Ok(held)
}

/// The reads answered, the reads refused and the failing read's refusals when `n` reads of one
/// keyring are handed with one more whose run fails (docs/spec/sync/remote.yaml, Keyrings): only that one is
/// refused, as its own query would be.
fn refused_alone(dir: &Path, n: usize) -> Result<(usize, usize, usize), String> {
    let mut deployment = watching(dir, &format!("refused-{n}"), 1, Some("unauthenticated"))?;
    let read = |row: String| {
        let mut args = Object::with_capacity(2);
        args.insert("root", value::Value::String("r".to_owned()));
        args.insert("member", value::Value::String(row));
        remote::KeyringRead {
            path: "_embedded/keyrings:wrap".to_owned(),
            args,
        }
    };
    let reads = (0..n)
        .map(|at| (format!("find:t:{at}"), read(at.to_string())))
        .chain(std::iter::once((
            "fail:t".to_owned(),
            read("fail".to_owned()),
        )))
        .collect();
    deployment
        .driver
        .keyrings(value::Time::ZERO, whole(reads), Vec::new(), false);
    for _ in 0..8 {
        deployment.drain()?;
    }
    let (mut answered, mut refused, mut failed) = (0, 0, 0);
    for answer in deployment.driver.keyring_answers() {
        match answer {
            remote::KeyringAnswer::Read { result: Ok(_), .. } => answered += 1,
            remote::KeyringAnswer::Read {
                key,
                result: Err(_),
            } if key == "fail:t" => failed += 1,
            remote::KeyringAnswer::Read { result: Err(_), .. } => refused += 1,
            _ => {}
        }
    }
    Ok((answered, refused, failed))
}

/// The most reads one `_embedded/keyrings:reads` subscription asks when `n` keyrings' entries and
/// wrap reads are handed in one turn, which is what a write to one of those keyrings reruns
/// (docs/spec/sync/remote.yaml, Keyrings).
fn rerun_by_ring(dir: &Path, n: usize) -> Result<usize, String> {
    let mut deployment = watching(dir, &format!("rings-{n}"), 1, Some("unauthenticated"))?;
    let read = |path: &str, root: &str| {
        let mut args = Object::with_capacity(1);
        args.insert("root", value::Value::String(root.to_owned()));
        remote::KeyringRead {
            path: path.to_owned(),
            args,
        }
    };
    let reads = (0..n)
        .flat_map(|at| {
            let root = format!("r{at}");
            [
                (
                    format!("entries:{root}"),
                    read("_embedded/keyrings:entries", &root),
                ),
                (
                    format!("wrap:{root}"),
                    read("_embedded/keyrings:wrap", &root),
                ),
            ]
        })
        .collect();
    deployment
        .driver
        .keyrings(value::Time::ZERO, whole(reads), Vec::new(), false);
    let mut most = 0;
    loop {
        let frames = deployment.sent();
        if frames.is_empty() {
            break;
        }
        for frame in &frames {
            let frame: serde_json::Value =
                serde_json::from_str(frame).map_err(|error| error.to_string())?;
            for add in frame["modifications"].as_array().into_iter().flatten() {
                if add["type"] == "Add" && add["udfPath"] == "_embedded/keyrings:reads" {
                    most = most.max(add["args"][0]["reads"].as_array().map_or(0, Vec::len));
                }
            }
        }
        deployment.reply(&frames)?;
    }
    Ok(most)
}

/// The keys asked by more than one live `_embedded/keyrings:reads` subscription, and the reads
/// answered, once `n` reads of one keyring are handed to a deployment whose run answers half of them
/// (docs/spec/sync/remote.yaml, Keyrings).
fn stopped_short(dir: &Path, n: usize) -> Result<(usize, usize), String> {
    let mut deployment = watching(dir, &format!("short-{n}"), 1, Some("unauthenticated"))?;
    deployment.cut = Some(n / 2);
    let reads = (0..n)
        .map(|at| {
            let mut args = Object::with_capacity(2);
            args.insert("root", value::Value::String("r".to_owned()));
            args.insert("member", value::Value::String(at.to_string()));
            let read = remote::KeyringRead {
                path: "_embedded/keyrings:wrap".to_owned(),
                args,
            };
            (format!("wrap:r:{at}"), read)
        })
        .collect();
    deployment
        .driver
        .keyrings(value::Time::ZERO, whole(reads), Vec::new(), false);
    for _ in 0..8 {
        deployment.drain()?;
    }
    let mut asked: BTreeMap<&str, usize> = BTreeMap::new();
    for key in deployment.keyed.values().flatten() {
        *asked.entry(key).or_default() += 1;
    }
    let twice = asked.values().filter(|count| **count > 1).count();
    let answered = deployment
        .driver
        .keyring_answers()
        .iter()
        .filter(|answer| matches!(answer, remote::KeyringAnswer::Read { result: Ok(_), .. }))
        .count();
    Ok((twice, answered))
}

/// The held reads the driver visits taking the answers of `n` reads each asked alone
/// (docs/spec/sync/remote.yaml, Keyrings; Principle 7).
fn visited(dir: &Path, n: usize) -> Result<usize, String> {
    let mut deployment = watching(dir, &format!("visited-{n}"), 1, Some("unauthenticated"))?;
    let reads = (0..n)
        .map(|at| {
            let mut args = Object::with_capacity(1);
            args.insert("row", value::Value::String(at.to_string()));
            let read = remote::KeyringRead {
                path: "_embedded/keyrings:find".to_owned(),
                args,
            };
            (format!("find:t:{at}"), read)
        })
        .collect();
    deployment
        .driver
        .keyrings(value::Time::ZERO, whole(reads), Vec::new(), false);
    for _ in 0..8 {
        deployment.drain()?;
    }
    Ok(deployment.driver.keyring_visits())
}

/// Every read as one source's, the whole of what the core's keys ask.
fn whole(reads: BTreeMap<String, remote::KeyringRead>) -> remote::KeyringReads {
    remote::KeyringReads::Whole(BTreeMap::from([(remote::KeyringSource::Own, reads)]))
}

/// The keyring gates: a read whose run fails is refused alone, a write to one keyring reruns only
/// that keyring's reads, an answer that stops short asks no read twice, and taking an answer
/// visits only its batch's reads (docs/spec/sync/remote.yaml, Keyrings).
fn keyrings(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let ((twice, answered), (twice_m, answered_m)) =
        (stopped_short(dir, n)?, stopped_short(dir, 10 * n)?);
    let mut held = report(
        "keyrings: an answer that stops short asks no read twice",
        "reads asked twice",
        n,
        as_i64(twice),
        as_i64(twice_m),
        "none, every read answered",
        twice + twice_m == 0 && answered == n && answered_m == 10 * n,
    );
    let (visits, visits_m) = (visited(dir, n)? / n, visited(dir, 10 * n)? / (10 * n));
    held &= report(
        "keyrings: taking an answer visits only its batch's reads",
        "reads visited a read",
        n,
        as_i64(visits),
        as_i64(visits_m),
        "at most twice at 10n",
        visits_m <= 2 * visits.max(1),
    );
    let (rerun, rerun_m) = (rerun_by_ring(dir, n)?, rerun_by_ring(dir, 10 * n)?);
    held &= report(
        "keyrings: a write to one keyring reruns its reads alone",
        "reads rerun a write",
        n,
        as_i64(rerun),
        as_i64(rerun_m),
        "its keyring's 2, whatever the keyrings held",
        rerun == 2 && rerun_m == 2,
    );
    let (answered, refused, failed) = refused_alone(dir, n)?;
    let (answered_m, refused_m, failed_m) = refused_alone(dir, 10 * n)?;
    held &= report(
        "keyrings: a read whose run fails refuses it alone",
        "reads refused beside it",
        n,
        as_i64(refused),
        as_i64(refused_m),
        "none, every other read answered and the failing one refused once",
        refused + refused_m == 0
            && answered == n
            && answered_m == 10 * n
            && failed == 1
            && failed_m == 1,
    );
    Ok(held)
}

/// The keyring subscriptions sent, the restarts kept and the reads answered again when a session
/// holding `n` keyring reads authenticates in place and keeps the store's partition, and whether
/// the restart came before every answer (docs/spec/sync/remote.yaml, Keyrings).
fn rekeyed(dir: &Path, n: usize) -> Result<(usize, usize, usize, bool), String> {
    let keyed = |frames: &[String]| {
        frames
            .iter()
            .filter_map(|frame| serde_json::from_str::<serde_json::Value>(frame).ok())
            .filter(|frame| frame["type"] == "ModifyQuerySet")
            .flat_map(|frame| {
                frame["modifications"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .filter(|add| add["type"] == "Add" && add["udfPath"] == "_embedded/keyrings:reads")
            .map(|add| add["args"][0]["reads"].as_array().map_or(0, Vec::len))
            .sum::<usize>()
    };
    let mut deployment = watching(dir, &format!("rekeyed-{n}"), 1, Some("unauthenticated"))?;
    let reads = (0..n)
        .map(|at| {
            let mut args = Object::with_capacity(1);
            args.insert("row", value::Value::String(at.to_string()));
            let read = remote::KeyringRead {
                path: "_embedded/keyrings:find".to_owned(),
                args,
            };
            (format!("find:t:{at}"), read)
        })
        .collect();
    deployment
        .driver
        .keyrings(value::Time::ZERO, whole(reads), Vec::new(), false);
    deployment.drain()?;
    let taken = deployment
        .driver
        .keyring_answers()
        .iter()
        .filter(|answer| matches!(answer, remote::KeyringAnswer::Read { .. }))
        .count();
    if taken != n {
        return Err(format!(
            "{taken} of {n} keyring reads answered before the authentication"
        ));
    }
    deployment.input(Input::Call {
        call: 3,
        command: Command::Authenticate { provider: None },
    });
    let mut subscribed = 0;
    loop {
        let frames = deployment.sent();
        if frames.is_empty() {
            break;
        }
        subscribed += keyed(&frames);
        deployment.reply(&frames)?;
    }
    let identity = deployment
        .identity
        .ok_or("the session read no identity as it authenticated")?;
    deployment.transition(deployment.version.0, &[(identity, signed_out())]);
    loop {
        let frames = deployment.sent();
        if frames.is_empty() {
            break;
        }
        subscribed += keyed(&frames);
        deployment.reply(&frames)?;
    }
    let answers = deployment.driver.keyring_answers();
    let restarts = answers
        .iter()
        .filter(|answer| matches!(answer, remote::KeyringAnswer::Restarted))
        .count();
    let read = answers
        .iter()
        .filter(|answer| matches!(answer, remote::KeyringAnswer::Read { .. }))
        .count();
    let first = matches!(answers.first(), Some(remote::KeyringAnswer::Restarted));
    Ok((subscribed, restarts, read, first))
}

/// A driver on one socket and the versions its deployment's transitions move it through.
struct Switched {
    driver: Driven,
    socket: u32,
    /// The query set and identity versions of what the driver sent.
    sent: (u64, u64),
    /// The version the driver's last transition ended at, its time counted.
    held: (u64, u64, u64),
}

impl Switched {
    /// A session over a store bound to `from`, its socket open, and what it did on opening.
    fn open(dir: &Path, case: &str, from: Option<&str>) -> Result<(Self, Vec<Effect>), String> {
        let (store, mut entropy) = store(dir, &format!("switched-{case}"))?;
        (|| {
            prepare(&store, &schema())?;
            store
                .identity()
                .write(from.unwrap_or(SIGNED_OUT), None, None)
        })()
        .map_err(|error| error.to_string())?;
        let mut driver = open(
            store,
            value::Entropy::new(entropy.read()),
            Operations::default(),
        )?;
        let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
        let mut line = Self {
            driver,
            socket,
            sent: (0, 0),
            held: (0, 0, 0),
        };
        let effects = line.input(Input::Connected {
            socket,
            result: Ok(()),
        });
        Ok((line, effects))
    }

    fn effects(&mut self) -> Vec<Effect> {
        let effects = self.driver.effects();
        for effect in &effects {
            let Effect::Send { frame, .. } = effect else {
                continue;
            };
            let Ok(frame) = serde_json::from_str::<serde_json::Value>(frame) else {
                continue;
            };
            match frame["type"].as_str() {
                Some("ModifyQuerySet") => {
                    self.sent.0 = frame["newVersion"].as_u64().unwrap_or(self.sent.0);
                }
                Some("Authenticate") => self.sent.1 += 1,
                _ => {}
            }
        }
        effects
    }

    fn input(&mut self, input: Input<'_>) -> Vec<Effect> {
        self.driver.input(value::Time::ZERO, input);
        self.effects()
    }

    /// The deployment's transition carrying `modification`, run at the versions `at`.
    fn transition(&mut self, at: (u64, u64), modification: &str) -> Vec<Effect> {
        let (set, identity, ts) = self.held;
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":{identity},"ts":"{}"}},"endVersion":{{"querySet":{},"identity":{},"ts":"{}"}},"modifications":[{modification}]}}"#,
            timestamp(ts),
            at.0,
            at.1,
            timestamp(ts + 1)
        );
        self.held = (at.0, at.1, ts + 1);
        let socket = self.socket;
        self.input(Input::Frame {
            socket,
            text: &text,
        })
    }

    fn identified(&mut self, query: u64, at: (u64, u64), key: Option<&str>) -> Vec<Effect> {
        let updated = format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
            named_identity(key)
        );
        self.transition(at, &updated)
    }

    /// The host's `Authenticate`, as call `call`, under a provider whose token names `key`, or
    /// its `clearAuth`: every effect until the token is in.
    fn authenticate(&mut self, call: u64, key: Option<&str>) -> Result<Vec<Effect>, String> {
        let mut effects = self.input(Input::Call {
            call,
            command: Command::Authenticate {
                provider: key.map(|_| u32::try_from(call).unwrap_or(u32::MAX)),
            },
        });
        let Some(key) = key else {
            return Ok(effects);
        };
        let op = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Auth { op, .. } => Some(*op),
                _ => None,
            })
            .ok_or("the authentication asked for no token")?;
        effects.extend(self.input(Input::Token {
            op,
            result: Ok(Some(format!("token-{key}"))),
        }));
        Ok(effects)
    }
}

/// The partitions `effects` answer call 9 with.
fn settled_as(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Answer {
                call: 9,
                answer: Ok(remote::Answered::Identity(accepted)),
            } => Some(accepted.identity_key.clone()),
            _ => None,
        })
        .collect()
}

/// docs/spec/sync/auth/switch.yaml, `InPlace`: the token changing from `from`'s to `to`'s while a
/// session read waits. The deployment answers the read asked before the change as `from`, then a
/// read asked after it, if the driver asked one, as `to`.
fn switched(
    dir: &Path,
    case: &str,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<Vec<String>, String> {
    let (mut line, mut effects) = Switched::open(dir, case, from)?;
    if from.is_some() {
        effects = line.authenticate(2, from)?;
    }
    let (watched, _) = identity_read(&effects).ok_or("the session read no identity")?;
    line.identified(watched, line.sent, from);
    // A query refused for a reset makes the session read its identity again.
    let refused = format!(
        r#"{{"type":"QueryFailed","queryId":{watched},"errorMessage":"reset","errorData":{{"code":"EMBEDDED_PROTOCOL_MISMATCH","expected":["{}"]}},"logLines":[]}}"#,
        storage::CURRENT_WIRE_CONTRACT_ID
    );
    let (waiting, _) = identity_read(&line.transition(line.sent, &refused))
        .ok_or("the refused query started no identity read")?;
    let before = line.sent;
    let mut effects = line.authenticate(9, to)?;
    let after = identity_read(&effects).map(|(query, _)| query);
    effects.extend(line.identified(waiting, before, from));
    if let Some(after) = after {
        effects.extend(line.identified(after, line.sent, to));
    }
    Ok(settled_as(&effects))
}

/// docs/spec/sync/auth/switch.yaml, Refetch: a confirmed token read again, and none given, while
/// the identity read asked under it waits.
fn refetched_away(dir: &Path) -> Result<Vec<String>, String> {
    let (mut line, _) = Switched::open(dir, "refetch", None)?;
    let effects = line.authenticate(9, Some("user|a"))?;
    let (waiting, _) = identity_read(&effects).ok_or("the session read no identity")?;
    let before = line.sent;
    let op = line
        .transition(before, "")
        .iter()
        .find_map(|effect| match effect {
            Effect::Auth { op, .. } => Some(*op),
            _ => None,
        })
        .ok_or("the confirmed token was not read again")?;
    let mut effects = line.input(Input::Token {
        op,
        result: Ok(None),
    });
    let after = identity_read(&effects).map(|(query, _)| query);
    effects.extend(line.identified(waiting, before, Some("user|a")));
    if let Some(after) = after {
        effects.extend(line.identified(after, line.sent, None));
    }
    Ok(settled_as(&effects))
}

/// The gates of an identity read across a token change: a sign-in, a sign-out, a switch of
/// account and a refetch that signs out.
fn switches(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for (case, answered, to) in [
        (
            "sign-in",
            switched(dir, "sign-in", None, Some("user|a"))?,
            "user|a",
        ),
        (
            "sign-out",
            switched(dir, "sign-out", Some("user|a"), None)?,
            SIGNED_OUT,
        ),
        (
            "account switch",
            switched(dir, "account", Some("user|a"), Some("user|b"))?,
            "user|b",
        ),
        ("refetch", refetched_away(dir)?, SIGNED_OUT),
    ] {
        let stale = answered.iter().filter(|key| key.as_str() != to).count();
        held &= report(
            &format!("authenticate: {case} settled by a read asked before the token"),
            "answers naming another identity",
            1,
            as_i64(stale),
            as_i64(stale),
            "0, one answer naming the token's identity",
            answered == [to],
        );
    }
    Ok(held)
}

/// The gates of an in-place authentication: no held page taken up before the identity read
/// answers, and every one once it keeps the store's partition.
fn authenticated(dir: &Path, n: usize) -> Result<bool, String> {
    let mut held = true;
    let (before, kept, moved) = authenticate(dir, n)?;
    let (before_m, kept_m, moved_m) = authenticate(dir, 10 * n)?;
    held &= report(
        "authenticate: taken up before the identity",
        "pages",
        n,
        as_i64(before + moved),
        as_i64(before_m + moved_m),
        "none",
        before + moved + before_m + moved_m == 0,
    );
    held &= report(
        "authenticate: taken up in the partition kept",
        "pages",
        n,
        as_i64(kept),
        as_i64(kept_m),
        "every one",
        kept == n && kept_m == 10 * n,
    );
    let ((paused, kept, connects), (paused_m, moved, connects_m)) =
        (resent(dir, false)?, resent(dir, true)?);
    held &= report(
        "authenticate: a push sent again during it",
        "frames",
        1,
        as_i64(paused),
        as_i64(paused_m),
        "one each (none after)",
        paused == 1 && paused_m == 1 && kept == [0, 0] && moved == [0, 0],
    );
    held &= report(
        "authenticate: sockets opened through a drop",
        "connects",
        1,
        as_i64(connects),
        as_i64(connects_m),
        "one each, the session kept",
        connects == 1 && connects_m == 1,
    );
    let (keyed, restarts, read, first) = rekeyed(dir, n)?;
    let (keyed_m, restarts_m, read_m, first_m) = rekeyed(dir, 10 * n)?;
    held &= report(
        "authenticate: keyring reads subscribed again",
        "reads",
        n,
        as_i64(keyed),
        as_i64(keyed_m),
        "each held read once, answered again after one restart",
        keyed == n
            && keyed_m == 10 * n
            && read == n
            && read_m == 10 * n
            && restarts + restarts_m == 2
            && first
            && first_m,
    );
    let (early, after) = ordered(dir)?;
    held &= report(
        "authenticate: a mutation before the new token",
        "frames",
        1,
        as_i64(early),
        i64::from(!after),
        "none (then after Authenticate)",
        early == 0 && after,
    );
    held &= reasked(dir)? & switches(dir)?;
    let uploads = uploaded(dir)?;
    held &= report(
        "authenticate: a file stored during it",
        "upload calls",
        1,
        as_i64(uploads),
        as_i64(uploads),
        "one",
        uploads == 1,
    );
    let rebound = rebound(dir)?;
    held &= report(
        "authenticate: a push answered unbound before the identity",
        "pushes after it",
        1,
        as_i64(rebound),
        as_i64(rebound),
        "one",
        rebound == 1,
    );
    let (failed, stayed, waits) = unadopted(dir)?;
    held &= report(
        "identity: a move whose store write fails",
        "sessions started without the reconnect clock",
        1,
        i64::from(!waits),
        i64::from(!waits),
        &format!("none, ended transient {failed}, store stayed {stayed}"),
        failed && stayed && waits,
    );
    Ok(held)
}

/// The device's live bytes an entry while `n` subscriptions are held, the harness's own state shed
/// first, with the bytes it shed an entry, each driver part's, and the store's writes not yet
/// folded, its memtable, as made (in 64 KB chunks, freed whole by a fold) and as filled.
type Subscribed = (i64, i64, [i64; 6], [i64; 2], [i64; 4]);

fn subscribed(dir: &Path, n: usize) -> Result<Subscribed, String> {
    let (store, entropy) = store(dir, &format!("resident-{n}"))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let unfolded = |store: &EmbeddedStore| {
        store
            .maintenance()
            .resident()
            .map(|bytes| bytes.map(|bytes| i64::try_from(bytes).unwrap_or(i64::MAX)))
            .map_err(|error| error.to_string())
    };
    let census = |store: &EmbeddedStore| {
        store
            .maintenance()
            .census()
            .map(|counts| counts.map(|count| i64::try_from(count).unwrap_or(i64::MAX)))
            .map_err(|error| error.to_string())
    };
    let committed = |store: &EmbeddedStore| {
        store
            .maintenance()
            .commits()
            .map(|commits| i64::try_from(commits).unwrap_or(i64::MAX))
            .map_err(|error| error.to_string())
    };
    let prepared = unfolded(&store)?;
    let counted = census(&store)?;
    let commits = committed(&store)?;
    let before = HEAP.thread().live;
    let mut deployment = entered(store, entropy, n)?;
    deployment.drain()?;
    maintained(&deployment.store)?;
    let whole = HEAP.thread().live;
    deployment.shed();
    let live = HEAP.thread().live - before;
    let per = as_i64(n);
    let harness = (whole - HEAP.thread().live) / per;
    let parts = [
        Part::Rows,
        Part::Feeds,
        Part::Client,
        Part::Scope,
        Part::Writes,
        Part::Paged,
    ]
    .map(|part| {
        let kept = HEAP.thread().live;
        deployment.driver.shed(part);
        (kept - HEAP.thread().live) / per
    });
    let held = unfolded(&deployment.store)?;
    let memtable = [0, 1].map(|at| (held[at] - prepared[at]) / per);
    let written = census(&deployment.store)?;
    let commits = (committed(&deployment.store)? - commits) * 100 / per;
    let [keys, versions, logged] = [0, 1, 2].map(|at| (written[at] - counted[at]) * 100 / per);
    let records = [keys, versions, logged, commits];
    Ok((live / per, harness, parts, memtable, records))
}

/// The steps the kernel's exchanges run once the wire is quiet, until one answers `Idle`
/// (docs/spec/storage/maintenance.md, Unit).
fn maintained(store: &EmbeddedStore) -> Result<(), String> {
    let maintenance = store.maintenance();
    loop {
        if !maintenance.idle().map_err(|error| error.to_string())? {
            return Ok(());
        }
    }
}

/// What `n` held subscriptions keep through a schema change (docs/spec/storage/migration.md,
/// Candidate): how many keep their ordinal and stay named back from it, how many keep every row
/// they held named back to them, and, once the store opened again has asked each entry again
/// (docs/spec/sync/pages.yaml, Held), how many are released whole while every row they held is
/// named back to the page that replaced them.
fn migrated(dir: &Path, n: usize) -> Result<[usize; 3], String> {
    let failed = |error: storage::StorageError| error.to_string();
    let (store, entropy) = laid(dir, &format!("migrated-{n}"))?;
    let mut deployment = entered(store, entropy, n)?;
    deployment.drain()?;
    let held = deployment.store.remote().held();
    let mut before = Vec::with_capacity(n);
    for page in held.list().map_err(failed)? {
        let ordinal = held
            .ordinal(&page.subscription)
            .map_err(failed)?
            .ok_or("a held page files its rows under no ordinal")?;
        let prints = held.prints(&page.subscription).map_err(failed)?;
        before.push((page.subscription, ordinal, prints));
    }
    if before.len() != n || before.iter().any(|(_, _, prints)| prints.is_empty()) {
        return Err(format!("{} of {n} pages held a row", before.len()));
    }
    let (store, pages) = deployment.close();
    let mut changed = schema();
    changed.hash = "1".repeat(64);
    let mut tags = (*changed.tables[0]).clone();
    "tags".clone_into(&mut tags.name);
    changed.tables.push(Arc::new(tags));
    let target = storage::Target::new(changed.clone()).map_err(failed)?;
    let migration = store.migration();
    let prepared = migration.prepare(&changed).map_err(failed)?;
    if !prepared.required {
        return Err("the changed schema needed no candidate".to_owned());
    }
    let generation = prepared.candidate_generation;
    while !migration.copy().step(generation).map_err(failed)?.done {}
    while !migration
        .policy()
        .step(&target, generation)
        .map_err(failed)?
        .done
    {}
    migration.finalize(&changed, generation).map_err(failed)?;
    migration.bind(&changed, generation).map_err(failed)?;
    while !migration
        .materialize()
        .step(generation)
        .map_err(failed)?
        .done
    {}
    while !migration.check(&target, generation).map_err(failed)?.done {}
    migration.unbind().map_err(failed)?;
    migration.cutover(&changed, generation).map_err(failed)?;
    let names = store.remote().subscription().list().map_err(failed)?;
    let fields = store.fields();
    let mut counts = [0; 3];
    for (subscription, ordinal, prints) in &before {
        if store
            .remote()
            .held()
            .ordinal(subscription)
            .map_err(failed)?
            == Some(*ordinal)
            && names.contains(subscription)
        {
            counts[0] += 1;
        }
        let mut whole = true;
        for print in prints.iter() {
            whole &= fields
                .disclosers(&print.table, &print.id)
                .map_err(failed)?
                .contains(subscription);
        }
        counts[1] += usize::from(whole);
    }
    let mut deployment = entered(store, value::Entropy::new([9; 32]), n)?.holding(pages);
    deployment.drain()?;
    let names = deployment
        .store
        .remote()
        .subscription()
        .list()
        .map_err(failed)?;
    let fields = deployment.store.fields();
    for (subscription, _, prints) in &before {
        let mut moved = !names.contains(subscription);
        for print in prints.iter() {
            let disclosers = fields.disclosers(&print.table, &print.id).map_err(failed)?;
            moved &= !disclosers.is_empty() && !disclosers.contains(subscription);
        }
        counts[2] += usize::from(moved);
    }
    Ok(counts)
}

fn residents(dir: &Path) -> Result<bool, String> {
    let n = 50;
    let ((small, shed, few, unfolded, records), (large, shed_m, many, unfolded_m, records_m)) =
        (subscribed(dir, n)?, subscribed(dir, 10 * n)?);
    for (held, [keys, versions, logged, commits]) in [(n, records), (10 * n, records_m)] {
        let hundredths = |count: i64| format!("{}.{:02}", count / 100, count % 100);
        println!(
            "H4 at {held}: the store's writes an entry: {} keys, {} versions in its memtable, {} B logged, {} commits",
            hundredths(keys),
            hundredths(versions),
            logged / 100,
            hundredths(commits)
        );
    }
    // A chunk of the memtable counts whole, so the remainder is read past many of them.
    let (larger, _, most, unfolded_l, _) = subscribed(dir, 100 * n)?;
    let rest =
        |total: i64, parts: [i64; 6], [made, _]: [i64; 2]| total - parts.iter().sum::<i64>() - made;
    for (held, total, harness, parts, memtable) in [
        (n, small, shed, few, unfolded),
        (10 * n, large, shed_m, many, unfolded_m),
    ] {
        let [rows, feeds, client, scope, writes, paged] = parts;
        let [made, filled] = memtable;
        println!(
            "H4 at {held}: {total} B an entry: rows lane {rows} B, feeds {feeds} B, sync client {client} B, scope {scope} B, write queue {writes} B, paged {paged} B, the store's unfolded writes (its memtable) {made} B made, {filled} B filled, the rest outside these {} B; the harness's own pages and reads, shed before the count, {harness} B",
            rest(total, parts, memtable)
        );
    }
    let (carried, carried_m) = (migrated(dir, n)?, migrated(dir, 10 * n)?);
    for (at, unit) in [
        "keep their ordinal, named back from it",
        "keep every row named back to them",
        "released whole once replaced, their rows named back",
    ]
    .into_iter()
    .enumerate()
    {
        println!(
            "{}",
            super::gate(
                "L2",
                "held subscriptions through a schema change",
                unit,
                (n as u64, 10 * n as u64),
                (as_i64(carried[at]), as_i64(carried_m[at])),
                "every one",
                carried[at] == n && carried_m[at] == 10 * n,
            )
        );
    }
    let mut held =
        carried.iter().all(|count| *count == n) && carried_m.iter().all(|count| *count == 10 * n);
    held &= report(
        "held subscriptions: resident",
        "live bytes an entry",
        n,
        small,
        large,
        "<= 2x",
        large <= 2 * small.max(1),
    );
    let one = subscribed(dir, 1)?.0;
    let added = |per: i64, held: usize| (per * as_i64(held) - one) / as_i64(held - 1);
    let (added_n, added_m) = (added(small, n), added(large, 10 * n));
    println!(
        "H4: one entry holds {one} B live, of which the store and driver keep {} B whatever the \
         entries; each entry past it adds {added_n} B at {n}, {added_m} B at {}",
        one - added_m,
        10 * n
    );
    held &= report(
        "held subscription: the store's unfolded writes",
        "memtable bytes filled an entry",
        n,
        unfolded[1],
        unfolded_m[1],
        "<= 2x, as filled",
        unfolded_m[1] <= 2 * unfolded[1].max(1),
    );
    held &= report(
        "held subscription resident outside the driver's parts and the memtable",
        "live bytes an entry",
        10 * n,
        rest(large, many, unfolded_m),
        rest(larger, most, unfolded_l),
        "<= 2x",
        rest(larger, most, unfolded_l) <= 2 * rest(large, many, unfolded_m).max(1),
    );
    Ok(held)
}

fn held(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (ops, live, blocks, stale) = sessions(dir, n)?;
    let (ops_m, live_m, blocks_m, stale_m) = sessions(dir, 10 * n)?;
    let mut held = true;
    held &= report(
        "sessions: outstanding",
        "operations",
        n,
        as_i64(ops),
        as_i64(ops_m),
        "equal",
        ops == ops_m,
    );
    held &= report(
        "sessions: resident",
        "driver live bytes",
        n,
        live,
        live_m,
        "<= 2x",
        live_m <= 2 * live.max(1),
    );
    held &= report(
        "sessions: a session",
        "allocations",
        n,
        as_i64(usize::try_from(blocks).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(blocks_m).unwrap_or(usize::MAX)),
        "<= 2x",
        blocks_m <= 2 * blocks.max(1),
    );
    held &= report(
        "sessions: stale dropped",
        "completions",
        n,
        as_i64(stale),
        as_i64(stale_m),
        "one a session",
        stale == n && stale_m == 10 * n,
    );
    let (small, large) = (scope(dir, 1_000)?, scope(dir, 10_000)?);
    held &= report(
        "scope: outstanding",
        "operations",
        1_000,
        as_i64(small),
        as_i64(large),
        "one read an entry, the socket and the identity read",
        small == 1_002 && large == 10_002,
    );
    held &= followed(dir)?;
    let ((received, taken), (received_m, taken_m)) = (answer(1_000)?, answer(10_000)?);
    held &= report(
        "answers: a transition",
        "allocations",
        1_000,
        as_i64(usize::try_from(received).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(received_m).unwrap_or(usize::MAX)),
        "<= 2x",
        received_m <= 2 * received.max(1),
    );
    held &= super::linear(
        "L2",
        "answers: a take-up",
        "allocations",
        1_000,
        taken,
        taken_m,
    );
    let (ops, live, stale) = owners(dir, n)?;
    let (ops_m, live_m, stale_m) = owners(dir, 10 * n)?;
    held &= report(
        "owners: outstanding",
        "operations",
        n,
        as_i64(ops),
        as_i64(ops_m),
        "equal",
        ops == ops_m,
    );
    held &= report(
        "owners: resident",
        "table live bytes",
        n,
        live,
        live_m,
        "<= 2x",
        live_m <= 2 * live.max(1),
    );
    held &= report(
        "owners: stale dropped",
        "completions",
        n,
        as_i64(stale),
        as_i64(stale_m),
        "two a driver",
        stale == 2 * n && stale_m == 20 * n,
    );
    Ok(held)
}

/// The host's `sharers` subscriptions to one deployment query of `rows` rows, the deployment's
/// result arriving once and then one more subscriber joining: the transition's usage, with its
/// peak the bytes held while every sharer's copy is handed on, and the bytes the driver keeps for
/// the result afterwards, and the late subscription's usage.
fn shared(
    dir: &Path,
    sharers: usize,
    rows: usize,
) -> Result<(heap::Usage, i64, heap::Usage), String> {
    let (store, mut entropy) = laid(dir, &format!("shared-{sharers}-{rows}"))?;
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let subscribe = |driver: &mut Driven, query: u64| {
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 1_000_000 + query,
                command: Command::Subscribe {
                    query,
                    path: "app:list".to_owned(),
                    args: Object::new(),
                },
            },
        );
    };
    for query in 0..sharers as u64 {
        subscribe(&mut driver, query);
    }
    let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
    driver.input(
        value::Time::ZERO,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    let mut wire = None;
    let mut query_set = 0;
    for effect in driver.effects() {
        let Effect::Send { frame, .. } = effect else {
            continue;
        };
        let frame: serde_json::Value = serde_json::from_str(&frame).map_err(|e| e.to_string())?;
        if frame["type"] != "ModifyQuerySet" {
            continue;
        }
        query_set = u32::try_from(frame["newVersion"].as_u64().unwrap_or(0)).unwrap_or(0);
        for add in frame["modifications"].as_array().into_iter().flatten() {
            if add["udfPath"] == "app:list" {
                wire = add["queryId"].as_u64();
            }
        }
    }
    let wire = wire.ok_or("the session never asked for the shared query")?;
    let body = (0..rows)
        .map(|at| {
            format!(
                r#"{{"_id":"r{at:08}","title":"a note's title {at}","body":"xxxxxxxxxxxxxxxx"}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let transition = format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":0,"identity":0,"ts":"{ts0}"}},"endVersion":{{"querySet":{query_set},"identity":0,"ts":"{ts1}"}},"modifications":[{{"type":"QueryUpdated","queryId":{wire},"value":[{body}],"logLines":[]}}]}}"#,
        ts0 = timestamp(0),
        ts1 = timestamp(1),
    );
    let before = HEAP.thread().live;
    let (moved, results) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket,
                text: &transition,
            },
        );
        driver
            .effects()
            .iter()
            .map(|effect| match effect {
                Effect::Results(results) => results.len(),
                _ => 0,
            })
            .sum::<usize>()
    });
    if results != sharers {
        return Err(format!(
            "{results} of {sharers} sharers were handed the result"
        ));
    }
    let live = HEAP.thread().live - before;
    let (late, ()) = HEAP.measure(|| {
        subscribe(&mut driver, sharers as u64);
        drop(driver.effects());
    });
    Ok((moved, live, late))
}

/// The gates of one deployment query many of the host's subscriptions share.
fn sharing(dir: &Path) -> Result<bool, String> {
    let (n, rows) = (100, 500);
    let (small, large) = (shared(dir, n, rows)?, shared(dir, 10 * n, rows)?);
    let more = shared(dir, n, 10 * rows)?;
    let mut held = true;
    held &= report(
        "hosted: a transition",
        "allocations",
        n,
        as_i64(usize::try_from(small.0.blocks).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large.0.blocks).unwrap_or(usize::MAX)),
        "<= 2x",
        large.0.blocks <= 2 * small.0.blocks.max(1),
    );
    held &= report(
        "hosted: a transition",
        "bytes allocated",
        n,
        as_i64(usize::try_from(small.0.allocated).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large.0.allocated).unwrap_or(usize::MAX)),
        "<= 2x",
        large.0.allocated <= 2 * small.0.allocated.max(1),
    );
    held &= report(
        "hosted: handed on",
        "peak bytes",
        n,
        as_i64(usize::try_from(small.0.peak).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large.0.peak).unwrap_or(usize::MAX)),
        "<= 2x",
        large.0.peak <= 2 * small.0.peak.max(1),
    );
    held &= report(
        "hosted: resident",
        "result live bytes",
        n,
        small.1,
        large.1,
        "<= 2x",
        large.1 <= 2 * small.1.max(1),
    );
    held &= report(
        "hosted: a late subscriber",
        "allocations",
        rows,
        as_i64(usize::try_from(small.2.blocks).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(more.2.blocks).unwrap_or(usize::MAX)),
        "<= 2x",
        more.2.blocks <= 2 * small.2.blocks.max(1),
    );
    held &= report(
        "hosted: a late subscriber",
        "bytes allocated",
        rows,
        as_i64(usize::try_from(small.2.allocated).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(more.2.allocated).unwrap_or(usize::MAX)),
        "<= 2x",
        more.2.allocated <= 2 * small.2.allocated.max(1),
    );
    Ok(held)
}

/// docs/spec/storage/ids.md, Behind: the inserts a queued record inserting `n` rows, each with a
/// revision checkpoint, is looked up among as the driver binds it, and the row ids it resolves.
fn places(dir: &Path, n: usize) -> Result<(u64, u64), String> {
    let (store, mut entropy) = store(dir, &format!("places-{n}"))?;
    (|| {
        prepare(&store, &schema())?;
        let room = RunRoom {
            read: usize::MAX,
            written: usize::MAX,
            audience: None,
        };
        store.run().start(RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: "c0".to_owned(),
                function: "notes:add".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: storage::Handed::Unnamed,
                declared: Vec::new(),
                parked: false,
            }),
        })?;
        let mut checkpoints = Vec::with_capacity(n);
        for at in 0..n {
            let id = crate::fixture::minted("notes", at);
            let mut fields = Object::new();
            fields.insert("body", Value::String("b".to_owned()));
            fields.insert("plain", Value::String("p".to_owned()));
            store.run().write(
                &RunWrite::Insert {
                    table: "notes".to_owned(),
                    id: id.clone(),
                    root: true,
                },
                room,
                &Value::Object(fields).encode(),
            )?;
            checkpoints.push(storage::push::Checkpoint {
                frame: Vec::new(),
                operation: "create".to_owned(),
                table: "notes".to_owned(),
                row_id: id,
                rev_id: None,
                revision: None,
            });
        }
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects {
                pushed: Some(Box::new(storage::RunPushed {
                    checkpoints,
                    ..storage::RunPushed::default()
                })),
                ..RunEffects::default()
            },
            changes: false,
        })?;
        Ok::<_, storage::StorageError>(())
    })()
    .map_err(|error| error.to_string())?;
    remote::PLACES.swap(0, std::sync::atomic::Ordering::Relaxed);
    remote::RESOLVED.swap(0, std::sync::atomic::Ordering::Relaxed);
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    attached(&mut driver)?;
    Ok((
        remote::PLACES.swap(0, std::sync::atomic::Ordering::Relaxed),
        remote::RESOLVED.swap(0, std::sync::atomic::Ordering::Relaxed),
    ))
}

/// docs/spec/runtime/dispatch.yaml, Localized: a page landing an own insert under its hosted id
/// pairs the hosted id, whatever mapping the insert's lineage already holds.
fn paired(dir: &Path) -> Result<bool, String> {
    let n = 10;
    let (store, _) = store(dir, "paired")?;
    queued(&store, &schema(), (n, 0, 0))?;
    let rows: Vec<(String, String)> = (0..n)
        .map(|at| {
            (
                crate::fixture::minted("notes", at),
                crate::fixture::convex_id(at),
            )
        })
        .collect();
    let written = store
        .remote()
        .page()
        .write(storage::RemotePageWrite {
            subscription: "s".to_owned(),
            members: storage::Membership::whole(
                rows.iter().map(|(_, hosted)| ("notes", &**hosted, "0")),
            ),
            projections: rows
                .iter()
                .map(|(lineage, hosted)| {
                    let mut row = Object::new();
                    row.insert("_creationTime", Value::Float64(1.0));
                    storage::AuthoritativeRow {
                        pairs: storage::Packed::default(),
                        table: "notes".to_owned(),
                        local_document_id: Some(lineage.clone()),
                        server_document_id: hosted.clone(),
                        plain_hash: "0".repeat(64),
                        row: Some(value::Shared::from(&Value::Object(row))),
                        logical_clock: Some(1),
                        received_time: 1,
                    }
                })
                .collect(),
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed: Vec::new(),
            carried: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    let count = (0..n)
        .filter(|at| written.paired.contains(&crate::fixture::convex_id(*at)))
        .count() as u64;
    let pass = count == n as u64;
    println!(
        "{}",
        super::gate(
            "driver",
            "page: an own insert's hosted id is paired",
            "rows paired",
            (n as u64, n as u64),
            (count, count),
            &n.to_string(),
            pass
        )
    );
    Ok(pass)
}

/// Green where binding a record's revision checkpoints looks at each of its inserts a bounded
/// number of times, whatever their number.
fn placed(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let ((small, resolved), (large, resolved_large)) = (places(dir, n)?, places(dir, 10 * n)?);
    if small == 0 {
        return Err("the driver bound no checkpoint".to_owned());
    }
    println!(
        "bind: {n} inserts {small} looked at, {resolved} resolved; {} inserts {large}, {resolved_large}",
        10 * n
    );
    let per = |looked: u64, inserts: usize| looked / u64::try_from(inserts).unwrap_or(u64::MAX);
    let flat = super::flat(
        "L2",
        "bind: a record's revision checkpoints among its inserts",
        "inserts looked at per insert",
        n as u64,
        per(small, n),
        per(large, 10 * n),
    );
    let once = resolved == n as u64 && resolved_large == 10 * n as u64;
    println!(
        "{}",
        super::gate(
            "driver",
            "bind: a record resolves each row id it names once",
            "row ids resolved",
            (n as u64, 10 * n as u64),
            (resolved, resolved_large),
            "= inserted rows",
            once
        )
    );
    Ok(flat && once)
}

/// The author entries the relay visits carrying `n` peers' records, each its own author handed alone
/// and refused as unbindable (docs/spec/sync/remote.yaml, Relayed; Principle 7).
fn carried_visits(dir: &Path, n: usize) -> Result<usize, String> {
    let mut deployment = watching(dir, &format!("relayed-{n}"), 1, Some("unauthenticated"))?;
    let record = |at: usize| {
        let mut id = [0; 16];
        id[8..].copy_from_slice(&u64::try_from(at).unwrap_or(u64::MAX).to_be_bytes());
        remote::Carry {
            replica: remote::link::wire::Replica {
                id,
                root: [0; 16],
                key: None,
            },
            push: storage::push::Push {
                mutation_id: format!("m{at}"),
                commit_seq: 0,
                runtime: storage::push::Runtime {
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                    contract_id: String::new(),
                },
                runtime_at: 0,
                function_name: "notes:add".to_owned(),
                args: value::Value::Object(Object::new()),
                id_paths: Vec::new(),
                mutation_time: 0.0,
                local_schedules: Vec::new(),
                inserts: Vec::new(),
                counter: 1,
                clock: 0,
                minted: 0,
                fields: Vec::new(),
                held: Vec::new(),
                uploads: 0,
                files: Vec::new(),
                after_images: Vec::new(),
                unset: Vec::new(),
                revision_checkpoints: Vec::new(),
            },
            frames: Vec::new(),
            after: -1,
        }
    };
    for at in 0..n {
        deployment.driver.carry(value::Time::ZERO, vec![record(at)]);
        deployment.drain()?;
    }
    let answered = deployment.driver.carried().len();
    if answered != n {
        return Err(format!("{answered} of {n} carried records answered"));
    }
    Ok(deployment.driver.carried_visits())
}

/// The relay's gate: carrying a record visits only the authors still holding one
/// (docs/spec/sync/remote.yaml, Relayed).
fn relayed(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (visits, visits_m) = (
        carried_visits(dir, n)? / n,
        carried_visits(dir, 10 * n)? / (10 * n),
    );
    Ok(report(
        "relayed: relaying a record visits only the authors holding one",
        "authors visited a record",
        n,
        as_i64(visits),
        as_i64(visits_m),
        "one, whatever the authors before it",
        visits == 1 && visits_m == 1,
    ))
}

pub(super) fn as_i64(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Every group, or those `groups` names.
pub fn run(groups: &[String]) -> ExitCode {
    let dir = std::env::temp_dir().join(format!("remote-driver-{}", std::process::id()));
    let held = GROUPS
        .iter()
        .filter(|(group, _)| groups.is_empty() || groups.iter().any(|named| named == group))
        .fold(true, |all, (group, gates)| all & ran(group, gates(&dir)));
    std::fs::remove_dir_all(&dir).ok();
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// One watched page the deployment answered `n` times, each answer adding one row, with its query
/// and page id.
fn grown(dir: &Path, name: &str, n: usize) -> Result<(Deployment, u64, String), String> {
    let mut deployment = watching(dir, name, 1, None)?;
    let (query, id) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let query_set = deployment.version.0;
    for answer in 0..n {
        let page = Deployment::page(Some(&id), 1 + answer, "n", "x");
        deployment.transition(query_set, &[(query, page)]);
        deployment.drain()?;
    }
    Ok((deployment, query, id))
}

/// The record names one watched page's prints keep a row it holds once the deployment answered it
/// `n` times, each answer adding one row, every replaced page's prints released; the names left
/// once the driver retires; and the prints dropped without their names released or released past
/// their names (docs/spec/sync/pages.yaml, Fingerprint).
fn renamed(dir: &Path, n: usize) -> Result<(usize, usize, u64), String> {
    let unreleased = remote::UNRELEASED.load(std::sync::atomic::Ordering::Relaxed);
    let (deployment, ..) = grown(dir, &format!("named-{n}"), n)?;
    let live = deployment.driver.names.live();
    let misnamed = deployment.driver.names.misnamed;
    let retired = deployment.driver.released();
    let dropped =
        remote::UNRELEASED.load(std::sync::atomic::Ordering::Relaxed) - unreleased + misnamed;
    Ok((live, retired, dropped))
}

/// The names one watched page keeps once the held write of its next answer rolls back, after `n`
/// answers each adding one row, before the page is asked again; the rows its prints spell other
/// than the page's before the rollback, then, once it is asked again and answered one more row
/// that reuses the rolled-back row's slot, other than those rows and the two added; and the names
/// dropped unreleased, released past their prints or left once the driver retires
/// (docs/spec/sync/pages.yaml, Untaken, Fingerprint).
fn untaken(dir: &Path, n: usize) -> Result<(usize, usize, u64), String> {
    let unreleased = remote::UNRELEASED.load(std::sync::atomic::Ordering::Relaxed);
    let (mut deployment, query, id) = grown(dir, &format!("untaken-{n}"), n)?;
    let query_set = deployment.version.0;
    let spelled = |deployment: &Deployment| -> BTreeSet<(String, String)> {
        deployment
            .driver
            .spelled(&deployment.driver.names)
            .into_iter()
            .collect()
    };
    let mut held = spelled(&deployment);
    deployment
        .driver
        .untake_held()
        .map_err(|error| error.to_string())?;
    deployment.transition(
        query_set,
        &[(query, Deployment::page(Some(&id), 1 + n, "n", "x"))],
    );
    let asked = deployment.sent();
    let kept = deployment.driver.names.live();
    let mut misspelled = held.symmetric_difference(&spelled(&deployment)).count();
    deployment.reply(&asked)?;
    deployment.drain()?;
    deployment.transition(
        query_set,
        &[(query, Deployment::page(Some(&id), 2 + n, "n", "x"))],
    );
    deployment.drain()?;
    held.extend([1 + n, 2 + n].map(|at| ("notes".to_owned(), format!("r{at}"))));
    misspelled += held.symmetric_difference(&spelled(&deployment)).count();
    let misnamed = deployment.driver.names.misnamed;
    let retired = deployment.driver.released();
    let dropped = remote::UNRELEASED.load(std::sync::atomic::Ordering::Relaxed) - unreleased
        + misnamed
        + retired as u64;
    Ok((kept, misspelled, dropped))
}

/// The names rows: a page answered 100 and 1,000 times keeps one name a row it holds, retiring
/// keeps none, and no print is dropped with its name held.
fn named(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (live, retired, dropped) = renamed(dir, n)?;
    let (live_m, retired_m, dropped_m) = renamed(dir, 10 * n)?;
    let mut held = report(
        "names: a page answered n times",
        "live names",
        n,
        as_i64(live),
        as_i64(live_m),
        "one a held row, n + 1",
        live == n + 1 && live_m == 10 * n + 1,
    );
    held &= report(
        "names: retired",
        "live names",
        n,
        as_i64(retired),
        as_i64(retired_m),
        "0",
        retired == 0 && retired_m == 0,
    );
    let forged = forged(dir)?;
    held &= report(
        "names: a lone member under a held print and another row's id",
        "page reads it asks",
        1,
        as_i64(forged),
        as_i64(forged),
        ">= 1",
        forged >= 1,
    );
    held &= report(
        "names: prints dropped unreleased or released twice",
        "names",
        n,
        i64::try_from(dropped).unwrap_or(i64::MAX),
        i64::try_from(dropped_m).unwrap_or(i64::MAX),
        "0",
        dropped == 0 && dropped_m == 0,
    );
    let (kept, misspelled, untaken_dropped) = untaken(dir, n)?;
    let (kept_m, misspelled_m, untaken_dropped_m) = untaken(dir, 10 * n)?;
    held &= report(
        "names: a page's next held write rolled back",
        "live names",
        n,
        as_i64(kept),
        as_i64(kept_m),
        "the page's before it, n + 1",
        kept == n + 1 && kept_m == 10 * n + 1,
    );
    held &= report(
        "names: a rolled-back write, then answers reusing its row's slot",
        "rows spelled other than the page's",
        n,
        as_i64(misspelled),
        as_i64(misspelled_m),
        "0",
        misspelled == 0 && misspelled_m == 0,
    );
    held &= report(
        "names: prints a rolled-back write dropped unreleased or released twice",
        "names",
        n,
        i64::try_from(untaken_dropped).unwrap_or(i64::MAX),
        i64::try_from(untaken_dropped_m).unwrap_or(i64::MAX),
        "0",
        untaken_dropped == 0 && untaken_dropped_m == 0,
    );
    let (small, large) = (
        remote::driver::Unprinted::new(u32::try_from(10 * n).unwrap_or(u32::MAX)).touched(),
        remote::driver::Unprinted::new(u32::try_from(100 * n).unwrap_or(u32::MAX)).touched(),
    );
    held &= report(
        "names: a rewrite removing each row of a page one at a time",
        "slots a removal",
        10 * n,
        i64::try_from(small).unwrap_or(i64::MAX),
        i64::try_from(large).unwrap_or(i64::MAX),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    Ok(held & located(n))
}

/// A page row's walks over one long array or one wide row, each counted a field: every
/// container walked once and every placement found by name, never once a ref, cap or held field.
fn located(n: usize) -> bool {
    let mut held = true;
    let width = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let decoded: [(&str, &str, Walked); 4] = [
        (
            "names: a page row's capped fields, one cap a field of one wide row",
            "values walked a field",
            |width| remote::pull::Located::new(width).caps(),
        ),
        (
            "names: a page row's held fields taken, one a field of one wide row",
            "values walked a field",
            |width| remote::driver::Wide::new(width).taken(),
        ),
        (
            "names: a row's held fields placed, one a field of one wide row",
            "names compared a field",
            |width| Some(remote::driver::Wide::new(width).placed()),
        ),
        (
            "names: a field's status wants kept from one plan to the next, one a writer",
            "asks compared a status",
            |width| remote::driver::Statuses::new(width).compared(),
        ),
    ];
    for (gate, unit, walked) in decoded {
        let (small, large) = (walked(width(10 * n)), walked(width(100 * n)));
        held &= report(
            gate,
            unit,
            10 * n,
            small.map_or(-1, |small| i64::try_from(small).unwrap_or(i64::MAX)),
            large.map_or(-1, |large| i64::try_from(large).unwrap_or(i64::MAX)),
            "<= 2x",
            small
                .zip(large)
                .is_some_and(|(small, large)| large <= 2 * small.max(1)),
        );
    }
    held
}

/// What one field costs over a row `width` fields wide.
type Walked = fn(u32) -> Option<u64>;

/// A group of the driver's gates, run against the gates' directory.
type Group = (&'static str, fn(&Path) -> Result<bool, String>);

/// Every group runs whatever an earlier one answered, so no group's rows go missing behind
/// another's red or early stop.
const GROUPS: [Group; 17] = [
    ("named", named),
    ("placed", placed),
    ("paired", paired),
    ("held", held),
    ("dispatches", dispatches),
    ("unowed", unowed),
    ("unfiled", unfiled),
    ("authenticated", |dir| authenticated(dir, 100)),
    ("keyrings", keyrings),
    ("sharing", sharing),
    ("relayed", relayed),
    ("directory", super::directory::directory),
    ("told", super::told::told),
    ("mapped", super::mapped::mapped),
    ("halves", super::halves::halves),
    ("asked", super::asked::asked),
    ("later", super::later::later_pages),
];

/// A group that stopped before its last row prints a red gate line naming it and why, so an early
/// stop is never a silent truncation of the gate.
fn ran(group: &str, outcome: Result<bool, String>) -> bool {
    outcome.unwrap_or_else(|error| {
        println!(
            "{}",
            super::gate(
                "driver",
                &format!("{group}: ran to its last row ({error})"),
                "early stops",
                (1, 1),
                (1, 1),
                "0",
                false
            )
        );
        false
    })
}
