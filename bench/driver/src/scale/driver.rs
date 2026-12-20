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
//! - `drain-fields`: the turn that settles one push while `n` other fields are followed: it
//!   releases the fields the push resolved, whatever else is followed.
//! - `open`: a store following past the array limit of fields no page granted: each `open` names at
//!   most the limit, and every field once.
//! - `answers`: a retained query's result of `n` fingerprints arriving and its reader taking it
//!   up, as the rows lane takes a watch's answer: the allocations of the transition that holds it,
//!   and of the take-up that reads the prints out of it, stay those of one row whatever `n` is.
//! - `scope`: a scope of `n` entries opening: the operations outstanding once its first pages are
//!   asked for are one read an entry, as Convex's client subscribes each query.
//! - `rows burst`: `n` held pages whose watches all answer twice in two transitions before any
//!   is taken up: the allocations to read every page's changed row and land it grow with the
//!   pages (at most 20x for 10x).
//! - `rows` and `answer`: one watched page of `n` rows with one row changed: the arguments of the
//!   watch it holds again and the watch's answer each grow by the 8 bytes of one row's
//!   fingerprint a row (in base64); the turns that take the answer up and write the page allocate
//!   within 1.2x as often as they did at `n`, and their bytes allocated, and the decoding of the
//!   answer within them, grow with the page's fingerprints, never faster
//!   (docs/spec/sync/pages.yaml, Watch); the bytes the store writes for them stay within 2x, the
//!   changed row's alone (docs/spec/sync/pages.yaml, Unchanged).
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
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use remote::driver::Part;
use remote::page::Span;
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
fn laid(dir: &Path, name: &str) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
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
) -> Result<RemoteDriver, String> {
    let config = RemoteConfig::new(
        DeploymentUrl::parse("http://127.0.0.1:9").map_err(|error| error.to_string())?,
    );
    RemoteDriver::open(config, store, entropy, value::Time::ZERO, operations, 0)
        .map_err(|error| error.to_string())
}

/// Connects the socket `driver` opened for: the socket, and the frame that answers its opening
/// identity read signed out.
pub fn connecting(driver: &mut RemoteDriver) -> Result<(u32, String, Vec<Effect>), String> {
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
fn attached(driver: &mut RemoteDriver) -> Result<(u32, Vec<Effect>), String> {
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
fn reconnecting(driver: &mut RemoteDriver) -> Result<u32, String> {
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
    inserting(
        store,
        mutation_id,
        unresolved,
        Value::String("x".to_owned()),
    )
}

/// [`queue`], inserting `body`.
pub fn inserting(
    store: &EmbeddedStore,
    mutation_id: &str,
    unresolved: Option<&str>,
    body: Value,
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
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    let mut row = Object::new();
    row.insert("body", body);
    store.run().write(
        &RunWrite::Insert {
            table: "notes".to_owned(),
            id: crate::fixture::minted("notes", 0),
            root: true,
        },
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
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
) -> Result<(RemoteDriver, u32, Vec<Effect>), String> {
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
) -> Result<(RemoteDriver, u32, Vec<Effect>), String> {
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

/// The row a page holds as `holding`, which names one field of it.
pub fn disclosing(holding: &storage::PageRow) -> storage::AuthoritativeRow {
    let id = holding.member.server_document_id.clone();
    let mut row = Object::new();
    row.insert("_creationTime", Value::Float64(1.0));
    storage::AuthoritativeRow {
        table: "notes".to_owned(),
        local_document_id: None,
        server_document_id: id,
        plain_hash: "h".to_owned(),
        row: Some(value::Shared::from(&Value::Object(row))),
        logical_clock: Some(1),
        received_time: 1,
    }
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

/// The engine operations of the turn that sends a push whose arguments name `k` rows a page
/// landed, each by the id the device holds it under, at the `v.id` paths its validator types:
/// binding them to the deployment's ids at dispatch (docs/spec/storage/ids.md, Bound).
fn bound(dir: &Path, k: usize) -> Result<u64, String> {
    let (store, mut entropy) = store(dir, &format!("bound-{k}"))?;
    (|| {
        prepare(&store, &super::refs::schema())?;
        let rows = (0..k).map(super::refs::pulled).collect::<Vec<_>>();
        let ids = rows
            .iter()
            .map(|row| Value::String(row.server_document_id.clone()))
            .collect::<Vec<_>>();
        store.remote().page().write(super::refs::page(rows))?;
        let mut args = Object::new();
        args.insert("ids", Value::Array(ids));
        store.run().start(RunStart {
            device: false,
            args: Some(Value::Object(args)),
            call: None,
            push: Some(RunPush {
                mutation_id: "bound".to_owned(),
                function: "refs:put".to_owned(),
                id_paths: (0..k).map(|at| format!("/ids/{at}")).collect(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })?;
        let mut row = Object::new();
        row.insert("n", Value::Float64(0.0));
        store.run().write(
            &RunWrite::Insert {
                table: super::refs::REFS.to_owned(),
                id: crate::fixture::minted(super::refs::REFS, 0),
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
            },
            &Value::Object(row).encode(),
        )?;
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?;
        Ok::<_, storage::StorageError>(())
    })()
    .map_err(|error| error.to_string())?;
    let held = Arc::clone(&store);
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let socket = reconnecting(&mut driver)?;
    let before = held.maintenance().counters().operations;
    driver.input(
        value::Time::ZERO,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    if requested(&driver.effects()).is_none() {
        return Err("the connecting turn sent no push".to_owned());
    }
    Ok(held.maintenance().counters().operations - before)
}

/// The bytes of a pushed mutation's arguments in `dispatch: large envelopes`: a call carries about
/// fifteen of them within Convex's argument bound.
const ENVELOPE_ARGS: usize = 1 << 20;

/// The bytes of the row each pushed mutation inserts in `dispatch: a row's size`.
const ROW_BYTES: usize = 16 << 10;

/// Queues `n` pushed mutations, each with arguments of `args` bytes and inserting its own row,
/// its merge field written and a plain field of `row` bytes.
fn queued(store: &EmbeddedStore, n: usize, args: usize, row: usize) -> Result<(), String> {
    referring(store, n, args, row, Refer::Alone)
}

/// How a queued record's rows name a row the push inserted by the id its device minted.
#[derive(Clone, Copy, PartialEq)]
enum Refer {
    Alone,
    /// Each record also inserts a second row whose `parent` names the first.
    Same,
    /// Records alternate: an even one inserts a row, the odd one after it inserts a row whose
    /// `parent` names it, its record unanswered when the odd one is sent.
    Earlier,
}

impl Refer {
    /// The records of `records` whose answer names a minted id.
    fn referring(self, records: usize) -> usize {
        match self {
            Self::Alone => 0,
            Self::Same => records,
            Self::Earlier => records / 2,
        }
    }
}

/// The hosted id an answer gives the row record `at` inserts as its first.
fn inserted(refers: Refer, at: usize) -> String {
    match refers {
        Refer::Alone | Refer::Same | Refer::Earlier => crate::fixture::convex_id(at),
    }
}

/// `n` queued records as [`queued`] makes them, each as `refers` says.
fn referring(
    store: &EmbeddedStore,
    n: usize,
    args: usize,
    row: usize,
    refers: Refer,
) -> Result<(), String> {
    (|| {
        prepare(store, &schema())?;
        let room = RunRoom {
            read: usize::MAX,
            written: usize::MAX,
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
                    handed: None,
                    declared: Vec::new(),
                }),
            })?;
            let table = "notes";
            let mut fields = Object::new();
            fields.insert("body", Value::String("b".to_owned()));
            fields.insert("plain", Value::String("p".repeat(row)));
            let insert = |id: String| RunWrite::Insert {
                table: table.to_owned(),
                id,
                root: true,
            };
            let first = if refers == Refer::Same { 2 * at } else { at };
            let parent = crate::fixture::minted(table, first);
            match refers {
                Refer::Same => {
                    store.run().write(
                        &insert(parent.clone()),
                        room,
                        &Value::Object(fields.clone()).encode(),
                    )?;
                    fields.insert("parent", Value::String(parent));
                    store.run().write(
                        &insert(crate::fixture::minted(table, 2 * at + 1)),
                        room,
                        &Value::Object(fields).encode(),
                    )?;
                }
                Refer::Earlier if at % 2 == 1 => {
                    fields.insert(
                        "parent",
                        Value::String(crate::fixture::minted(table, at - 1)),
                    );
                    store
                        .run()
                        .write(&insert(parent), room, &Value::Object(fields).encode())?;
                }
                Refer::Alone | Refer::Earlier => {
                    store
                        .run()
                        .write(&insert(parent), room, &Value::Object(fields).encode())?;
                }
            }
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
    queued(&store, n, args, row)?;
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
            Some(frame["args"][0]["request"]["records"].as_array()?.len())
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

/// What one connecting turn put on the wire while `n` small pushed mutations were queued, each
/// with a 16-byte argument and inserting its own row with its merge field written: its push frame
/// and the records it carries, the answer frame naming each row the device's own
/// (docs/spec/sync/push.yaml, Answered), each empty effects list absent, and the same answer
/// carrying each row whole with its hash and every effects list, as the deployment answered
/// before, and how many records the driver settled from the first. With `refers`, each record
/// also inserts a row naming the first by its minted id, which the answer names by its place where
/// it came down whole before, and `bound` counts the rows that hold the hosted id it took.
struct Wired {
    push: usize,
    records: usize,
    answer: usize,
    whole: usize,
    settled: usize,
    bound: usize,
    /// The engine operations the answer's frame took.
    operations: u64,
}

/// The answer of each record `counters` names: each row the device's own by its place, its
/// `readyThrough` the record's own counter and so absent, its inserts by place
/// (docs/spec/sync/push.yaml, Answered), or, when `whole`, as the deployment answered before: the
/// existing case with its hash and every effects list, each insert by ordinal and table, and with
/// `refers` the referring row whole.
fn answers(counters: &[u64], refers: Refer, whole: bool) -> String {
    counters
        .iter()
        .enumerate()
        .map(|(at, counter)| {
            let created = 1_764_000_000_000.25 + f64::from(u32::try_from(at).unwrap_or(0));
            let hosted = inserted(refers, at);
            let insert = |ordinal: usize, id: &str| {
                if whole {
                    format!(r#"{{"ordinal":{ordinal},"table":"notes","id":"{id}"}}"#)
                } else {
                    format!(r#""{id}""#)
                }
            };
            let through = if whole {
                format!(r#""readyThrough":{counter},"#)
            } else {
                String::new()
            };
            match refers {
                Refer::Same => {
                    let hosted = crate::fixture::convex_id(2 * at);
                    let child = crate::fixture::convex_id(2 * at + 1);
                    let created = 1_764_000_000_000.25 + f64::from(u32::try_from(at).unwrap_or(0));
                    let second = if whole {
                        format!(
                            r#"{{"table":"notes","rowId":"{child}","fields":{{"_creationTime":{created},"_id":"{child}","body":"b","parent":"{hosted}","plain":"{}"}}}}"#,
                            "p".repeat(16)
                        )
                    } else {
                        r#"{"at":1,"fields":{"body":"b"}}"#.to_owned()
                    };
                    format!(
                        r#"{{"outcome":"none",{through}"rows":[[{{"at":0,"fields":{{"body":"b"}}}},{second}]],"effects":{{"inserts":[[{},{}]]}}}}"#,
                        insert(0, &hosted),
                        insert(1, &child)
                    )
                }
                Refer::Earlier if at % 2 == 1 => {
                    let before = crate::fixture::convex_id(at - 1);
                    let row = if whole {
                        format!(
                            r#"{{"table":"notes","rowId":"{hosted}","fields":{{"_creationTime":{created},"_id":"{hosted}","body":"b","parent":"{before}","plain":"{}"}}}}"#,
                            "p".repeat(16)
                        )
                    } else {
                        r#"{"at":0,"fields":{"body":"b"}}"#.to_owned()
                    };
                    format!(
                        r#"{{"outcome":"none",{through}"rows":[[{row}]],"effects":{{"inserts":[[{}]]}}}}"#,
                        insert(0, &hosted)
                    )
                }
                Refer::Alone | Refer::Earlier => {
                    let row = if whole {
                        format!(
                            r#"{{"op":"put","table":"notes","rowId":"{hosted}","fields":{{"_creationTime":{created},"_id":"{hosted}","body":"b","plain":"{}"}},"plainHash":"{}"}}"#,
                            "p".repeat(16),
                            "0".repeat(64)
                        )
                    } else {
                        r#"{"at":0,"fields":{"body":"b"}}"#.to_owned()
                    };
                    let empty = if whole && refers == Refer::Alone {
                        r#","schedules":[],"uploads":[],"revisions":[]"#
                    } else {
                        ""
                    };
                    format!(
                        r#"{{"outcome":"none",{through}"rows":[[{row}]],"effects":{{"inserts":[[{}]]{empty}}}}}"#,
                        insert(0, &hosted)
                    )
                }
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// How many of `records` referring rows `store` holds, by the hosted id each took, naming the row
/// inserted before it by the hosted id its answer gave it, with the plain hash the deployment
/// names that row by as its base (docs/spec/sync/push.yaml, Answered).
fn held_bound(store: &EmbeddedStore, refers: Refer, records: usize) -> Result<usize, String> {
    let mut bound = 0;
    for at in 0..records {
        let (child, parent) = match refers {
            Refer::Same => (
                crate::fixture::convex_id(2 * at + 1),
                crate::fixture::convex_id(2 * at),
            ),
            Refer::Earlier if at % 2 == 1 => (
                crate::fixture::convex_id(at),
                crate::fixture::convex_id(at - 1),
            ),
            Refer::Alone | Refer::Earlier => continue,
        };
        let parent = Value::String(parent);
        let held = store
            .doc()
            .image("notes", &child)
            .map_err(|error| error.to_string())?
            .and_then(|row| match row {
                Value::Object(row) => row.get("parent").cloned(),
                _ => None,
            });
        let mut expected = Object::new();
        expected.insert("parent", parent.clone());
        expected.insert("plain", Value::String("p".repeat(16)));
        let base = store
            .remote()
            .doc()
            .read("notes", &child)
            .map_err(|error| error.to_string())?
            .and_then(|head| head.server_base);
        bound += usize::from(
            held == Some(parent)
                && base == Some(storage::AuthoritativeRow::plain(Some(&expected), &[])),
        );
    }
    Ok(bound)
}

fn wired(dir: &Path, n: usize, refers: Refer) -> Result<Wired, String> {
    let (store, mut entropy) = store(dir, &format!("wired-{n}-{}", refers as u8))?;
    referring(&store, n, 16, 16, refers)?;
    let held = Arc::clone(&store);
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let socket = reconnecting(&mut driver)?;
    driver.input(
        value::Time::ZERO,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    let (push, request, counters) = driver
        .effects()
        .iter()
        .find_map(|effect| {
            let Effect::Send { frame, .. } = effect else {
                return None;
            };
            let parsed: serde_json::Value = serde_json::from_str(frame).ok()?;
            let records = parsed["args"][0]["request"]["records"].as_array()?;
            if n == 1 && refers == Refer::Alone {
                println!("driver: wire: {frame}");
            }
            let counters: Vec<u64> = records
                .iter()
                .filter_map(|record| record["c"].as_u64())
                .collect();
            Some((frame.len(), parsed["requestId"].as_u64()?, counters))
        })
        .ok_or_else(|| "the connecting turn sent no push".to_owned())?;
    let records = counters.len();
    let answered = |whole: bool| answers(&counters, refers, whole);
    let frame = |answers: String| {
        format!(
            r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{answers}],"room":8192,{TRACE}}},"ts":"{}"}}"#,
            timestamp(1)
        )
    };
    let before = frame(answered(true));
    let whole = before.len();
    let text = frame(answered(false));
    if n <= 2 {
        println!("driver: wire: {text}");
    }
    let operations = held.maintenance().counters().operations;
    driver.input(
        value::Time::ZERO,
        Input::Frame {
            socket,
            text: &text,
        },
    );
    let operations = held.maintenance().counters().operations - operations;
    let settled = driver
        .effects()
        .iter()
        .map(|effect| match effect {
            Effect::Tick(tick) => tick.push_accepted,
            _ => 0,
        })
        .sum();
    let bound = held_bound(&held, refers, records)?;
    if refers != Refer::Alone && n <= 2 {
        println!("driver: wire: before {before}");
    }
    Ok(Wired {
        push,
        records,
        answer: text.len(),
        whole,
        settled,
        bound,
        operations,
    })
}

/// Each frame's bytes at 1, 4 and 16 records, each record's share from 4 to 16, and the frame
/// around one record.
fn sizes([one, four, sixteen]: [&Wired; 3]) {
    for each in [one, four, sixteen] {
        println!(
            "driver: wire: {} records: push {} B, answer {} B ({} B each row whole)",
            each.records, each.push, each.answer, each.whole
        );
    }
    let records = (sixteen.records - four.records).max(1);
    let (push, answer) = (
        (sixteen.push - four.push) / records,
        (sixteen.answer - four.answer) / records,
    );
    println!(
        "driver: wire: from {} to {} records: {push} B a record pushed, {answer} B answered; at 1, {} B the request around it, {} B the answer frame",
        four.records,
        sixteen.records,
        one.push.saturating_sub(push),
        one.answer.saturating_sub(answer)
    );
}

/// `bench-driver scale wire`: a push record's bytes on the wire and its answer's, each frame at 1,
/// 4 and 16 records (a call after a close carries half the queue, docs/spec/sync/push.yaml,
/// Lost), each record's share from 4 to 16 and the frame around them at 1.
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

pub fn wire() -> ExitCode {
    let dir = std::env::temp_dir().join(format!("remote-wire-{}", std::process::id()));
    let ran = (|| {
        let four = wired(&dir, 8, Refer::Alone)?;
        let plain = (
            wired(&dir, 1, Refer::Alone)?,
            wired(&dir, 32, Refer::Alone)?,
        );
        sizes([&plain.0, &four, &plain.1]);
        let same = (wired(&dir, 1, Refer::Same)?, wired(&dir, 6, Refer::Same)?);
        let earlier = (
            wired(&dir, 4, Refer::Earlier)?,
            wired(&dir, 8, Refer::Earlier)?,
        );
        let larger = wired(&dir, 40, Refer::Earlier)?;
        Ok::<_, String>((plain, same, earlier, larger))
    })();
    std::fs::remove_dir_all(&dir).ok();
    let (plain, same, earlier, larger) = match ran {
        Ok(ran) => ran,
        Err(error) => {
            println!("driver: {error}");
            return ExitCode::FAILURE;
        }
    };
    let (one, many) = &plain;
    let records = (many.records - one.records).max(1);
    let per = |one: usize, many: usize| (many - one) / records;
    let (push, answer, whole) = (
        per(one.push, many.push),
        per(one.answer, many.answer),
        per(one.whole, many.whole),
    );
    println!(
        "driver: wire: push {} B frame for {} record, {} B for {}: {push} B a record, {} B the request around them",
        one.push,
        one.records,
        many.push,
        many.records,
        one.push.saturating_sub(push)
    );
    println!(
        "driver: wire: answer {} B frame for {} record, {} B for {}: {answer} B a record ({whole} B each row whole), {} B the frame around them; {} records settled",
        one.answer,
        one.records,
        many.answer,
        many.records,
        one.answer.saturating_sub(answer),
        one.settled + many.settled
    );
    println!(
        "driver: wire: engine operations answering: {} for {} record, {} for {} ({} a record)",
        one.operations,
        one.records,
        many.operations,
        many.records,
        many.operations.saturating_sub(one.operations) / u64::try_from(records).unwrap_or(1)
    );
    let mut green = one.settled == one.records && many.settled == many.records;
    for (name, refers, (first, rest)) in [
        ("minted ref", Refer::Same, &same),
        ("earlier record's minted ref", Refer::Earlier, &earlier),
    ] {
        let records = (rest.records - first.records).max(1);
        let per = |one: usize, many: usize| (many - one) / records;
        println!(
            "driver: wire: {name}: answer {} B frame for {} record, {} B for {}: {} B a record ({} B with its referring row whole); push {} B a record; {} of {} records settled, {} of {} rows bound to the hosted id",
            first.answer,
            first.records,
            rest.answer,
            rest.records,
            per(first.answer, rest.answer),
            per(first.whole, rest.whole),
            per(first.push, rest.push),
            first.settled + rest.settled,
            first.records + rest.records,
            first.bound + rest.bound,
            refers.referring(first.records) + refers.referring(rest.records)
        );
        green &= first.settled == first.records
            && rest.settled == rest.records
            && first.bound == refers.referring(first.records)
            && rest.bound == refers.referring(rest.records);
    }
    for (small, big) in [(&earlier.0, &earlier.1), (&earlier.1, &larger)] {
        println!(
            "driver: wire: earlier record's minted ref push: {} B frame for {} records, {} B for {}: {} B a record",
            small.push,
            small.records,
            big.push,
            big.records,
            (big.push - small.push) / (big.records - small.records).max(1)
        );
    }
    green &= larger.settled == larger.records
        && larger.bound == Refer::Earlier.referring(larger.records);
    if green {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A sync timestamp as the endpoint spells it: its eight little-endian bytes in base64.
/// docs/spec/sync/status.yaml, Hosted: the `trace` a push call's answer carries, one that spent
/// nothing.
pub const TRACE: &str = r#""trace":{"segments":[],"read":0,"written":0,"contexts":0}"#;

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

/// The fingerprints of the rows `page` carries, in its order (docs/spec/sync/pages.yaml,
/// Fingerprint).
pub fn printed(page: &serde_json::Value) -> Result<Vec<[u8; 8]>, String> {
    let read = |name: &str| {
        storage::json::value(&serde_json::Value::Array(items(page, name)).to_string())
            .map_err(|error| error.to_string())
    };
    let (changes, files) = (read("changes")?, read("files")?);
    remote::pull::fingerprints(&changes.encode(), &files.encode())
        .map(|prints| {
            prints
                .into_iter()
                .map(|fingerprint| fingerprint.print)
                .collect()
        })
        .map_err(|error| error.to_string())
}

/// The rows `page` holds, sorted by fingerprint, as a device holding it names them.
fn holding(page: &serde_json::Value) -> Result<Arc<[storage::RemotePrint]>, String> {
    let mut held = items(page, "changes")
        .iter()
        .zip(printed(page)?)
        .map(|(row, print)| storage::RemotePrint {
            print,
            table: Arc::from(row["table"].as_str().unwrap_or("")),
            id: Arc::from(row["rowId"].as_str().unwrap_or("")),
        })
        .collect::<Vec<_>>();
    held.sort_unstable_by_key(|row| row.print);
    Ok(held.into())
}

/// Whether a `rows` answer carries a row.
fn carries(answer: &str) -> bool {
    answer.contains(r#""changes":[[{"#)
}

/// A `rows` read of `page`: every fingerprint, the rows the read's `known` does not name, and
/// the part unless the read names its digest; or that it holds, when it would carry none of them.
pub fn fetched(page: &serde_json::Value, read: &serde_json::Value) -> Result<String, String> {
    let prints = printed(page)?;
    let known = unbase64(read["known"]["$bytes"].as_str().unwrap_or(""));
    let known = known.chunks(8).collect::<std::collections::BTreeSet<_>>();
    let changes = items(page, "changes")
        .iter()
        .zip(&prints)
        .filter(|(_, print)| !known.contains(&print[..]))
        .map(|(change, _)| change.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let part = if page["resultHash"] == read["result"] {
        String::new()
    } else {
        [
            "result",
            "resultRows",
            "resultKeys",
            "withheld",
            "resultHash",
        ]
        .iter()
        .filter_map(|name| page.get(*name).map(|value| format!(r#","{name}":{value}"#)))
        .collect()
    };
    if changes.is_empty()
        && part.is_empty()
        && prints.len() == known.len()
        && prints.iter().all(|print| known.contains(&print[..]))
    {
        return Ok(r#"{"holds":true}"#.to_owned());
    }
    let files = page
        .get("files")
        .map_or_else(|| "[]".to_owned(), ToString::to_string);
    Ok(format!(
        r#"{{"fingerprints":{{"$bytes":"{}"}},"changes":[[{changes}]],"files":{files}{part}}}"#,
        base64(&prints.concat())
    ))
}

/// `page` with a `rows` answer of what changed in it taken in: the rows it removed gone, each
/// row it carries put, and its part when it carries one.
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
            "withheld",
            "resultHash",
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

/// The pages a deployment served, under the span its read's group named each by, which a page's
/// `rows` read names again (docs/spec/sync/pages.yaml, Watch).
#[derive(Default, Clone)]
pub struct Served {
    pages: BTreeMap<String, serde_json::Value>,
    /// Each `rows` subscription and the span it names.
    pub spans: Vec<(u64, String)>,
    reads: BTreeMap<u64, serde_json::Value>,
    /// The `rows` answers that carried a row.
    pub fetches: usize,
    standing: Vec<(u64, String)>,
}

fn rerun_moved(standing: Vec<(u64, String)>) -> Result<Vec<(u64, String)>, String> {
    standing
        .into_iter()
        .map(|(query, answer)| {
            let mut answer: serde_json::Value =
                serde_json::from_str(&answer).map_err(|error| error.to_string())?;
            for span in answer["spans"].as_array_mut().into_iter().flatten() {
                span["moved"] = serde_json::Value::Bool(true);
            }
            Ok((query, answer.to_string()))
        })
        .collect()
}

impl Served {
    /// What `named`, a group's page or a span's arguments, names of its page's span.
    fn key(named: &serde_json::Value) -> String {
        let mut fields = named
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, _)| {
                ![
                    "dirty",
                    "kind",
                    "runtime",
                    "owed",
                    "known",
                    "result",
                    "since",
                    "follows",
                    "withholds",
                ]
                .contains(&name.as_str())
            })
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>();
        fields.sort();
        fields.join(";")
    }

    pub fn keep(&mut self, answer: &str) {
        let Ok(answer) = serde_json::from_str::<serde_json::Value>(answer) else {
            return;
        };
        let named = answer["spans"].as_array().into_iter().flatten();
        for (page, named) in answer["pages"].as_array().into_iter().flatten().zip(named) {
            self.pages.insert(Self::key(named), page.clone());
        }
    }

    pub fn repage(&mut self, request: &serde_json::Value, page: serde_json::Value) {
        self.pages.insert(Self::key(request), page);
    }

    pub fn stand(&mut self, query: u64, answer: &str) {
        self.keep(answer);
        self.standing.push((query, answer.to_owned()));
    }

    pub fn moved(&mut self) -> Result<Vec<(u64, String)>, String> {
        rerun_moved(std::mem::take(&mut self.standing))
    }

    /// The answer to the `rows` read `request` subscribed as `query`, if it is one.
    pub fn answer(
        &mut self,
        query: u64,
        request: &serde_json::Value,
    ) -> Option<Result<String, String>> {
        if request["kind"] != "rows" {
            return None;
        }
        let key = Self::key(request);
        let answer = self.pages.get(&key).map(|page| fetched(page, request));
        self.spans.push((query, key));
        self.reads.insert(query, request.clone());
        if let Some(Ok(answer)) = &answer {
            self.fetches += usize::from(carries(answer));
        }
        answer
    }

    /// A session ended: its subscriptions with it.
    #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
    pub fn clear(&mut self) {
        self.spans.clear();
        self.reads.clear();
        self.standing.clear();
    }

    #[cfg(feature = "device")]
    /// The `rows` subscription `query` the device let go of.
    pub fn remove(&mut self, query: u64) {
        self.spans.retain(|(span, _)| *span != query);
        self.standing.retain(|(span, _)| *span != query);
        self.reads.remove(&query);
    }

    /// Each `rows` subscription of the span `named` and its answer as the span's page now reads.
    #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
    pub fn spanned(&mut self, named: &serde_json::Value) -> Result<Vec<(u64, String)>, String> {
        let key = Self::key(named);
        let Some(page) = self.pages.get(&key) else {
            return Ok(Vec::new());
        };
        let mut answers = Vec::new();
        for (query, _) in self.spans.iter().filter(|(_, span)| *span == key) {
            let read = self.reads.get(query).ok_or("the query reads no rows")?;
            let answer = fetched(page, read)?;
            self.fetches += usize::from(carries(&answer));
            answers.push((*query, answer));
        }
        Ok(answers)
    }
}

/// Each page a deployment holds as it reads now, every row whole, by page id.
pub type Pages = BTreeMap<String, serde_json::Value>;

/// A deployment for the rows lane: it answers the driver's frames as the sync endpoint does, one
/// page of one row per scope entry, and later changes every page whose watch it answers in one
/// transition.
pub struct Deployment {
    pub(super) driver: RemoteDriver,
    /// The driver's store, read beside it.
    pub store: Arc<EmbeddedStore>,
    socket: u32,
    pub version: (u32, u64),
    /// Each `rows` subscription and the page it watches.
    pub watching: Vec<(u64, String)>,
    pub standing: Vec<(u64, String)>,
    reads: BTreeMap<u64, serde_json::Value>,
    pages: Pages,
    /// The session's `embedded:pull identity` read, once it asks.
    pub identity: Option<u64>,
    /// The gate's own `Authenticate` calls, whose identity reads it answers itself: the read a
    /// driver opens with is answered as it is asked, keeping the store's partition.
    authenticates: usize,
    /// The `rows` answers that carried a row.
    pub fetches: usize,
    /// The `rows` reads the driver subscribed, each a page it watches anew.
    pub asked: usize,
    /// The fields each `open` named.
    opened: Vec<usize>,
    /// The re-runs the driver asked for, and those naming no row the device holds.
    pub reruns: usize,
    pub whole: usize,
    /// Whether a re-run is answered with its page whole, as an open's is.
    pub rerunning: bool,
    /// Whether a re-run serves the page as the deployment holds it, rather than a fresh one.
    pub serving: bool,
    /// The entries (by `n`) whose open answers `pieces` more pages after the first, as a split
    /// does, each page `10000` past the one before it.
    pub pieced: std::ops::Range<usize>,
    pub pieces: usize,
    /// Added to every page an open answers, so a page opened again takes no earlier page's id.
    pub offset: usize,
    /// The re-runs answered before one goes unanswered, if any.
    pub stall: Option<usize>,
    /// The re-runs left unanswered while `rerunning` is off, each with its request.
    parked: Vec<(u64, serde_json::Value)>,
    /// The pages (by id) whose `rows` reads the handler refuses.
    pub refuses: std::collections::BTreeSet<String>,
    /// The console lines every answer's run writes, and how many have been printed.
    pub lines: Vec<String>,
    pub printed: usize,
    /// Each printed answer's lines with the client they route to.
    pub logged: Vec<(remote::Route, remote::sync::Logged)>,
    /// Whether a `rows` read waits, unanswered, for the transition a gate plays.
    pub silent: bool,
    /// The refusals the driver reported, begun or ended.
    pub refusals: usize,
    /// The `rejected` revisions the driver's ticks reported kept.
    pub revisions: usize,
    /// Each revision the driver's ticks reported, by its archived id.
    pub revised: Vec<String>,
    /// The revisions a tick reported beside a change of the row they were kept of: the row
    /// rendered without the refused record in the turn that kept it.
    pub rendered: usize,
    /// A page whose next open its read refuses (docs/spec/sync/pages.yaml, Withheld).
    pub withhold: Option<String>,
    /// The entry (by `n`) whose pages name a table the device's schema does not hold.
    pub foreign: Option<usize>,
    /// The page (by its number) whose next open answer names a table the device's schema does
    /// not hold.
    pub tampered: Option<usize>,
    /// The fingerprints each `rows` watch named known when it was put on the wire.
    pub knowns: Vec<usize>,
    /// The pushes on the wire, answered only by `commit`.
    pub pushes: Vec<u64>,
    /// The records each push the driver sent carried, in order.
    pub carried: Vec<usize>,
    /// The driver's last pending counts.
    pub pending: Option<remote::RemoteWork>,
    /// The pages whose open or re-run was answered, in order.
    pub answered: Vec<String>,
    /// The re-runs' queries already answered, which a socket opened again asks once more.
    reasked: std::collections::BTreeSet<u64>,
    /// The bytes of the last `rows` read's arguments.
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
    /// A row a record inserted, as a member and a change, which the next open of the page `pg0`
    /// carries beside its own.
    pub born: Option<(String, String)>,
    pub mints: BTreeMap<String, String>,
    /// The `resolve` answers held back while some.
    pub resolves: Option<Vec<(u64, String)>>,
    pub feeds: Vec<String>,
    /// The ends the driver reported.
    pub ended: usize,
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
    /// The bytes of every `resolve` request's arguments.
    pub resolved: usize,
    /// The op of each GET of a hosted file the driver asked, in order.
    pub downloads: Vec<u32>,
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
            std::mem::take(&mut self.standing),
            std::mem::take(&mut self.reads),
            std::mem::take(&mut self.pages),
            std::mem::take(&mut self.opened),
            std::mem::take(&mut self.parked),
            std::mem::take(&mut self.refuses),
            std::mem::take(&mut self.lines),
            std::mem::take(&mut self.logged),
            std::mem::take(&mut self.knowns),
            std::mem::take(&mut self.pushes),
            std::mem::take(&mut self.carried),
            std::mem::take(&mut self.answered),
            std::mem::take(&mut self.reasked),
            std::mem::take(&mut self.mints),
        ));
        drop((
            std::mem::take(&mut self.resolves),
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
    pub fn new(driver: RemoteDriver, store: Arc<EmbeddedStore>, socket: u32) -> Self {
        Self {
            driver,
            store,
            socket,
            version: (0, 0),
            watching: Vec::new(),
            standing: Vec::new(),
            reads: BTreeMap::new(),
            pages: BTreeMap::new(),
            identity: None,
            authenticates: 0,
            fetches: 0,
            asked: 0,
            opened: Vec::new(),
            reruns: 0,
            whole: 0,
            rerunning: false,
            serving: false,
            pieced: 0..0,
            pieces: 0,
            offset: 0,
            stall: None,
            parked: Vec::new(),
            refuses: std::collections::BTreeSet::new(),
            lines: Vec::new(),
            printed: 0,
            logged: Vec::new(),
            silent: false,
            refusals: 0,
            revisions: 0,
            revised: Vec::new(),
            rendered: 0,
            withhold: None,
            foreign: None,
            tampered: None,
            knowns: Vec::new(),
            pushes: Vec::new(),
            carried: Vec::new(),
            pending: None,
            answered: Vec::new(),
            reasked: std::collections::BTreeSet::new(),
            fetched: 0,
            added: 0,
            removed: 0,
            opens: 0,
            blocks: 0,
            allocated: 0,
            applied: 0,
            wide: 1,
            results: 0,
            born: None,
            mints: BTreeMap::new(),
            resolves: None,
            feeds: Vec::new(),
            ended: 0,
            clocked: 0,
            body: Body::Text,
            held: BTreeMap::new(),
            markers: Some(r#"{"markers":[]}"#),
            requests: Vec::new(),
            resolved: 0,
            downloads: Vec::new(),
        }
    }

    /// The resolves the driver sent and the rows they named.
    pub const fn resolves(&self) -> (u64, u64) {
        self.driver.resolves()
    }

    /// The `rows` subscription that watches the page `id` now.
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
    pub const fn paged(&self) -> u64 {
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

    /// The rows a room placed that no pair names, handed to the driver as the core hands it a
    /// render's (docs/spec/sync/peers.yaml, Placed).
    pub fn unpaired(&mut self, rows: Vec<(String, String)>) {
        self.driver.unpaired(value::Time::ZERO, rows);
    }

    /// The keyring reads `reads` handed to the driver as the core's keys want them, `reloaded`
    /// when those keys were loaded afresh since they last asked.
    pub fn keyrings(&mut self, reads: BTreeMap<String, remote::KeyringRead>, reloaded: bool) {
        self.driver
            .keyrings(value::Time::ZERO, reads, Vec::new(), reloaded);
    }

    /// `appends` handed to the driver as the core's keys hand it their appends.
    pub fn append(&mut self, appends: Vec<remote::KeyringAppend>) {
        self.driver
            .keyrings(value::Time::ZERO, BTreeMap::new(), appends, false);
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

    /// What the `rows` read `query` answers once `answer`, what changed in its page, is taken
    /// in: the read over the page as it reads now; any other answer as it is.
    fn spanning(&mut self, query: u64, answer: &str) -> String {
        let (Some((_, id)), Some(read)) = (
            self.watching.iter().find(|(span, _)| *span == query),
            self.reads.get(&query),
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
        let answer =
            fetched(page, read).unwrap_or_else(|error| format!(r#"{{"refused":"{error}"}}"#));
        self.fetches += usize::from(carries(&answer));
        answer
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
                let value = self.spanning(*query, value);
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

    /// An open's page, which names its member, or what changed in the page `page_id`; either
    /// carries its result, the one row, whole.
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
        let named = page_id.map_or_else(
            || format!(r#""members":[[{{"table":"notes","rowId":"r{at}"}}]],"#),
            |id| format!(r#""pageId":"{id}","removed":[],"#),
        );
        format!(
            r#"{{{named}"changes":[[{{"table":"notes","rowId":"r{at}","fields":{{"body":{body}}}}}]],"files":[],"result":{{"page":[null],"isDone":true,"continueCursor":"c"}},"resultRows":[{{"path":"/page/0","table":"notes","rowId":"r{at}"}}],"resultHash":"{hash}{at}"}}"#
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
        let members = list(&|at_row| format!(r#"{{"table":"notes","rowId":"{}"}}"#, id(at_row)));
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
            r#"{{"members":[[{members}]],"changes":[[{carried}]],"files":[],"result":{{"page":[{result}],"isDone":true,"continueCursor":"c"}},"resultRows":[{listed}],"resultHash":"{hash}{at}"}}"#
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
        self.standing.clear();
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
                r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{record}],"room":8192,{TRACE}}},"ts":"{}"}}"#,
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
                    self.refusals += Self::refusals(&tick);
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
                Effect::Ended(_) => self.ended += 1,
                Effect::Download { op, .. } => self.downloads.push(op),
                Effect::Tick(tick) => {
                    self.refusals += Self::refusals(&tick);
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
                        && !matches!(
                            add["args"][0]["request"]["kind"].as_str(),
                            Some("identity" | "contract")
                        )
                })
                .count();
            self.removed += frame["modifications"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|modification| modification["type"] == "Remove")
                .count();
            self.answer(&frame)?;
        }
        Ok(())
    }

    fn resolve_answer(&self, request: &serde_json::Value) -> String {
        let named = request["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                row["lineage"]
                    .as_str()
                    .and_then(|lineage| self.mints.get(lineage))
                    .map_or_else(|| "null".to_owned(), |hosted| format!(r#""{hosted}""#))
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(r#"{{"named":[{named}]}}"#)
    }

    fn opened(&mut self, open: &serde_json::Value, hash: &str) -> String {
        self.opens += 1;
        let at = open["args"]["n"].as_u64().unwrap_or(0);
        let at = usize::try_from(at).unwrap_or(0);
        let id = format!("pg{}", at + self.offset);
        if self.withhold.as_deref() == Some(id.as_str()) {
            self.withhold = None;
            return r#"{"withheld":"gone","code":"EMBEDDED_INVALID_ARGUMENT"}"#.to_owned();
        }
        let count = if self.pieced.contains(&at) {
            self.pieces
        } else {
            0
        };
        let ats = (0..=count)
            .map(|piece| at + 10_000 * piece + self.offset)
            .collect::<Vec<_>>();
        let table = if self.foreign == Some(at) {
            r#""table":"foreign""#
        } else {
            r#""table":"notes""#
        };
        let pages = ats
            .iter()
            .map(|at| {
                let table = if self.tampered == Some(*at) {
                    self.tampered = None;
                    r#""table":"foreign""#
                } else {
                    table
                };
                let page = if self.wide > 1 {
                    Self::wide(*at, self.wide, hash, None)
                } else {
                    self.bodied(None, *at, hash, "x")
                }
                .replace(r#""table":"notes""#, table);
                let page = match self.born.take_if(|_| *at == 0) {
                    Some((member, change)) => page
                        .replacen(r#""members":[["#, &format!(r#""members":[[{member},"#), 1)
                        .replacen(r#""changes":[["#, &format!(r#""changes":[[{change},"#), 1),
                    None => page,
                };
                self.keep(*at, &page);
                self.answered.push(format!("pg{at}"));
                page
            })
            .collect::<Vec<_>>();
        format!(
            r#"{{"pages":[{}],"spans":[{}]}}"#,
            pages.join(","),
            ats.iter()
                .map(|at| format!(r#"{{"at":{at}}}"#))
                .collect::<Vec<_>>()
                .join(",")
        )
    }

    pub fn moved(&mut self) -> Result<(), String> {
        let updates = rerun_moved(std::mem::take(&mut self.standing))?;
        self.transition(self.version.0, &updates);
        self.drain()
    }

    fn revisions(tick: &remote::RemoteTick) -> usize {
        tick.events
            .iter()
            .filter(|event| matches!(event, remote::TickEvent::Revision(..)))
            .count()
    }

    fn refusals(tick: &remote::RemoteTick) -> usize {
        tick.events
            .iter()
            .filter(|event| matches!(event, remote::TickEvent::Refusal(_)))
            .count()
    }

    /// A handler's refusal of a page's run.
    pub const REFUSED: &'static str = r#"{"refused":"no","code":"EMBEDDED_INVALID_ARGUMENT"}"#;

    /// Answers the re-runs left on the wire, from here on answering each.
    pub fn unpark(&mut self) -> Result<(), String> {
        self.rerunning = true;
        for (query, request) in std::mem::take(&mut self.parked) {
            if let Some(answer) = self.rerun(&request) {
                self.reasked.insert(query);
                self.transition(self.version.0, &[(query, answer)]);
            }
        }
        self.drain()
    }

    /// A re-run counted, and its page whole when re-runs are answered.
    fn rerun(&mut self, request: &serde_json::Value) -> Option<String> {
        self.reruns += 1;
        if request["known"]["$bytes"] == "" {
            self.whole += 1;
        }
        if !self.rerunning {
            return None;
        }
        if let Some(left) = &mut self.stall {
            if *left == 0 {
                return None;
            }
            *left -= 1;
        }
        let at = usize::try_from(request["at"].as_u64()?).ok()?;
        let id = format!("pg{at}");
        self.answered.push(id.clone());
        let page = if self.serving {
            Self::served(self.pages.get(&id)?, request).ok()?
        } else {
            let page = self.bodied(None, at, "h", "x");
            self.keep(at, &page);
            page
        };
        Some(format!(r#"{{"pages":[{page}],"spans":[{{"at":{at}}}]}}"#))
    }

    fn results(tick: &remote::RemoteTick) -> usize {
        tick.events
            .iter()
            .filter(|event| matches!(event, remote::TickEvent::Result(_)))
            .count()
    }

    fn served(page: &serde_json::Value, request: &serde_json::Value) -> Result<String, String> {
        let mut served: serde_json::Value =
            serde_json::from_str(&fetched(page, request)?).map_err(|error| error.to_string())?;
        let members = items(page, "changes")
            .iter()
            .map(|row| serde_json::json!({ "table": row["table"], "rowId": row["rowId"] }))
            .collect::<Vec<_>>();
        served["members"] = serde_json::json!([members]);
        if let Some(served) = served.as_object_mut() {
            served.remove("fingerprints");
        }
        Ok(served.to_string())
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

    /// The answer of a keyring `find` the core's keys hold: no keyring of that name.
    fn keyring(add: &serde_json::Value, query: u64) -> Option<(u64, String)> {
        (add["udfPath"] == "_embedded/keyrings:find").then(|| (query, "[]".to_owned()))
    }

    fn answer(&mut self, frame: &serde_json::Value) -> Result<(), String> {
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = u32::try_from(frame["newVersion"].as_u64().unwrap_or(0)).unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    if add["type"] == "Remove" {
                        self.watching.retain(|(watched, _)| *watched != query);
                        self.standing.retain(|(standing, _)| *standing != query);
                        self.reads.remove(&query);
                        self.held.remove(&query);
                    }
                    if add["type"] != "Add" {
                        continue;
                    }
                    let request = &add["args"][0]["request"];
                    match request["kind"].as_str() {
                        Some("open") => {
                            let answer = self.opened(request, "h");
                            self.standing.push((query, answer.clone()));
                            updates.push((query, answer));
                        }
                        Some("rows") => {
                            let id = format!("pg{}", request["at"]);
                            self.feeds.extend(
                                request["follows"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|follow| {
                                        follow["field"].as_str().map(str::to_owned)
                                    }),
                            );
                            self.fetched = request.to_string().len();
                            self.knowns.push(
                                unbase64(request["known"]["$bytes"].as_str().unwrap_or("")).len()
                                    / 8,
                            );
                            if self.silent {
                            } else if self.refuses.contains(&id) {
                                updates.push((query, Self::REFUSED.to_owned()));
                            } else if let Some(page) = self.pages.get(&id) {
                                let answer = fetched(page, request)?;
                                self.fetches += usize::from(carries(&answer));
                                updates.push((query, answer));
                            }
                            self.watching.push((query, id));
                            self.reads.insert(query, request.clone());
                            self.asked += 1;
                        }
                        Some("identity") => updates.extend(self.identified(query)),
                        Some("resolve") => {
                            self.resolved += request.to_string().len();
                            let answer = self.resolve_answer(request);
                            match &mut self.resolves {
                                Some(held) => held.push((query, answer)),
                                None => updates.push((query, answer)),
                            }
                        }
                        Some("rerun") => {
                            if self.reasked.contains(&query) {
                                continue;
                            }
                            if let Some(answer) = self.rerun(request) {
                                self.reasked.insert(query);
                                updates.push((query, answer));
                            } else {
                                self.parked.push((query, request.clone()));
                            }
                        }
                        Some("markers") => {
                            self.held.insert(query, request.clone());
                            updates.extend(self.markers.map(|answer| (query, answer.to_owned())));
                        }
                        Some("follow" | "status" | "owed") => {
                            self.held.insert(query, request.clone());
                        }
                        _ => updates.extend(Self::keyring(add, query)),
                    }
                }
                self.transition(new, &updates);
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
        Ok(())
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
    /// The bytes of the arguments of the watch the change holds again.
    frame: usize,
    /// The bytes of the watch's answer as the subscription carries it.
    wire: usize,
    /// The driver's allocations and bytes allocated over the turns that take the watch's answer
    /// up.
    turn: (u64, u64),
    /// Of those, decoding the transition that carries the watch's answer and the answer itself.
    decode: (u64, u64),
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
    let digest = format!("{n:064x}");
    let part = if whole {
        let skeleton = vec!["null"; n].join(",");
        let rows = (0..n)
            .map(|at| format!(r#"{{"path":"/page/{at}","table":"notes","rowId":"r{at}"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            r#","result":{{"page":[{skeleton}],"isDone":true,"continueCursor":"c"}},"resultRows":[{rows}],"resultHash":"{digest}""#
        )
    } else {
        String::new()
    };
    format!(r#"{{"pageId":"{id}","removed":[],"changes":[[{puts}]],"files":[]{part}}}"#)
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
    let read = deployment
        .reads
        .get(&query)
        .cloned()
        .ok_or("the page's watch reads no rows")?;
    let mut page = deployment
        .pages
        .get(&id)
        .cloned()
        .ok_or("the deployment holds no page")?;
    let held = holding(&page)?;
    merged(
        &mut page,
        &serde_json::from_str(&template).map_err(|error| error.to_string())?,
    );
    let span = fetched(&page, &read)?;
    let probe = format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":0,"identity":0,"ts":"{at}"}},"endVersion":{{"querySet":0,"identity":0,"ts":"{at}"}},"modifications":[{{"type":"QueryUpdated","queryId":{query},"value":{span},"logLines":[]}}]}}"#,
        at = timestamp(0)
    );
    let (decoded, read) = HEAP.measure(|| {
        let Ok(ServerMessage::Transition { modifications, .. }) = ServerMessage::decode(&probe)
        else {
            return false;
        };
        modifications
            .into_iter()
            .all(|modification| match modification {
                StateModification::QueryUpdated { value, .. } => {
                    Span::fetched(value.shared(), &id, &held).is_ok()
                }
                _ => false,
            })
    });
    if !read {
        return Err("the changed page's answer does not decode".to_owned());
    }
    let before = super::store::files(&path);
    bench_trace::phases::clear();
    deployment.transition(query_set, &[(query, template)]);
    deployment.drain()?;
    for (phase, [entries, blocks, bytes]) in bench_trace::phases::take() {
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
        frame: deployment.fetched,
        wire: span.len(),
        turn: (deployment.blocks, deployment.allocated),
        decode: (decoded.blocks, decoded.allocated),
        written,
    })
}

/// docs/spec/fields/log.yaml, Unlanded
fn capped(dir: &Path, n: usize) -> Result<usize, String> {
    let (store, entropy) = store(dir, &format!("capped-{n}"))?;
    queued(&store, n, 0, 0)?;
    let mut deployment = entered(store, entropy, 0)?;
    deployment.drain()?;
    Ok(deployment.opened.iter().sum())
}

/// The changed pages taken up while `n` held pages all change during an in-place authentication:
/// before the identity read answers, after an answer that keeps the store's partition, and after
/// one that moves it, which must end the driver closed.
fn authenticate(dir: &Path, n: usize) -> Result<(usize, usize, usize), String> {
    let mut taken = [0; 3];
    for (moves, key) in [(false, ""), (true, "user|moved")] {
        let name = format!("authenticate-{n}-{moves}");
        let mut deployment = watching(dir, &name, n, Some("unauthenticated"))?;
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
        let before = deployment.asked;
        taken[0] += before;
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
            taken[1] += deployment.asked - before;
        }
    }
    Ok((taken[0], taken[1], taken[2]))
}

/// What `embedded:pull identity` answers a session that names no one.
pub fn signed_out() -> String {
    format!(
        r#"{{"contractId":"{}","identityKey":"","identity":null,"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
        storage::CURRENT_WIRE_CONTRACT_ID
    )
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

/// The push frames a driver sends while it authenticates in place with a push and its field's
/// `open` unanswered, its socket dropping and opening again during the pause, and then once the
/// identity read answers, keeping the store's partition or, with `moves`, moving it (one when the
/// push and the open each go once); and the sockets it opened meanwhile.
/// The authentication's own read carries the session through the drop: it neither ends nor
/// answers before the deployment does, as the kernel's session goes on only while it waits.
fn resent(dir: &Path, moves: bool) -> Result<(usize, usize, usize), String> {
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
    let kinds = ["batch", "open"].map(|kind| {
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
    Ok((paused, if kinds == [1, 1] { 1 } else { sent }, connects))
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
                forward: false,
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
    split(dir, name, n, partition, 0..0, 0)
}

/// `watching`, the field rich: what a write follows by the field log, a held text field never
/// being followed (docs/spec/fields/merge.yaml, Unlogged).
pub fn watching_rich(dir: &Path, name: &str, n: usize) -> Result<Deployment, String> {
    let mut deployment = entries_under(dir, name, n, None, &crate::fixture::device::logged())?;
    deployment.body = Body::Logged;
    pages(deployment, n, 0..0, 0)
}

/// `watching`, the entries in `split` each holding `extra` more pages after the first.
pub fn split(
    dir: &Path,
    name: &str,
    n: usize,
    partition: Option<&str>,
    split: std::ops::Range<usize>,
    extra: usize,
) -> Result<Deployment, String> {
    pages(entries(dir, name, n, partition)?, n, split, extra)
}

fn pages(
    mut deployment: Deployment,
    n: usize,
    split: std::ops::Range<usize>,
    extra: usize,
) -> Result<Deployment, String> {
    let pages = n + extra * split.clone().filter(|at| *at < n).count();
    deployment.pieced = split;
    deployment.pieces = extra;
    deployment.drain()?;
    deployment.moved()?;
    if deployment.watching.len() != pages {
        return Err(format!(
            "{} of {pages} pages are watched",
            deployment.watching.len()
        ));
    }
    deployment.fetches = 0;
    deployment.asked = 0;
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

fn entries_under(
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
    Ok(Deployment::new(driver, reader, socket))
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
    let (few, many) = (bound(dir, 16)?, bound(dir, 160)?);
    held &= report(
        "dispatch: ids bound",
        "engine operations",
        16,
        as_i64(usize::try_from(few).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(many).unwrap_or(usize::MAX)),
        "<= 20x",
        many <= 20 * few.max(1),
    );
    Ok(held)
}

/// The gates of the turn that settles one push while `n` other fields are followed, and its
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
        "drain-fields: a settled push",
        "allocations",
        n,
        at(small),
        at(large),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    let held_total = small <= 48 && large <= 48;
    println!(
        "{}",
        super::gate(
            "S8",
            "drain-fields: a settled push (floor 30, 1.6x)",
            "allocations",
            (n as u64, 10 * n as u64),
            (small, large),
            "<= 48",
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
    let (small, large) = (rejecting(dir, 16 << 10)?, rejecting(dir, 160 << 10)?);
    held &= report(
        "push: a rejected answer's data",
        "allocated bytes",
        16 << 10,
        at(small),
        at(large),
        "<= 2.5 a byte of data added",
        (large - small) * 2 <= 5 * ((160 << 10) - (16 << 10)),
    );
    let (small, large) = (dispatched(dir, n)?, dispatched(dir, 10 * n)?);
    held &= report(
        "dispatch: a call",
        "allocations a carried record",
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
    let (store, entropy) = store(dir, name)?;
    queued(&store, n, 16, 16)?;
    Ok((store, entropy))
}

pub fn response(request: u64, answers: &str) -> String {
    format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{answers}],"room":8192,{TRACE}}}}}"#
    )
}

pub const NONE: &str = r#"{"outcome":"none","readyThrough":0,"rows":[],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#;

fn accepted(driver: &mut RemoteDriver) -> Result<(), String> {
    driver
        .effects()
        .iter()
        .any(|effect| matches!(effect, Effect::Tick(tick) if tick.push_accepted == 1))
        .ok_or_else(|| "the push did not settle".to_owned())
}

pub fn granted(store: &EmbeddedStore, n: usize) -> Result<(), storage::StorageError> {
    let ids: Vec<String> = (1..=n).map(super::store::convex_id).collect();
    store.remote().page().write(storage::RemotePageWrite {
        withheld: Vec::new(),
        subscription: "s".to_owned(),
        members: storage::Membership::Whole(
            ids.iter()
                .map(|id| storage::RemoteMember {
                    table: "notes".to_owned(),
                    server_document_id: id.clone(),
                })
                .collect(),
        ),
        projections: ids
            .iter()
            .map(|id| {
                let mut row = Object::new();
                row.insert("_creationTime", Value::Float64(1.0));
                storage::AuthoritativeRow {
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

/// The allocations of the turn that settles one push, and the allocations of its phases: the
/// driver's dispatch of the answer, its settlement, and the store's.
fn settled(dir: &Path, n: usize) -> Result<(u64, bench_trace::phases::Totals), String> {
    bench_trace::phased();
    let (store, entropy) = crowded(dir, &format!("drain-{n}"), 1)?;
    granted(&store, n).map_err(|error| error.to_string())?;
    let (mut driver, socket, flight) = linked(store, entropy)?;
    let request = requested(&flight).ok_or("the driver sent no push")?;
    let text = response(request, NONE);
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

fn rejecting(dir: &Path, data: usize) -> Result<u64, String> {
    let (store, entropy) = crowded(dir, &format!("reject-{data}"), 1)?;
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
            Some(frame["args"][0]["request"]["records"].as_array()?.len())
        })
        .ok_or("the connecting turn sent no push")?;
    Ok(usage.blocks / u64::try_from(records.max(1)).unwrap_or(u64::MAX))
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

/// The allocations of a transition that holds a result of `n` rows, and of taking that result up
/// as a watch answer.
fn answer(n: usize) -> Result<(u64, u64), String> {
    let mut client = SyncClient::new();
    let path: UdfPath = "embedded:pull".parse().map_err(|_| "a function path")?;
    let subscriber = client.subscribe(path, Object::new());
    let held = (0..n)
        .map(|at| storage::RemotePrint {
            print: u64::try_from(at).unwrap_or(u64::MAX).to_be_bytes(),
            table: Arc::from("notes"),
            id: Arc::from(format!("r{at}")),
        })
        .collect::<Arc<[_]>>();
    let mut page = Object::new();
    page.insert(
        "fingerprints",
        Value::Bytes(held.iter().flat_map(|row| row.print).collect()),
    );
    page.insert("changes", Value::Array(Vec::new()));
    page.insert("files", Value::Array(Vec::new()));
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
            Span::fetched(value.shared(), "page", &held).map(drop)
        }
        _ => Ok(()),
    });
    watched.map_err(|error| error.to_string())?;
    Ok((received.blocks, taken.blocks))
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
    for (gate, at, at_m) in [
        ("rows: one changed row's watch", small.frame, large.frame),
        ("rows: one changed row's answer", small.wire, large.wire),
    ] {
        held &= report(
            gate,
            "bytes",
            100,
            as_i64(at),
            as_i64(at_m),
            "<= 11 B a row more",
            at_m <= at + 11 * 900,
        );
    }
    held &= report(
        "answer: the turn",
        "allocations",
        100,
        i64::try_from(small.turn.0).unwrap_or(i64::MAX),
        i64::try_from(large.turn.0).unwrap_or(i64::MAX),
        "<= 1.2x",
        5 * large.turn.0 <= 6 * small.turn.0,
    );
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
        as_i64(paused + paused_m),
        as_i64(paused + paused_m + moved),
        "none (then once, kept)",
        paused + paused_m + moved == 0 && kept == 1,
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
    deployment.moved()?;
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
        "held subscription resident (P3 floor 1,712 B, 1.6x)",
        "live bytes an entry adds past the first",
        n,
        added_n,
        added_m,
        "<= 2739",
        added_n <= 2739 && added_m <= 2739,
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
        n,
        rest(small, few, unfolded),
        rest(large, many, unfolded_m),
        "<= 2x",
        rest(large, many, unfolded_m) <= 2 * rest(small, few, unfolded).max(1),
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
    held &= report(
        "answers: a take-up",
        "allocations",
        1_000,
        as_i64(usize::try_from(taken).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(taken_m).unwrap_or(usize::MAX)),
        "<= 2x",
        taken_m <= 2 * taken.max(1),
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
    let subscribe = |driver: &mut RemoteDriver, query: u64| {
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

/// The gate of a begin refused beside an open transaction: the open transaction's commit leaves
/// the creation time and commit sequence it noted (docs/spec/storage/migration.md, Setup).
fn begun(dir: &Path) -> Result<bool, String> {
    let (store, _) = laid(dir, "begun")?;
    let (refused, creation_time, commit_seq) = store
        .maintenance()
        .refused_begin()
        .map_err(|error| error.to_string())?;
    let holds = refused && creation_time == Some(5.0) && commit_seq == Some(7);
    println!(
        "{}",
        super::gate(
            "L2",
            "begun: a refused begin",
            "marks the commit left",
            (1, 1),
            (
                i64::from(creation_time == Some(5.0)),
                i64::from(commit_seq == Some(7))
            ),
            "both noted",
            holds
        )
    );
    Ok(holds)
}

/// docs/spec/storage/close.md, Settled: a close whose own step fails answers, and a second close
/// answers as the first.
fn closed(dir: &Path) -> Result<bool, String> {
    let (store, entropy) = store(dir, "closed")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, _, _) = linked(store, entropy)?;
    let now = value::Time::ZERO;
    driver.refuse_close();
    let mut effects = Vec::new();
    for call in [2, 3] {
        driver.input(
            now,
            Input::Call {
                call,
                command: Command::Close,
            },
        );
        effects.extend(driver.effects());
    }
    let answer = |call: u64| {
        effects.iter().find_map(|effect| match effect {
            Effect::Answer {
                call: answered,
                answer,
            } if *answered == call => Some(
                answer
                    .as_ref()
                    .map(|_| ())
                    .map_err(remote::RemoteError::code),
            ),
            _ => None,
        })
    };
    let (first, second) = (answer(2), answer(3));
    let ended = effects
        .iter()
        .any(|effect| matches!(effect, Effect::Ended(Err(_))));
    Ok(report(
        "close: a close whose own step fails",
        "closes unanswered",
        1,
        i64::from(first.is_none()),
        i64::from(second.is_none()),
        "none, both the one outcome",
        ended && first.is_some() && first == second,
    ))
}

/// docs/spec/storage/close.md, Settled: a close whose own step panics answers, and a second close
/// answers as the first.
fn panicked(dir: &Path) -> Result<bool, String> {
    let (store, entropy) = store(dir, "panicked")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, _, _) = linked(store, entropy)?;
    let now = value::Time::ZERO;
    driver.panic_close();
    let mut effects = Vec::new();
    for call in [2, 3] {
        let input = Input::Call {
            call,
            command: Command::Close,
        };
        if let Err(payload) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| driver.input(now, input)))
        {
            driver.panicked(remote::RemoteExit::panic(payload.as_ref(), None));
        }
        effects.extend(driver.effects());
    }
    let answer = |call: u64| {
        effects.iter().find_map(|effect| match effect {
            Effect::Answer {
                call: answered,
                answer,
            } if *answered == call => Some(
                answer
                    .as_ref()
                    .map(|_| ())
                    .map_err(remote::RemoteError::code),
            ),
            _ => None,
        })
    };
    let (first, second) = (answer(2), answer(3));
    let ended = effects
        .iter()
        .any(|effect| matches!(effect, Effect::Ended(Err(_))));
    Ok(report(
        "close: a close whose own step panics",
        "closes unanswered",
        1,
        i64::from(first.is_none()),
        i64::from(second.is_none()),
        "none, both the one outcome",
        ended && first.is_some() && first == second,
    ))
}

/// docs/spec/storage/ids.md, Behind: the inserts a queued record inserting `n` rows, each with a
/// revision checkpoint, is looked up among as the driver binds it.
fn places(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, mut entropy) = store(dir, &format!("places-{n}"))?;
    (|| {
        prepare(&store, &schema())?;
        let room = RunRoom {
            read: usize::MAX,
            written: usize::MAX,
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
                handed: None,
                declared: Vec::new(),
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
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    attached(&mut driver)?;
    Ok(remote::PLACES.swap(0, std::sync::atomic::Ordering::Relaxed))
}

/// Green where binding a record's revision checkpoints looks at each of its inserts a bounded
/// number of times, whatever their number.
fn placed(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (small, large) = (places(dir, n)?, places(dir, 10 * n)?);
    if small == 0 {
        return Err("the driver bound no checkpoint".to_owned());
    }
    println!(
        "bind: {n} inserts {small} looked at, {} inserts {large}",
        10 * n
    );
    let per = |looked: u64, inserts: usize| looked / u64::try_from(inserts).unwrap_or(u64::MAX);
    Ok(super::flat(
        "L2",
        "bind: a record's revision checkpoints among its inserts",
        "inserts looked at per insert",
        n as u64,
        per(small, n),
        per(large, 10 * n),
    ))
}

/// docs/spec/sync/auth/partitions.yaml, Session: a session whose reconcile has begun authenticates
/// in place (docs/spec/sync/auth/switch.yaml, Paused), its store then moved to another partition by
/// something other than its own negotiation, and an entry the application waits on scoped after
/// the move. The driver ends closed at the move, and asks for no page after it.
fn fenced(dir: &Path) -> Result<bool, String> {
    let (store, entropy) = store(dir, "fenced")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, _, _) = scoped(Arc::clone(&store), entropy, vec![listed()])?;
    let now = value::Time::ZERO;
    driver.input(
        now,
        Input::Call {
            call: 1,
            command: Command::Pull {
                local_progress: false,
            },
        },
    );
    let begun = adds(&driver.effects());
    driver.input(
        now,
        Input::Call {
            call: 3,
            command: Command::Authenticate { provider: None },
        },
    );
    driver.effects();
    store
        .identity()
        .write("user|other", None, None)
        .map_err(|error| error.to_string())?;
    let other = RemoteSubscription {
        pull_args: Value::Object(std::iter::once(("n".to_owned(), Value::Float64(1.0))).collect()),
        result_cache_key: "notes:list:1".into(),
        ..(*listed()).clone()
    };
    driver.input(
        now,
        Input::Call {
            call: 2,
            command: Command::Scope(RemoteScope {
                hold: vec![listed(), Arc::new(other)],
                leave: Vec::new(),
            }),
        },
    );
    let effects = driver.effects();
    let asked = adds(&effects);
    let ended = effects
        .iter()
        .any(|effect| matches!(effect, Effect::Ended(Ok(()))));
    let holds = begun > 0 && asked == 0 && ended;
    println!(
        "{}",
        super::gate(
            "P6",
            "fenced: a page asked after the store moved",
            "queries added",
            (1, 1),
            (as_i64(begun), as_i64(asked)),
            "none after the move, the driver ended closed",
            holds
        )
    );
    Ok(holds)
}

/// The queries the `ModifyQuerySet` frames among `effects` add, but the session's contract read.
fn adds(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { frame, .. } => serde_json::from_str::<serde_json::Value>(frame).ok(),
            _ => None,
        })
        .filter(|frame| frame["type"] == "ModifyQuerySet")
        .map(|frame| {
            frame["modifications"].as_array().map_or_default(|all| {
                all.iter()
                    .filter(|add| {
                        add["type"] == "Add" && add["args"][0]["request"]["kind"] != "contract"
                    })
                    .count()
            })
        })
        .sum()
}

fn as_i64(value: usize) -> i64 {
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

/// A group of the driver's gates, run against the gates' directory.
type Group = (&'static str, fn(&Path) -> Result<bool, String>);

/// Every group runs whatever an earlier one answered, so no group's rows go missing behind
/// another's red or early stop.
const GROUPS: [Group; 44] = [
    ("closed", closed),
    ("panicked", panicked),
    ("unaccepted", super::late::unaccepted_gate),
    ("unconfirmed", super::late::unconfirmed_gate),
    ("placed", placed),
    ("token", super::late::token_gate),
    ("refreshed", super::late::refreshed_gate),
    ("offline", super::late::offline_gate),
    ("refetched", super::late::refetched_gate),
    ("refollowed", super::reopened::paged::refollowed_gate),
    ("reset", super::late::reset_gate),
    ("held", held),
    ("dispatches", dispatches),
    ("begun", begun),
    ("fenced", fenced),
    ("reopened", super::reopened::run),
    ("lacked", super::lacked::run),
    ("rewatch", super::rewatch::run),
    ("rewatch handover", super::rewatch::handover_gate),
    ("rewatch taken", super::rewatch::taken_gate),
    ("rewatch deferral", super::rewatch::deferral_gate),
    ("rewatch settled", super::rewatch::settled_gate),
    ("stood", super::stood::run),
    ("launch", super::launch::run),
    ("refusal", super::refusal::run),
    ("commits", super::commits::run),
    ("remoteloss", super::remoteloss::run),
    ("woken", super::remoteloss::wakes),
    ("blind", super::blind::run),
    ("rekeyed", super::rekeyed::run),
    ("adopted", super::adopted::run),
    ("created", super::created::run),
    ("batches", super::batches::run),
    ("alone", super::alone::run),
    ("turns", super::turns::run),
    ("lagged", super::lagged::run),
    ("waited", super::waited::run),
    ("printed", super::printed::gate),
    ("stranded", super::stranded::run),
    ("downloaded", super::downloaded::run),
    ("authenticated", |dir| authenticated(dir, 100)),
    ("sharing", sharing),
    ("roomed", super::roomed::run),
    ("switched", super::switched::run),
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
