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
//! - `drain-fields`: the turn that settles one push while `n` other fields are held for records no
//!   push carries: it releases the fields the push resolved, whatever else is held.
//! - `pins`: the turn that connects while `n` records of another field, which no page follows,
//!   are pending, and one record of a field the device created, held at seq 0: it sends no pin
//!   call, whatever else the replica holds unresolved.
//! - `answers`: a retained query's result of `n` rows arriving and its reader taking it up, as the
//!   rows lane takes a page's watch answer: the allocations of the transition that holds it, and
//!   of the take-up that reads the page out of it, stay those of one row whatever `n` is.
//! - `scope`: a scope of `n` entries opening: the operations outstanding once its first page is
//!   asked for are one round trip, whatever the scope holds.
//! - `watch burst`: `n` held pages whose watches all answer twice in two transitions while no
//!   acknowledgement of the first has been answered: the allocations to take every page up and
//!   acknowledge it grow with the pages (at most 20x for 10x), the pages waiting on their
//!   acknowledgements being looked at again only when it is sent, never on every turn. The
//!   deployment answers each page again once its first acknowledgement moves the page's base,
//!   as Convex runs the watch again over the page record the acknowledgement changed.
//! - `ack` and `answer`: one watched page of `n` rows answering again with one row changed: its
//!   acknowledgement's frame is the same bytes whatever `n` is, and the turn that takes the
//!   answer up, writes the page and sends the acknowledgement, and the decoding of the answer
//!   within it, cost within 1.2x of what they did at `n` (docs/spec/sync/pages.yaml, Ack); an
//!   answer made against an older base is then never applied or acknowledged, and the page is
//!   read whole again (docs/spec/sync/pages.yaml, Base).
//! - `dispatch`: the turn that sends a push while `n` mutations with large arguments are queued,
//!   and while each queued mutation wrote a row of `d` bytes: the bytes allocated grow with what
//!   the call carries (Convex's argument bound cuts it), never with what else is queued, and not
//!   with the rows' size, which the call names only by id.
//! - `pending`: a pull answered with what remains pending while `n` pushed mutations are queued,
//!   each with its record unresolved: the entries the store's scans step onto and the allocations
//!   stay those of one pending mutation, whatever is pending.
//! - `authenticate`: `n` held pages that all change while the session authenticates in place
//!   (docs/spec/sync/auth/switch.yaml, Paused): none is taken up before the identity read answers;
//!   an identity that keeps the store's partition takes every one up, and one that moves it ends
//!   the driver closed with none taken up. A count, held at `n` and `10n`. A push sent before the
//!   authentication is not sent again by a connection opened during it: an identity that moves
//!   the store sends it never, one that keeps it sends it once; the socket dropping during it
//!   opens one socket again and leaves the authentication's read waiting, the session kept. A
//!   mutation of the host's asked for before the new provider's token is in goes only after
//!   that token's `Authenticate`.
//! - `headwait`: a record Head'ed in a field it does not write (`headwait.rs`): the device
//!   reads idle only once the Head's entry is placed in each field it follows, and opens no
//!   snapshot while a push is unanswered.
//! - `hosted`: `n` of the host's subscriptions to one deployment query of a few hundred rows, its
//!   result arriving once: the allocations, bytes allocated and peak bytes of the transition, and
//!   the bytes the driver keeps afterwards, stay those of one result whatever `n` is, and a
//!   subscriber joining late costs what an `Arc` costs, whatever the result holds.
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use remote::page::Watch;
use remote::sync::{
    FunctionResult, LogLinesMessage, ServerMessage, StateModification, StateVersion, SyncClient,
    Timestamp, UdfPath,
};
use remote::{
    Command, DeploymentUrl, Effect, Input, Operations, RemoteConfig, RemoteDriver, RemoteScope,
    RemoteSubscription,
};
use storage::{
    EmbeddedStore, Epoch, RemoteHeldPage, RemotePageReceipt, RemotePageWrite, RunEffects,
    RunFinish, RunPush, RunRoom, RunStart, RunWrite, StoreSchema, Value,
};
use value::Object;

use crate::fixture::device::{field_at, schema};
use crate::HEAP;

pub(super) fn store(
    dir: &Path,
    name: &str,
) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
    let path = dir.join(name);
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let store_path = path.join("store").to_string_lossy().into_owned();
    let inputs =
        crate::fixture::inputs::Inputs::open(&store_path).map_err(|error| error.to_string())?;
    let mut entropy = value::Entropy::new(inputs.entropy);
    let store = EmbeddedStore::open(&store_path, "", "", entropy.read(), value::Time::ZERO)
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
pub(super) fn prepare(
    store: &EmbeddedStore,
    schema: &StoreSchema,
) -> Result<(), storage::StorageError> {
    store.migration().prepare(schema)?;
    store.deployment().epoch_write(&Epoch::Before)
}

pub(super) fn open(
    store: Arc<EmbeddedStore>,
    entropy: value::Entropy,
    operations: Operations,
) -> Result<RemoteDriver, String> {
    let config = RemoteConfig::new(
        DeploymentUrl::parse("http://127.0.0.1:9").map_err(|error| error.to_string())?,
    );
    RemoteDriver::open(config, store, entropy, value::Time::ZERO, operations)
        .map_err(|error| error.to_string())
}

/// The socket the driver's last `Connect` named.
pub(super) fn connected(effects: &[Effect]) -> Option<u32> {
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
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Identity,
        },
    );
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
            pull_fn: "notes:list".to_owned(),
            pull_args: Value::Object(
                std::iter::once((
                    "n".to_owned(),
                    Value::Float64(f64::from(u32::try_from(at).unwrap_or(0))),
                ))
                .collect(),
            ),
            result_cache_key: format!("notes:list:{at}"),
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
                release: Vec::new(),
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
fn queue(
    store: &EmbeddedStore,
    mutation_id: &str,
    unresolved: Option<&str>,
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
        }),
    })?;
    let mut row = Object::new();
    row.insert("body", Value::String("x".to_owned()));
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

/// A store whose replica holds `n` followed fields, each under a capability past the seq the store
/// holds it at, with a record of the replica pending in it that no queued push carries; with
/// `push`, a mutation first, whose queued push the driver sends.
fn crowded(
    dir: &Path,
    name: &str,
    n: usize,
    push: bool,
) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
    let (store, entropy) = store(dir, name)?;
    (|| {
        prepare(&store, &schema())?;
        let writer = sequence::Writer::replica(&value::Hex::encode(&store.replica().id()?));
        store.fields().bind(writer)?;
        if push {
            queue(&store, "pushed", None)?;
        }
        for at in 0..n {
            let field = field_at(at);
            store.fields().create(&field)?;
            let next = store.fields().replica()?.next;
            store.fields().author(
                next,
                &format!("m{at}"),
                &[(field, Value::String("x".to_owned()))],
            )?;
            store.fields().hold(&field, 5, Some([1; 16]))?;
        }
        Ok::<_, storage::StorageError>(())
    })()
    .map_err(|error| error.to_string())?;
    Ok((store, entropy))
}

/// A driver whose socket is connected.
pub(super) fn linked(
    store: Arc<EmbeddedStore>,
    entropy: value::Entropy,
) -> Result<(RemoteDriver, u32), String> {
    scoped(store, entropy, Vec::new())
}

pub(super) fn listed() -> Arc<RemoteSubscription> {
    Arc::new(RemoteSubscription {
        pull_fn: "notes:list".to_owned(),
        pull_args: Value::Object(Object::new()),
        result_cache_key: "notes:list".to_owned(),
        cursor: None,
        end: None,
    })
}

/// docs/spec/sync/pages.yaml, `CatchUp`
pub(super) fn scoped(
    store: Arc<EmbeddedStore>,
    mut entropy: value::Entropy,
    hold: Vec<Arc<RemoteSubscription>>,
) -> Result<(RemoteDriver, u32), String> {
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
                    release: Vec::new(),
                }),
            },
        );
    }
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Identity,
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
    Ok((driver, socket))
}

/// The allocations of one frame that answers no push while `n` fields wait for a snapshot, each
/// with its record's push unanswered.
fn feeds(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, entropy) = crowded(dir, &format!("feeds-{n}"), n, false)?;
    let (mut driver, socket) = linked(store, entropy)?;
    let ping = || Input::Frame {
        socket,
        text: "{\"type\":\"Ping\"}",
    };
    driver.input(value::Time::ZERO, ping());
    driver.effects();
    let (usage, ()) = HEAP.measure(|| driver.input(value::Time::ZERO, ping()));
    Ok(usage.blocks)
}

/// The row a page holds as `holding`, which names one field of it.
pub(super) fn disclosing(holding: &storage::Holding) -> storage::AuthoritativeRow {
    let id = holding.member.server_document_id.clone();
    let mut row = Object::new();
    row.insert("_id", Value::String(id.clone()));
    row.insert("_creationTime", Value::Float64(1.0));
    storage::AuthoritativeRow {
        table: "notes".to_owned(),
        local_document_id: None,
        server_document_id: id,
        plain_hash: "h".to_owned(),
        row: Some(Value::Object(row)),
        logical_clock: Some(1.0),
        received_time: 1,
    }
}

/// The allocations of one frame that answers nothing while `n` fields hold a snapshot the
/// deployment refused under the capability they hold: each waits for a page to disclose another.
/// The store holds a page whose rows disclose the fields, which keeps them as it restores them;
/// the device did not create them, so each owes a snapshot rather than following from seq 0.
fn refused(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, entropy) = store(dir, &format!("refused-{n}"))?;
    (|| {
        prepare(&store, &schema())?;
        let writer = sequence::Writer::replica(&value::Hex::encode(&store.replica().id()?));
        store.fields().bind(writer)?;
        for at in 0..n {
            store.fields().hold(&field_at(at), 5, Some([1; 16]))?;
        }
        let page = RemoteHeldPage {
            subscription: "page:s".to_owned(),
            scope: listed().key(),
            function: "notes:list".to_owned(),
            args: Value::Object(Object::new()),
            position: String::new(),
            answered: false,
            cursor: None,
            last: None,
            era: 0,
            result_key: "notes:list".to_owned(),
            base: None,
            seam: None,
        };
        store
            .remote()
            .page()
            .attempt()
            .write("page:s", &"0".repeat(64))?;
        let holdings = (0..n)
            .map(|at| storage::Holding {
                member: storage::RemoteMember {
                    table: "notes".to_owned(),
                    server_document_id: super::store::convex_id(at),
                },
                fields: vec![String::from_utf8_lossy(field_at(at).name).into_owned()],
                lazy: Vec::new(),
                files: Vec::new(),
            })
            .collect::<Vec<_>>();
        store.remote().held().write(
            RemotePageWrite {
                subscription: "page:s".to_owned(),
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
            },
            &RemotePageReceipt {
                page_id: "0".repeat(64),
            },
            &page,
            &[],
        )?;
        Ok::<_, storage::StorageError>(())
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, socket) = scoped(store, entropy, vec![listed()])?;
    let ping = || Input::Frame {
        socket,
        text: "{\"type\":\"Ping\"}",
    };
    driver.input(value::Time::ZERO, ping());
    let mut refusals = 0;
    loop {
        let requests = opened(&driver.effects());
        if requests.is_empty() {
            break;
        }
        for (request, fields) in requests {
            refusals += fields;
            driver.input(
                value::Time::ZERO,
                Input::Frame {
                    socket,
                    text: &format!(
                        r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"Server Error","errorData":{{"code":"EMBEDDED_INVALID_ARGUMENT","refusal":"capabilityStale","message":"refused"}}}}"#
                    ),
                },
            );
        }
    }
    if refusals != n {
        return Err(format!("{refusals} snapshots were refused of {n}"));
    }
    driver.input(value::Time::ZERO, ping());
    driver.effects();
    let (usage, ()) = HEAP.measure(|| driver.input(value::Time::ZERO, ping()));
    Ok(usage.blocks)
}

/// The gate of snapshots the deployment refused: a frame beside the fields waiting on a page.
fn refusing(dir: &Path, n: usize) -> Result<bool, String> {
    let (small, large) = (refused(dir, n)?, refused(dir, 10 * n)?);
    Ok(report(
        "refused snapshots: a frame",
        "allocations",
        n,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 2x",
        large <= 2 * small.max(1),
    ))
}

/// The bytes allocated taking one inbound frame of `n` bytes from the buffer it arrived in to the
/// driver's answer: the host's decode of the frame and the driver's turn over it.
fn framed(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, entropy) = crowded(dir, &format!("frame-{n}"), 0, false)?;
    let (mut driver, socket) = linked(store, entropy)?;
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

/// The allocations of the turn that connects while `n` records of another field are pending,
/// which sends no pin for the field the device created at seq 0.
fn pins(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, mut entropy) = store(dir, &format!("pins-{n}"))?;
    (|| {
        prepare(&store, &schema())?;
        let writer = sequence::Writer::replica(&value::Hex::encode(&store.replica().id()?));
        store.fields().bind(writer)?;
        let other = field_at(0);
        store.fields().create(&other)?;
        for at in 0..n {
            let next = store.fields().replica()?.next;
            store.fields().author(
                next,
                &format!("m{at}"),
                &[(other, Value::String(format!("x{at}")))],
            )?;
        }
        let followed = field_at(1);
        store.fields().create(&followed)?;
        let next = store.fields().replica()?.next;
        store.fields().author(
            next,
            "followed",
            &[(followed, Value::String("x".to_owned()))],
        )?;
        store.fields().hold(&followed, 5, Some([1; 16]))?;
        Ok::<_, storage::StorageError>(())
    })()
    .map_err(|error| error.to_string())?;
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Identity,
        },
    );
    let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
    let (usage, ()) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Connected {
                socket,
                result: Ok(()),
            },
        );
    });
    // docs/spec/fields/pins.yaml, Disclosed
    if let Some((_, pins)) = requested(&driver.effects()) {
        return Err(format!(
            "the connecting turn sent a call of {pins} pins for a field held at seq 0"
        ));
    }
    Ok(usage.blocks)
}

/// Each snapshot open the driver put on the wire: its request id and the fields it names.
fn opened(effects: &[Effect]) -> Vec<(u64, usize)> {
    effects
        .iter()
        .filter_map(|effect| {
            let Effect::Send { frame, .. } = effect else {
                return None;
            };
            let frame: serde_json::Value = serde_json::from_str(frame).ok()?;
            let request = &frame["args"][0]["request"];
            if frame["type"] != "Mutation" || request["kind"] != "open" {
                return None;
            }
            Some((
                frame["requestId"].as_u64()?,
                request["fields"].as_array()?.len(),
            ))
        })
        .collect()
}

/// The id of the mutation the driver last put on the wire and the pins it carries.
fn requested(effects: &[Effect]) -> Option<(u64, usize)> {
    effects.iter().rev().find_map(|effect| {
        let Effect::Send { frame, .. } = effect else {
            return None;
        };
        let frame: serde_json::Value = serde_json::from_str(frame).ok()?;
        if frame["type"] != "Mutation" {
            return None;
        }
        let pins = frame["args"][0]["request"]["pins"].as_array()?.len();
        Some((frame["requestId"].as_u64()?, pins))
    })
}

fn response(request: u64, answers: &str, pins: usize) -> String {
    let pinned = vec!["null"; pins].join(",");
    format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{answers}],"pinned":[{pinned}]}}}}"#
    )
}

const NONE: &str = r#"{"outcome":"none","readyThrough":0,"rows":[],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#;

/// The allocations of the turn that settles one push while `n` fields are held for records no
/// push carries: the fields it resolved are none of them.
fn settled(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, entropy) = crowded(dir, &format!("drain-{n}"), n, true)?;
    let (mut driver, socket) = linked(store, entropy)?;
    let (request, pins) =
        requested(&driver.effects()).ok_or("the driver sent no push for its mutation")?;
    driver.input(
        value::Time::ZERO,
        Input::Frame {
            socket,
            text: &response(request, "", pins),
        },
    );
    let (request, pins) = requested(&driver.effects()).ok_or("the driver did not send it again")?;
    if pins != 0 {
        return Err(format!("the second push carried {pins} pins"));
    }
    let (usage, ()) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket,
                text: &response(request, NONE, 0),
            },
        );
    });
    let accepted = driver
        .effects()
        .iter()
        .any(|effect| matches!(effect, Effect::Tick(tick) if tick.push_accepted == 1));
    if !accepted {
        return Err("the push did not settle".to_owned());
    }
    Ok(usage.blocks)
}

/// The bytes allocated by the turn that settles one push whose answer is a rejection carrying
/// `data` bytes of `ConvexError` data.
fn rejecting(dir: &Path, data: usize) -> Result<u64, String> {
    let (store, entropy) = crowded(dir, &format!("reject-{data}"), 1, true)?;
    let (mut driver, socket) = linked(store, entropy)?;
    let (request, pins) =
        requested(&driver.effects()).ok_or("the driver sent no push for its mutation")?;
    driver.input(
        value::Time::ZERO,
        Input::Frame {
            socket,
            text: &response(request, "", pins),
        },
    );
    let (request, _) = requested(&driver.effects()).ok_or("the driver did not send it again")?;
    let text = response(request, &refusal(data), 0);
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

fn refusal(data: usize) -> String {
    format!(
        r#"{{"outcome":"rejected","readyThrough":0,"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"no","data":"{}"}}}}"#,
        "x".repeat(data)
    )
}

/// The allocations per carried record of the turn that connects while `n` pushed mutations are
/// queued, every later one naming the row the first inserts: the call carries all
/// (docs/spec/storage/ids.md, Behind).
fn dispatched(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, mut entropy) = store(dir, &format!("dispatch-{n}"))?;
    (|| {
        prepare(&store, &schema())?;
        let writer = sequence::Writer::replica(&value::Hex::encode(&store.replica().id()?));
        store.fields().bind(writer)?;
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
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Identity,
        },
    );
    let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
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
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Identity,
        },
    );
    let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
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

/// The bytes allocated by the turn that connects while `n` pushed mutations are queued, each with
/// arguments of `args` bytes and inserting its own row with a plain field of `row` bytes, every
/// one sendable.
fn carried(dir: &Path, n: usize, args: usize, row: usize) -> Result<u64, String> {
    let (store, mut entropy) = store(dir, &format!("carried-{n}-{args}-{row}"))?;
    (|| {
        prepare(&store, &schema())?;
        let writer = sequence::Writer::replica(&value::Hex::encode(&store.replica().id()?));
        store.fields().bind(writer)?;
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
                }),
            })?;
            let mut fields = Object::new();
            fields.insert("body", Value::String("b".to_owned()));
            fields.insert("plain", Value::String("p".repeat(row)));
            store.run().write(
                &RunWrite::Insert {
                    table: "notes".to_owned(),
                    id: crate::fixture::minted("notes", at),
                    root: true,
                },
                RunRoom {
                    read: usize::MAX,
                    written: usize::MAX,
                },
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
    .map_err(|error| error.to_string())?;
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Identity,
        },
    );
    let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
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
    println!(
        "driver: dispatch of {n} queued ({args} B arguments, {row} B row): {records} carried, {} B allocated, {} allocations",
        usage.allocated, usage.blocks
    );
    Ok(usage.allocated)
}

/// The entries stepped onto and the allocations of a pull answered with what remains pending,
/// while `n` pushed mutations are queued, each with the record its commit authors, every later one
/// naming the row the first inserts.
fn pending(dir: &Path, n: usize) -> Result<(u64, u64), String> {
    let (store, mut entropy) = store(dir, &format!("pending-{n}"))?;
    (|| {
        prepare(&store, &schema())?;
        let writer = sequence::Writer::replica(&value::Hex::encode(&store.replica().id()?));
        store.fields().bind(writer)?;
        let unsettled = crate::fixture::minted("notes", 0);
        for at in 0..n {
            let mutation = format!("q{at}");
            store.fields().create(&field_at(at))?;
            queue(&store, &mutation, (at > 0).then_some(unsettled.as_str()))?;
        }
        Ok::<_, storage::StorageError>(())
    })()
    .map_err(|error| error.to_string())?;
    let mut driver = open(
        Arc::clone(&store),
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Identity,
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

/// The allocations of the turn that settles one push whose answer carries `n` rows this device
/// holds no row of.
fn answered(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, entropy) = crowded(dir, &format!("settle-{n}"), 0, true)?;
    let (mut driver, socket) = linked(store, entropy)?;
    let (request, pins) =
        requested(&driver.effects()).ok_or("the driver sent no push for its mutation")?;
    let rows = (0..n)
        .map(|at| {
            format!(
                r#"{{"op":"put","table":"notes","rowId":"k{at}","fields":{{"body":"x"}},"plainHash":"h{at}"}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let answer = format!(
        r#"{{"outcome":"none","readyThrough":0,"rows":[{rows}],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
    );
    let text = response(request, &answer, pins);
    let (usage, ()) = HEAP.measure(|| {
        driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket,
                text: &text,
            },
        );
    });
    let accepted = driver
        .effects()
        .iter()
        .any(|effect| matches!(effect, Effect::Tick(tick) if tick.push_accepted == 1));
    if !accepted {
        return Err("the push did not settle".to_owned());
    }
    Ok(usage.blocks)
}

/// A hold's result: `held` answered, and a null for each pin it carried.
pub(super) fn holding(held: &str, request: &serde_json::Value) -> String {
    let pins = request["pins"].as_array().map_or(0, Vec::len);
    format!(
        r#"{{"held":[{held}],"pinned":[{}]}}"#,
        vec!["null"; pins].join(",")
    )
}

/// A sync timestamp as the endpoint spells it: its eight little-endian bytes in base64.
pub(super) fn timestamp(ts: u64) -> String {
    base64(&ts.to_le_bytes())
}

/// A page's packed hashes (docs/spec/sync/pages.yaml, Lean), each label zero-padded to 32 bytes.
pub(super) fn hashes<S: AsRef<str>>(labels: impl IntoIterator<Item = S>) -> String {
    let mut packed = Vec::new();
    for label in labels {
        let mut hash = [0_u8; 32];
        for (to, from) in hash.iter_mut().zip(label.as_ref().bytes()) {
            *to = from;
        }
        packed.extend_from_slice(&hash);
    }
    format!(r#"{{"$bytes":"{}"}}"#, base64(&packed))
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Whether the page answer `answer` packs `hex` among its changes' plain or member hashes; an
/// ack that took up no body names none.
fn carries(answer: &str, hex: &str) -> bool {
    if hex.is_empty() {
        return true;
    }
    let Ok(answer) = serde_json::from_str::<serde_json::Value>(&answer.replace(BASE, "0")) else {
        return false;
    };
    ["plain", "hash"].iter().any(|name| {
        let text = answer[name]["$bytes"].as_str().unwrap_or("");
        let mut bytes = Vec::new();
        let mut word = 0_u32;
        let mut bits = 0;
        for digit in text.bytes().filter(|&digit| digit != b'=') {
            let Some(at) = DIGITS.iter().position(|&known| known == digit) else {
                return false;
            };
            word = word << 6 | u32::try_from(at).unwrap_or(0);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                bytes.push(u8::try_from(word >> bits & 0xff).unwrap_or(0));
            }
        }
        bytes
            .as_chunks::<32>()
            .0
            .iter()
            .any(|hash| value::Hex::encode(hash) == hex)
    })
}

/// `bytes` in base64, as Convex's JSON spells bytes (`{"$bytes": ...}`) and timestamps.
pub(super) fn base64(bytes: &[u8]) -> String {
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

/// A deployment for the rows lane: it answers the driver's frames as the sync endpoint does, one
/// page of one row per scope entry, and later updates every page it watches in one transition.
pub(super) struct Deployment {
    driver: RemoteDriver,
    /// The driver's store, read beside it.
    pub(super) store: Arc<EmbeddedStore>,
    socket: u32,
    pub(super) version: (u32, u64),
    pub(super) watching: Vec<(u64, String)>,
    /// Each watched page's base, which an `ack` made against it moves on by one.
    bases: BTreeMap<String, i64>,
    /// Each watched page's last answer, as a watch's answer before its base is filled in
    /// (`BASE`): what Convex runs the watch again to after an `ack` changes the page's record.
    latest: BTreeMap<String, (u64, String)>,
    /// The session's `embedded:pull identity` read, once it asks.
    identity: Option<u64>,
    pub(super) acks: usize,
    /// The re-runs the driver asked for.
    pub(super) reruns: usize,
    /// Whether a re-run is answered with its page whole, as an open's is.
    pub(super) rerunning: bool,
    /// The entries (by `n`) whose open answers `pieces` more pages after the first, as a split
    /// does, each page `10000` past the one before it.
    pub(super) pieced: std::ops::Range<usize>,
    pub(super) pieces: usize,
    /// Added to every page an open answers, so a page opened again takes no earlier page's id.
    pub(super) offset: usize,
    /// The re-runs answered before one goes unanswered, if any.
    pub(super) stall: Option<usize>,
    /// A page whose next re-run the hold refuses.
    pub(super) withhold: Option<String>,
    /// The pages whose re-run was answered, in order.
    pub(super) answered: Vec<String>,
    /// The re-runs' queries already answered, which a socket opened again asks once more.
    reasked: std::collections::BTreeSet<u64>,
    /// The bytes of the last acknowledgement's frame.
    acked: usize,
    /// Each detection's query, answered that its opens read otherwise once their hold answers:
    /// an open's pages land with its read and are watched only once its detection answers so
    /// (docs/spec/sync/pages.yaml, Detected).
    pub(super) detections: Vec<(u64, u64)>,
    /// Whether a hold's answer has every detection answer that its opens read otherwise.
    pub(super) fires: bool,
    pub(super) added: usize,
    pub(super) blocks: u64,
    pub(super) allocated: u64,
}

impl Deployment {
    /// A deployment answering `driver`, whose socket `socket` it has yet to connect.
    pub(super) fn new(driver: RemoteDriver, store: Arc<EmbeddedStore>, socket: u32) -> Self {
        Self {
            driver,
            store,
            socket,
            version: (0, 0),
            watching: Vec::new(),
            bases: BTreeMap::new(),
            latest: BTreeMap::new(),
            identity: None,
            acks: 0,
            reruns: 0,
            rerunning: false,
            pieced: 0..0,
            pieces: 0,
            offset: 0,
            stall: None,
            withhold: None,
            answered: Vec::new(),
            reasked: std::collections::BTreeSet::new(),
            acked: 0,
            detections: Vec::new(),
            fires: true,
            added: 0,
            blocks: 0,
            allocated: 0,
        }
    }

    /// `input` given to the driver, its allocations counted as a frame's are.
    pub(super) fn input(&mut self, input: Input<'_>) {
        let (usage, ()) = HEAP.measure(|| self.driver.input(value::Time::ZERO, input));
        self.blocks += usage.blocks;
        self.allocated += usage.allocated;
    }

    fn feed(&mut self, text: &str) {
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

    /// `answer`, a watch's answer of the page `query` watches, made against the page's base.
    fn based(&mut self, query: u64, answer: &str) -> String {
        let Some((_, id)) = self.watching.iter().find(|(watch, _)| *watch == query) else {
            return answer.to_owned();
        };
        if !answer.contains(BASE) {
            return answer.to_owned();
        }
        self.latest.insert(id.clone(), (query, answer.to_owned()));
        let base = self.bases.get(id).copied().unwrap_or(0);
        answer.replace(BASE, &base.to_string())
    }

    pub(super) fn transition(&mut self, query_set: u32, updates: &[(u64, String)]) {
        let (set, ts) = self.version;
        let modifications = updates
            .iter()
            .map(|(query, value)| {
                let value = self.based(*query, value);
                format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{query_set},"identity":0,"ts":"{}"}},"modifications":[{modifications}]}}"#,
            timestamp(ts),
            timestamp(ts + 1)
        );
        self.version = (query_set, ts + 1);
        self.feed(&text);
    }

    /// An open's page, which names its member, or a watch's answer for `page_id`, which names
    /// only what changed; either carries its result, the one row, whole.
    pub(super) fn page(page_id: Option<&str>, at: usize, hash: &str, body: &str) -> String {
        let named = page_id.map_or_else(
            || format!(r#""base":0,"members":[{{"table":"notes","rowId":"r{at}"}}],"#),
            |id| format!(r#""pageId":"{id}","removed":[],"base":{BASE},"#),
        );
        format!(
            r#"{{{named}"changes":[{{"table":"notes","rowId":"r{at}","fields":{{"body":"{body}"}}}}],"plain":{},"files":[],"result":{{"page":[null],"isDone":true,"continueCursor":"c"}},"resultRows":[{{"path":"/page/0","table":"notes","rowId":"r{at}"}}],"resultFields":[],"resultHash":"{hash}{at}"}}"#,
            hashes([hash])
        )
    }

    /// The socket lost and opened again, as the deployment's queries start over on it.
    pub(super) fn reconnect(&mut self) -> Result<(), String> {
        self.driver.input(
            value::Time::ZERO,
            Input::Closed {
                socket: self.socket,
                reason: "lost".to_owned(),
            },
        );
        if let Some(now) = self
            .driver
            .wake()
            .and_then(|wake| value::Time::decode(wake.at, wake.at))
        {
            self.driver.due(now);
        }
        self.socket =
            connected(&self.driver.effects()).ok_or("the driver did not connect again")?;
        self.version = (0, 0);
        self.watching.clear();
        self.latest.clear();
        self.input(Input::Connected {
            socket: self.socket,
            result: Ok(()),
        });
        self.drain()
    }

    pub(super) fn drain(&mut self) -> Result<(), String> {
        loop {
            let effects = self.driver.effects();
            let frames = effects
                .into_iter()
                .filter_map(|effect| match effect {
                    Effect::Send { frame, .. } => Some(frame),
                    _ => None,
                })
                .collect::<Vec<_>>();
            if frames.is_empty() {
                return Ok(());
            }
            for frame in frames {
                let frame: serde_json::Value =
                    serde_json::from_str(&frame).map_err(|e| e.to_string())?;
                self.added += frame["modifications"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|add| {
                        add["type"] == "Add" && add["args"][0]["request"]["kind"] != "identity"
                    })
                    .count();
                self.answer(&frame);
            }
        }
    }

    /// The pages an open answers and the group that registers them: the entry's first page and
    /// the pieces its split left.
    fn group(&self, open: &serde_json::Value, hash: &str) -> (String, String) {
        let at = open["args"]["n"].as_u64().unwrap_or(0);
        let at = usize::try_from(at).unwrap_or(0);
        let count = if self.pieced.contains(&at) {
            self.pieces
        } else {
            0
        };
        let ats = (0..=count)
            .map(|piece| at + 10_000 * piece + self.offset)
            .collect::<Vec<_>>();
        (
            ats.iter()
                .map(|at| Self::page(None, *at, hash, "x"))
                .collect::<Vec<_>>()
                .join(","),
            format!(
                r#"{{"pages":[{}]}}"#,
                ats.iter()
                    .map(|at| format!(r#"{{"at":{at}}}"#))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        )
    }

    /// The registration a hold answers: each page named, one a refusal when `withhold` names it.
    fn hold(&mut self, request: &serde_json::Value) -> String {
        let held = request["registration"]["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|group| group["pages"].as_array().into_iter().flatten())
            .map(|page| {
                let at = page["at"].as_u64().unwrap_or(0);
                let id = format!("pg{at}");
                self.answered.push(id.clone());
                if self.withhold.as_deref() == Some(id.as_str()) {
                    self.withhold = None;
                    return format!(
                        r#"{{"pageId":"{id}","refused":"gone","code":"EMBEDDED_INVALID_ARGUMENT"}}"#
                    );
                }
                format!(r#"{{"pageId":"{id}"}}"#)
            })
            .collect::<Vec<_>>();
        holding(&held.join(","), request)
    }

    /// An open's answer: each entry's pages under `hash`, one group an entry.
    fn opened(&self, request: &serde_json::Value, hash: &str) -> String {
        let (pages, groups): (Vec<_>, Vec<_>) = request["opens"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|open| self.group(open, hash))
            .unzip();
        format!(
            r#"{{"pages":[{}],"registration":{{"groups":[{}]}},"detections":[{}]}}"#,
            pages.join(","),
            groups.join(","),
            vec![format!(r#""{hash}""#); groups.len()].join(",")
        )
    }

    /// A re-run counted, and its page whole when re-runs are answered.
    fn rerun(&mut self, request: &serde_json::Value) -> Option<String> {
        self.reruns += 1;
        if !self.rerunning {
            return None;
        }
        if let Some(left) = &mut self.stall {
            if *left == 0 {
                return None;
            }
            *left -= 1;
        }
        let id = request["pageId"].as_str().unwrap_or("");
        let at = id.trim_start_matches("pg").parse::<usize>().unwrap_or(0);
        Some(format!(
            r#"{{"pages":[{}],"registration":{{"groups":[{{"pages":[{{"at":{at}}}]}}]}}}}"#,
            Self::page(None, at, "h", "x")
        ))
    }

    fn answer(&mut self, frame: &serde_json::Value) {
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = u32::try_from(frame["newVersion"].as_u64().unwrap_or(0)).unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    if add["type"] != "Add" {
                        continue;
                    }
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    let request = &add["args"][0]["request"];
                    match request["kind"].as_str() {
                        Some("open") => {
                            if request["token"].is_string() {
                                self.detections.push((
                                    query,
                                    request["opens"][0]["args"]["n"].as_u64().unwrap_or(0),
                                ));
                            }
                            updates.push((query, self.opened(request, "h")));
                        }
                        Some("detect") => {
                            updates.push((query, r#"{"detected":false}"#.to_owned()));
                            self.detections
                                .push((query, request["open"]["args"]["n"].as_u64().unwrap_or(0)));
                        }
                        Some("watch") => {
                            let id = request["pageId"].as_str().unwrap_or("").to_owned();
                            self.watching.push((query, id));
                        }
                        Some("identity") => self.identity = Some(query),
                        Some("rerun") => {
                            if self.reasked.contains(&query) {
                                continue;
                            }
                            if let Some(answer) = self.rerun(request) {
                                self.reasked.insert(query);
                                updates.push((query, answer));
                            }
                        }
                        _ => {}
                    }
                }
                self.transition(new, &updates);
            }
            Some("Mutation") => {
                let mut again = Vec::new();
                let request = &frame["args"][0]["request"];
                let id = frame["requestId"].as_u64().unwrap_or(0);
                let result = match request["kind"].as_str() {
                    Some("hold") if self.fires => {
                        for (query, _) in std::mem::take(&mut self.detections) {
                            again.push((query, r#"{"detected":true}"#.to_owned()));
                        }
                        self.hold(request)
                    }
                    Some("hold") => self.hold(request),
                    Some("close") => {
                        let closed = request["pageIds"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|page| format!(r#"{{"pageId":{page},"closed":true}}"#))
                            .collect::<Vec<_>>();
                        format!(r#"{{"pages":[{}]}}"#, closed.join(","))
                    }
                    Some("ack") => {
                        let pages = request["pages"].as_array().map_or(&[][..], Vec::as_slice);
                        self.acks += pages.len();
                        self.acked = frame.to_string().len();
                        for page in pages {
                            let id = page["pageId"].as_str().unwrap_or("").to_owned();
                            let hash = page["changed"][0]["hash"].as_str().unwrap_or("");
                            let base = self.bases.entry(id.clone()).or_default();
                            if Some(*base) == page["base"].as_i64() {
                                *base += 1;
                                // The watch runs again over the moved base; an answer the ack did
                                // not take up goes again, made against it.
                                if let Some(answer) = self
                                    .latest
                                    .get(&id)
                                    .filter(|(_, answer)| !carries(answer, hash))
                                {
                                    again.push(answer.clone());
                                }
                            }
                        }
                        format!(r#"{{"acknowledged":{}}}"#, pages.len())
                    }
                    _ => "{}".to_owned(),
                };
                let text = format!(
                    r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{result}}}"#
                );
                self.feed(&text);
                if !again.is_empty() {
                    self.transition(self.version.0, &again);
                }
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
    if deployment.acks < n {
        return Err(format!(
            "{} of {n} changed pages were acknowledged",
            deployment.acks
        ));
    }
    Ok(deployment.blocks)
}

/// What one watched page of `n` rows costs when its watch answers again with one row changed.
struct Acked {
    /// The bytes of the acknowledgement the answer sends.
    frame: usize,
    /// The bytes of the answer's value as the subscription carries it.
    wire: usize,
    /// The driver's allocations and bytes allocated over the turns that take the answer up and
    /// send its acknowledgement.
    turn: (u64, u64),
    /// Of those, decoding the transition that carries the answer and the answer itself.
    decode: (u64, u64),
    /// The bytes the store's files grew by over those turns.
    written: u64,
}

/// A watch's answer for page `id` as the deployment makes it: the first `changed` rows carried
/// with bodies `hash`, the merge manifest of each of the first `merged` rows (every row is
/// collaborative: its `body` a text, held at seq 0), and the page's result, a list of its `n` rows
/// each spliced in whole: the part whole while `whole`, else none, as when the part the device
/// last acknowledged stands.
fn watch_answer(
    id: &str,
    n: usize,
    (changed, merged): (usize, usize),
    hash: &str,
    whole: bool,
) -> String {
    let puts = (0..changed)
        .map(|at| {
            let merge = if at < merged {
                format!(r#","merge":[{{"field":"body","ref":"notes-r{at}-body","seq":0}}]"#)
            } else {
                String::new()
            };
            format!(r#"{{"table":"notes","rowId":"r{at}","fields":{{"title":"{hash}"}}{merge}}}"#)
        })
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
            r#","result":{{"page":[{skeleton}],"isDone":true,"continueCursor":"c"}},"resultRows":[{rows}],"resultFields":[],"resultHash":"{digest}""#
        )
    } else {
        String::new()
    };
    format!(
        r#"{{"pageId":"{id}","removed":[],"base":{BASE},"changes":[{puts}],"plain":{},"hash":{},"files":[]{part}}}"#,
        hashes((0..changed).map(|at| format!("{hash}{at}"))),
        hashes((0..changed).map(|at| format!("m{hash}{at}"))),
    )
}

/// Where a watch's answer names the base it was made against, which the deployment fills in as
/// it sends the answer.
pub(super) const BASE: &str = "@base";

fn acked(dir: &Path, n: usize) -> Result<Acked, String> {
    let name = format!("acks-{n}");
    let path = dir.join(&name).join("store").to_string_lossy().into_owned();
    let mut deployment = watching(dir, &name, 1, None)?;
    let (query, id) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let query_set = deployment.version.0;
    deployment.transition(
        query_set,
        &[(query, watch_answer(&id, n, (n, n), "g", true))],
    );
    deployment.drain()?;
    let whole = deployment.acks;
    deployment.blocks = 0;
    deployment.allocated = 0;
    let template = watch_answer(&id, n, (1, 1), "k", false);
    let changed = template.replace(
        BASE,
        &deployment.bases.get(&id).copied().unwrap_or(0).to_string(),
    );
    let probe = format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":0,"identity":0,"ts":"{at}"}},"endVersion":{{"querySet":0,"identity":0,"ts":"{at}"}},"modifications":[{{"type":"QueryUpdated","queryId":{query},"value":{changed},"logLines":[]}}]}}"#,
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
                StateModification::QueryUpdated { value, .. } => Watch::decode(value).is_ok(),
                _ => false,
            })
    });
    if !read {
        return Err("the changed answer does not decode".to_owned());
    }
    let before = super::store::files(&path);
    deployment.transition(query_set, &[(query, template)]);
    deployment.drain()?;
    let written = super::store::files(&path).saturating_sub(before);
    if whole != 1 || deployment.acks != 2 {
        return Err(format!(
            "{} of 2 changed answers were acknowledged",
            deployment.acks
        ));
    }
    // The answer named one row's manifest: the page still discloses every row's field, in the
    // store's record of its rows that a reopened store rebuilds from.
    let mut disclosed = 0;
    for page in deployment
        .store
        .remote()
        .held()
        .list()
        .map_err(|error| error.to_string())?
    {
        disclosed += deployment
            .store
            .remote()
            .held()
            .disclosed(&page.subscription)
            .map_err(|error| error.to_string())?
            .len();
    }
    if disclosed != n {
        return Err(format!(
            "after one row's answer the page discloses {disclosed} of {n} rows' fields"
        ));
    }
    let turn = (deployment.blocks, deployment.allocated);
    // An answer made against the base the deployment held before the last `ack`, as after a store
    // that closed before its `ack` went, is never applied: the page is read whole again.
    let stale = watch_answer(&id, n, (1, 1), "s", false).replace(BASE, "1");
    deployment.transition(query_set, &[(query, stale)]);
    deployment.drain()?;
    if deployment.acks != 2 || deployment.reruns != 1 {
        return Err(format!(
            "an answer against another base was acknowledged {} times and read again {} times",
            deployment.acks - 2,
            deployment.reruns
        ));
    }
    Ok(Acked {
        frame: deployment.acked,
        wire: changed.len(),
        turn,
        decode: (decoded.blocks, decoded.allocated),
        written,
    })
}

/// The changed pages taken up while `n` held pages all change during an in-place authentication:
/// before the identity read answers, after an answer that keeps the store's partition, and after
/// one that moves it, which must end the driver closed.
fn authenticate(dir: &Path, n: usize) -> Result<(usize, usize, usize), String> {
    let mut taken = [0; 3];
    for (moves, key) in [(false, ""), (true, "user|moved")] {
        let name = format!("authenticate-{n}-{moves}");
        let mut deployment = watching(dir, &name, n, Some("unauthenticated"))?;
        deployment.driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 3,
                command: Command::Authenticate { provider: None },
            },
        );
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
        taken[0] += deployment.acks;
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
                .filter(|effect| matches!(effect, Effect::Send { frame, .. } if frame.contains("\"ack\"")))
                .count();
        } else {
            deployment.drain()?;
            taken[1] += deployment.acks;
        }
    }
    Ok((taken[0], taken[1], taken[2]))
}

/// The mutation frames among `effects`.
fn mutations(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Send { frame, .. } if frame.contains(r#""type":"Mutation""#)))
        .count()
}

/// The push frames a driver sends while it authenticates in place with a push unanswered, its
/// socket dropping and opening again during the pause, and then once the identity read answers,
/// keeping the store's partition or, with `moves`, moving it; and the sockets it opened meanwhile.
/// The authentication's own read carries the session through the drop: it neither ends nor
/// answers before the deployment does, as the kernel's session goes on only while it waits.
fn resent(dir: &Path, moves: bool) -> Result<(usize, usize, usize), String> {
    let (store, entropy) = store(dir, &format!("resent-{moves}"))?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None)?;
        let writer = sequence::Writer::replica(&value::Hex::encode(&store.replica().id()?));
        store.fields().bind(writer)?;
        queue(&store, "pushed", None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, socket) = linked(store, entropy)?;
    if mutations(&driver.effects()) == 0 {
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
    let (key, named) = if moves {
        ("user|moved", r#"{"tokenIdentifier":"moved"}"#)
    } else {
        ("", "null")
    };
    let text = format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":0,"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{version},"identity":0,"ts":"{}"}},"modifications":[{{"type":"QueryUpdated","queryId":{query},"value":{{"contractId":"{}","identityKey":"{key}","identity":{named},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}},"logLines":[]}}]}}"#,
        timestamp(0),
        timestamp(1),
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
    Ok((paused, mutations(&effects), connects))
}

/// The identity read's query in the last query set among `effects` that adds it, and that set's
/// version.
fn identity_read(effects: &[Effect]) -> Option<(u64, u64)> {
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
        store.identity().write("unauthenticated", None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, _) = linked(store, entropy)?;
    driver.effects();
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

/// A driver whose scope holds `n` pages, every one watched, its store standing in `partition`
/// when one is named.
pub(super) fn watching(
    dir: &Path,
    name: &str,
    n: usize,
    partition: Option<&str>,
) -> Result<Deployment, String> {
    split(dir, name, n, partition, 0..0, 0)
}

/// `watching`, the entries in `split` each holding `extra` more pages after the first.
pub(super) fn split(
    dir: &Path,
    name: &str,
    n: usize,
    partition: Option<&str>,
    split: std::ops::Range<usize>,
    extra: usize,
) -> Result<Deployment, String> {
    let mut deployment = entries(dir, name, n, partition)?;
    let pages = n + extra * split.clone().filter(|at| *at < n).count();
    deployment.pieced = split;
    deployment.pieces = extra;
    deployment.drain()?;
    if deployment.watching.len() != pages {
        return Err(format!(
            "{} of {pages} pages are watched",
            deployment.watching.len()
        ));
    }
    deployment.acks = 0;
    deployment.blocks = 0;
    deployment.allocated = 0;
    Ok(deployment)
}

fn entries(
    dir: &Path,
    name: &str,
    n: usize,
    partition: Option<&str>,
) -> Result<Deployment, String> {
    let (store, mut entropy) = store(dir, name)?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    if let Some(partition) = partition {
        store
            .identity()
            .write(partition, None)
            .map_err(|error| error.to_string())?;
    }
    let reader = Arc::clone(&store);
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let hold = (0..n)
        .map(|at| RemoteSubscription {
            pull_fn: "notes:list".to_owned(),
            pull_args: Value::Object(
                std::iter::once((
                    "n".to_owned(),
                    Value::Float64(f64::from(u32::try_from(at).unwrap_or(0))),
                ))
                .collect(),
            ),
            result_cache_key: format!("notes:list:{at}"),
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
                release: Vec::new(),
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

/// docs/spec/sync/pages.yaml, Detected: bytes allocated taking up a standing answer, then a change.
fn detected(dir: &Path, n: usize) -> Result<(usize, u64, u64), String> {
    let mut deployment = entries(dir, &format!("detected-{n}"), n, None)?;
    deployment.fires = false;
    deployment.drain()?;
    let detections = std::mem::take(&mut deployment.detections);
    if !deployment.watching.is_empty() || detections.len() != n {
        return Err(format!(
            "{} pages watched under {} detections of {n} entries before any answered a change",
            deployment.watching.len(),
            detections.len()
        ));
    }
    let stood = detections
        .iter()
        .map(|(query, _)| (*query, r#"{"detected":false}"#.to_owned()))
        .collect::<Vec<_>>();
    deployment.allocated = 0;
    deployment.transition(deployment.version.0, &stood);
    deployment.drain()?;
    let standing = deployment.allocated;
    if !deployment.watching.is_empty() {
        return Err("a detection that read alike watched its pages".to_owned());
    }
    let touched = as_u64(n / 2);
    let changed = detections
        .iter()
        .filter(|(_, at)| *at == touched)
        .map(|(query, _)| (*query, r#"{"detected":true}"#.to_owned()))
        .collect::<Vec<_>>();
    deployment.allocated = 0;
    deployment.transition(deployment.version.0, &changed);
    deployment.drain()?;
    if deployment.watching.len() != 1 {
        return Err(format!(
            "{} of {n} pages watched once one entry's detection answered a change",
            deployment.watching.len()
        ));
    }
    Ok((detections.len(), standing, deployment.allocated))
}

fn detections(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (count, stood, fired) = detected(dir, n)?;
    let (count_m, stood_m, fired_m) = detected(dir, 10 * n)?;
    println!(
        "driver: detections of {n} entries: {count}, their standing answer {stood} B, a change to one entry {fired} B; of {}: {count_m}, {stood_m} B, {fired_m} B",
        10 * n
    );
    let mut held = report(
        "detection: a standing answer of an open's detection",
        "bytes allocated a detection",
        n,
        as_i64(usize::try_from(stood).unwrap_or(usize::MAX) / count.max(1)),
        as_i64(usize::try_from(stood_m).unwrap_or(usize::MAX) / count_m.max(1)),
        "<= 2x",
        stood_m / as_u64(count_m.max(1)) <= 2 * (stood / as_u64(count.max(1))).max(1),
    );
    held &= report(
        "detection: a change to one entry, over entries held",
        "bytes allocated a change",
        n,
        as_i64(usize::try_from(fired).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(fired_m).unwrap_or(usize::MAX)),
        "<= 2x",
        fired_m <= 2 * fired.max(1),
    );
    Ok(held)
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
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 1,
                command: Command::Identity,
            },
        );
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
pub(super) fn report(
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
    let (small, large) = (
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
    let (small, large) = (
        carried(dir, 10, 16, ROW_BYTES)?,
        carried(dir, 10, 16, 10 * ROW_BYTES)?,
    );
    held &= report(
        "dispatch: a row's size",
        "bytes allocated",
        ROW_BYTES,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 2x",
        large <= 2 * small.max(1),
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

/// The gates of followed fields: a frame, a settled push and a pin rise, each beside what the
/// replica holds otherwise.
fn followed(dir: &Path, n: usize) -> Result<bool, String> {
    let mut held = true;
    let (small, large) = (feeds(dir, n)?, feeds(dir, 10 * n)?);
    held &= report(
        "feeds: a frame",
        "allocations",
        n,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    let (small, large) = (settled(dir, n)?, settled(dir, 10 * n)?);
    held &= report(
        "drain-fields: a settled push",
        "allocations",
        n,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    let (small, large) = (rejecting(dir, 16 << 10)?, rejecting(dir, 160 << 10)?);
    held &= report(
        "push: a rejected answer's data",
        "allocated bytes",
        16 << 10,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 2.5 a byte of data added",
        (large - small) * 2 <= 5 * ((160 << 10) - (16 << 10)),
    );
    let (small, large) = (dispatched(dir, n)?, dispatched(dir, 10 * n)?);
    held &= report(
        "dispatch: a call",
        "allocations a carried record",
        n,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    let (small, large) = (answered(dir, 10 * n)?, answered(dir, 100 * n)?);
    held &= report(
        "settle: a row",
        "allocations",
        10 * n,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 40 a row",
        small <= 40 * 10 * n as u64 && large <= 40 * 100 * n as u64,
    );
    let ((steps, blocks), (steps_m, blocks_m)) = (pending(dir, n)?, pending(dir, 10 * n)?);
    held &= report(
        "pending: a pull's answer",
        "entries stepped",
        n,
        as_i64(usize::try_from(steps).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(steps_m).unwrap_or(usize::MAX)),
        "<= 2x",
        steps_m <= 2 * steps.max(1),
    );
    held &= report(
        "pending: a pull's answer",
        "allocations",
        n,
        as_i64(usize::try_from(blocks).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(blocks_m).unwrap_or(usize::MAX)),
        "<= 2x",
        blocks_m <= 2 * blocks.max(1),
    );
    let (small, large) = (framed(dir, 1_000)?, framed(dir, 10_000)?);
    held &= report(
        "frame: an inbound frame",
        "allocated bytes",
        1_000,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    let (small, large) = (pins(dir, 10 * n)?, pins(dir, 100 * n)?);
    held &= report(
        "pins: a connect beside pending records",
        "allocations",
        10 * n,
        as_i64(usize::try_from(small).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(large).unwrap_or(usize::MAX)),
        "<= 2x",
        large <= 2 * small.max(1),
    );
    held &= watched(dir)?;
    held &= refusing(dir, n)?;
    Ok(held)
}

/// The allocations of a transition that holds a result of `n` rows, and of taking that result up
/// as a watch answer.
fn answer(n: usize) -> Result<(u64, u64), String> {
    let mut client = SyncClient::new();
    let path: UdfPath = "embedded:pull".parse().map_err(|_| "a function path")?;
    let subscriber = client.subscribe(path, Object::new());
    let removed = (0..n)
        .map(|at| {
            let mut member = Object::new();
            member.insert("table", Value::String("notes".to_owned()));
            member.insert("rowId", Value::String(crate::fixture::minted("notes", at)));
            Value::Object(member)
        })
        .collect();
    let mut page = Object::new();
    page.insert("pageId", Value::String("page".to_owned()));
    page.insert("removed", Value::Array(removed));
    page.insert("changes", Value::Array(Vec::new()));
    page.insert("plain", Value::Bytes(Vec::new()));
    page.insert("files", Value::Array(Vec::new()));
    page.insert("base", Value::Float64(0.0));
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
            value: Value::Object(page),
            log_lines: LogLinesMessage(Vec::new()),
            journal: None,
        }],
        client_clock_skew: None,
        server_ts: None,
    };
    let (received, applied) = HEAP.measure(|| client.receive_message(transition));
    applied?;
    let (taken, watched) = HEAP.measure(|| match client.lift(subscriber) {
        Some(FunctionResult::Value(value)) => remote::page::Watch::decode(value).map(drop),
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
        "watch burst: a changed page",
        "allocations",
        200,
        small,
        large,
    );
    let (small, large) = (acked(dir, 100)?, acked(dir, 1_000)?);
    held &= report(
        "ack: one changed row",
        "frame bytes",
        100,
        as_i64(small.frame),
        as_i64(large.frame),
        "equal",
        small.frame == large.frame,
    );
    for (gate, unit, at, at_m) in [
        (
            "answer: wire",
            "bytes",
            as_u64(small.wire),
            as_u64(large.wire),
        ),
        (
            "answer: the turn",
            "allocations",
            small.turn.0,
            large.turn.0,
        ),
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
        (
            "answer: store",
            "bytes written",
            small.written,
            large.written,
        ),
    ] {
        held &= report(
            gate,
            unit,
            100,
            i64::try_from(at).unwrap_or(i64::MAX),
            i64::try_from(at_m).unwrap_or(i64::MAX),
            "<= 1.2x",
            5 * at_m <= 6 * at,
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
        "equal",
        small == large,
    );
    held &= followed(dir, n)?;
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

fn as_i64(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(crate) fn run() -> ExitCode {
    let dir = std::env::temp_dir().join(format!("remote-driver-{}", std::process::id()));
    let ran = held(&dir).and_then(|held| {
        let dispatched = dispatches(&dir)?;
        let begun = begun(&dir)?;
        let reopened = super::reopened::run(&dir)?;
        let rewatched = super::rewatch::run(&dir)?;
        let launched = super::launch::run(&dir)?;
        let headed = super::headwait::run(&dir)?;
        let detected = detections(&dir)?;
        Ok(authenticated(&dir, 100)?
            && detected
            && sharing(&dir)?
            && held
            && dispatched
            && begun
            && reopened
            && rewatched
            && launched
            && headed)
    });
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            println!("driver: {error}");
            ExitCode::FAILURE
        }
    }
}

fn as_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}
