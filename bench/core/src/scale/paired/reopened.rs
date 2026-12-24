//! `reopened <pack> <socket> [dir]`: a forwarded call waiting at its barrier while its store ends
//! corrupt, over the bench application's deployment in process as `paired.rs` plays it. Alice
//! signs out, so the emptied store keeps the partition it stands in, and claims row 0 of a run
//! offline, so its push waits unsent, then claims the row again, refused where it is taken: her
//! device's run throws, so the deployment decides the call and it waits at the barrier of the push
//! before it (docs/spec/mutations/online.yaml, Offline). Her store's engine ends corrupt, and the
//! core empties it and reopens it in place (docs/spec/storage/end.md, Corrupt). The outbox keeps the
//! call's forward, so the call waits for the reopened outbox to place it and answers as it does:
//! once she is online, the deployment runs it once and refuses it as taken. Four variants: the
//! reopen fails, or the reopened store ends corrupt again before she is online, which ends it for
//! good, and the call answers `EMBEDDED_HOSTED_INDETERMINATE` (docs/spec/storage/end.md, Corrupt);
//! the forward's outbox item rots first, so the reopened outbox reads past it
//! (docs/spec/storage/outbox.md, Damaged), and the call answers the same, never sent;
//! she signs in before she is online, and the call answers `left` and is never run in her account
//! (docs/spec/sync/auth/switch.yaml, `PartitionedLane`). Made signed in, the call answers `left`
//! when she signs out before her reopened store is admitted, or a second tab holding the store
//! signs out, with her provider standing or retired, and is never sent while the store stands
//! signed out, the reopen judged at the holder's stand, whoever holds it; the hosted calls the core visits
//! per claim a signed-out reopened store makes offline stay flat from 10 claims to 100.
//!
//! The rewatched rows end a store corrupt under four subscribers of three watches: two of one
//! hosted list, one of a list no subscriber asks the deployment for, and one hosted list opened
//! last. The reopened core holds each under the watch it had, runs them in the order they were
//! opened, hands both subscribers of the shared one a single publication, asks the deployment for
//! the hosted ones alone, and answers each its own arguments
//! (docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/storage/end.md, Watches). A query call
//! waiting for its first answer as the store ends, whose watch no subscriber shares, is asked again
//! and answers (docs/spec/runtime/kernel.yaml, Found).
//!
//! The remade rows open the same subscribers offline as a client whose provider has no source, then
//! set its first and come online: the core makes each again as that provider, the two of one list sharing one watch, with
//! its own arguments and asking the deployment only where it did
//! (docs/spec/runtime/kernel.yaml, Subscribed).
//!
//! The handed rows end Alice's store corrupt online and label a memo she made, which her emptied
//! store no longer holds, so the deployment decides the call: with a label of her other memo still
//! queued as the store ended, with none, and with the memo named by its hosted id. The call is sent
//! and answered with no later input to her device (docs/spec/mutations/online.yaml, Offline;
//! docs/spec/storage/end.md, Reopen).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::Value;

use super::super::device::Publication;
use super::{Driven, Socket, World, object, request};

const RUN: &str = "reopened";

/// The deployment's refusal of the second claim (`reads:claim`).
const TAKEN: &str = "uncoded";

const INDETERMINATE: &str = "EMBEDDED_HOSTED_INDETERMINATE";

/// What happens between the store's end and the device coming back online.
#[derive(Clone, Copy)]
enum Case {
    /// Nothing.
    Carried,
    /// The reopened store ends corrupt again, which ends it for good.
    Twice,
    /// The reopen fails.
    Failed,
    /// She signs in, so her store leaves the signed-out partition.
    Signed,
    /// Signed in when she makes the call, she signs out before her reopened store is admitted.
    Out,
    /// Signed in when she makes the call, a second tab arrives and signs out before her reopened
    /// store is admitted.
    Tabbed,
    /// Signed in when she makes the call, a second tab arrives, her own provider retires, and the
    /// second tab signs out before her reopened store is admitted.
    Retired,
    /// The kept forward's outbox item rots before the store ends, so the reopened outbox reads
    /// past it.
    Rotted,
}

/// What the device and the deployment showed once the store reopened and the device came back
/// online.
struct Reopened {
    /// What the call answered.
    answered: Option<String>,
    /// The claims the deployment ran of the call.
    sent: usize,
    /// Whether the core said its store ended for good.
    ended: bool,
    /// Whether the reopened core still holds its carried calls unjudged.
    held: bool,
}

impl Reopened {
    fn shown(&self) -> serde_json::Value {
        serde_json::json!({ "answered": self.answered, "sent": self.sent, "ended": self.ended })
    }

    /// Whether the call answered a failure whose code and message start with `answer`.
    fn answers(&self, answer: &str) -> u64 {
        u64::from(
            self.answered
                .as_deref()
                .is_some_and(|answered| answered.starts_with(answer)),
        )
    }
}

/// The forwards of `reads:claim` the deployment ran and refused.
fn claimed(socket: &mut Socket) -> Result<usize, String> {
    Ok(socket
        .refused()?
        .iter()
        .filter(|forward| forward["path"] == "reads:claim")
        .count())
}

fn claim(body: &str, refuse: bool) -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(0.0)),
        ("body", Value::String(body.to_owned())),
        ("refuse", Value::Boolean(refuse)),
    ])
}

/// Alice's device offline with row 0 claimed and a second claim of it, refused where it is taken,
/// waiting at its barrier; `out` signs her out first.
fn waiting(
    pack: &str,
    program: &str,
    dir: &Path,
    out: bool,
) -> Result<(World, String, u32), String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let signed_in = if out {
        std::mem::take(&mut peer.token)
    } else {
        peer.token.clone()
    };
    if out {
        let auth = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Auth {
            call: auth,
            provider: peer.provider,
            source: false,
            fresh: true,
        }])?;
        world.settle()?;
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.online = false;
    peer.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    world.call(0, CallKind::Mutation, "reads:claim", &claim("first", false))?;
    let call = taken(&mut world, "second")?;
    Ok((world, signed_in, call))
}

/// A claim of row 0, refused where it is taken, made by Alice's device.
fn taken(world: &mut World, body: &str) -> Result<u32, String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, "reads:claim", &claim(body, true))
        },
    }])?;
    Ok(call)
}

fn measured(pack: &str, program: &str, dir: &Path, case: Case) -> Result<Reopened, String> {
    let (mut world, signed_in, call) = waiting(
        pack,
        program,
        dir,
        !matches!(case, Case::Out | Case::Tabbed | Case::Retired),
    )?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    if let Some(answer) = peer.driven.settled(call) {
        return Err(format!(
            "the claim settled before the store ended: {}",
            kind(&answer)
        ));
    }
    if matches!(case, Case::Failed) {
        peer.driven.core.reend(kernel::Reend::Unopened);
    }
    if matches!(case, Case::Rotted) {
        peer.driven.core.rot().map_err(|error| error.to_string())?;
    }
    peer.driven.corrupted();
    peer.driven.drive(Vec::new())?;
    match case {
        Case::Carried | Case::Failed | Case::Rotted => {}
        Case::Twice => {
            peer.driven.corrupted();
            peer.driven.drive(Vec::new())?;
        }
        Case::Signed => {
            peer.token = signed_in;
            let auth = peer.driven.next_call();
            peer.driven.drive(vec![CoreInput::Auth {
                call: auth,
                provider,
                source: true,
                fresh: true,
            }])?;
        }
        Case::Out => {
            peer.token = String::new();
            let auth = peer.driven.next_call();
            peer.driven.drive(vec![CoreInput::Auth {
                call: auth,
                provider,
                source: false,
                fresh: true,
            }])?;
        }
        Case::Tabbed | Case::Retired => {
            let arrive = peer.driven.next_call();
            peer.driven.drive(vec![CoreInput::Arrive {
                call: arrive,
                hosted: true,
            }])?;
            let Some(CoreAnswer::Provider { provider: tab }) = peer.driven.settled(arrive) else {
                return Err("arrive numbered no provider".to_owned());
            };
            if matches!(case, Case::Retired) {
                peer.driven.drive(vec![CoreInput::Retire { provider }])?;
            }
            let auth = peer.driven.next_call();
            peer.driven.drive(vec![CoreInput::Auth {
                call: auth,
                provider: tab,
                source: false,
                fresh: true,
            }])?;
        }
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.online = true;
    peer.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let answered = peer.driven.settled(call).map(|answer| kind(&answer));
    let ended = peer.driven.ended;
    let held = peer.driven.core.reopen_held();
    let sent = claimed(&mut world.socket)?;
    world.socket.close();
    Ok(Reopened {
        answered,
        sent,
        ended,
        held,
    })
}

/// The subscriber of the rewatched rows closed before the others open.
const CLOSED: u32 = 70;
/// The subscribers of the rewatched rows, in the order they open: the last is of the first's list.
const WATCHED: [(u32, &str, bool); 4] = [
    (71, "shared", true),
    (72, "apart", false),
    (73, "last", true),
    (74, "shared", true),
];

/// What the core held and showed of the rewatched rows' subscribers.
struct Rewatched {
    /// The core's watch of each subscriber as the store ended, and once it reopened.
    held: [Vec<Option<u32>>; 2],
    /// The watches the reopened core opened, in the order it ran them.
    opened: Vec<u32>,
    /// Each subscriber's last answer once the reopened core is quiet.
    listed: Vec<Option<Vec<String>>>,
    /// The publications naming one subscriber of the shared list and not the other.
    parted: u64,
    /// What the waiting query call answered.
    called: Vec<String>,
}

fn all(run: &str) -> Value {
    object(&[("run", Value::String(run.to_owned()))])
}

fn bodies(answer: &CoreAnswer) -> Vec<String> {
    let CoreAnswer::Returned { value } = answer else {
        return vec![kind(answer)];
    };
    Value::decode(value)
        .ok()
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| Some(row.get("body")?.as_str()?.to_owned()))
        .collect()
}

fn watch(provider: u32, at: u32, run: &str, hosted: bool) -> CoreInput<'static> {
    CoreInput::Watch {
        watch: at,
        provider,
        request: CallRequest {
            stand: Stand::Provider { provider },
            ..request(CallKind::Query, "reads:all", &all(run))
        },
        hosted,
    }
}

/// The core's watch of each subscriber.
fn held(driven: &Driven) -> Vec<Option<u32>> {
    WATCHED.map(|(at, _, _)| driven.core.watch_of(at)).to_vec()
}

/// Each subscriber's last answer.
fn listed(published: &[Publication]) -> Vec<Option<Vec<String>>> {
    WATCHED
        .iter()
        .map(|(at, _, _)| {
            published
                .iter()
                .rev()
                .filter(|publication| publication.subscribers.contains(at))
                .find_map(|publication| publication.answer.as_ref())
                .map(bodies)
        })
        .collect()
}

/// The `hosted` subscribers whose answer is their own list, which only the deployment holds: one
/// not hosted answers an empty list from the store.
fn own(listed: &[Option<Vec<String>>], hosted: bool) -> u64 {
    WATCHED
        .iter()
        .zip(listed)
        .filter(|((_, run, asks), listed)| {
            let whole: &[&str] = if hosted { &[*run] } else { &[] };
            *asks == hosted && listed.as_ref().is_some_and(|listed| listed == whole)
        })
        .count() as u64
}

/// Alice's device over a deployment holding one row of each run.
fn listing(pack: &str, program: &str, dir: &Path) -> Result<World, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    for run in ["shared", "apart", "last", "called"] {
        world.socket.write(
            "reads:insert",
            &serde_json::json!({ "run": run, "n": 1, "body": run }),
        )?;
    }
    Ok(world)
}

fn rewatched(pack: &str, program: &str, dir: &Path) -> Result<Rewatched, String> {
    let mut world = listing(pack, program, dir)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    // A watch closed before the others open, so no watch's id is its place among them.
    peer.driven.drive(vec![
        watch(provider, CLOSED, "closed", true),
        CoreInput::Unwatch { watch: CLOSED },
    ])?;
    for (subscriber, run, hosted) in WATCHED {
        peer.driven
            .drive(vec![watch(provider, subscriber, run, hosted)])?;
    }
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let before = held(&peer.driven);
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand: Stand::Provider { provider },
            ..request(CallKind::Query, "reads:all", &all("called"))
        },
    }])?;
    if peer.driven.settled(call).is_some() {
        return Err("the query answered before the store ended".to_owned());
    }
    peer.driven.published = Some(Vec::new());
    peer.driven.corrupted();
    peer.driven.drive(Vec::new())?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let mut opened = Vec::new();
    for (watch, _) in peer.driven.core.watch_causes() {
        if before.contains(&Some(*watch)) && !opened.contains(watch) {
            opened.push(*watch);
        }
    }
    let published = peer.driven.published.take().unwrap_or_default();
    let names = |at: usize, subscribers: &[u32]| subscribers.contains(&WATCHED[at].0);
    let shown = Rewatched {
        held: [before, held(&peer.driven)],
        opened,
        listed: listed(&published),
        parted: published
            .iter()
            .filter(|publication| {
                names(0, &publication.subscribers) != names(3, &publication.subscribers)
            })
            .count() as u64,
        called: peer.driven.settled(call).as_ref().map_or_default(bodies),
    };
    world.socket.close();
    Ok(shown)
}

/// The watches the core made as the first source of the subscribers' provider was set, and each
/// subscriber's last answer after it.
struct Remade {
    /// The core's watch of each subscriber before the source, and after it.
    held: [Vec<Option<u32>>; 2],
    listed: Vec<Option<Vec<String>>>,
}

fn remade(pack: &str, program: &str, dir: &Path) -> Result<Remade, String> {
    let mut world = listing(pack, program, dir)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    // Offline until the source is set, so no list landed before it.
    peer.online = false;
    peer.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    let arrive = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Arrive {
        call: arrive,
        hosted: true,
    }])?;
    let Some(CoreAnswer::Provider { provider }) = peer.driven.settled(arrive) else {
        return Err("arrive numbered no provider".to_owned());
    };
    peer.driven.drive(
        WATCHED
            .iter()
            .map(|(at, run, hosted)| watch(provider, *at, run, *hosted))
            .collect(),
    )?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let before = held(&peer.driven);
    peer.driven.published = Some(Vec::new());
    let auth = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Auth {
        call: auth,
        provider,
        source: true,
        fresh: true,
    }])?;
    peer.online = true;
    peer.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let published = peer.driven.published.take().unwrap_or_default();
    let shown = Remade {
        held: [before, held(&peer.driven)],
        listed: listed(&published),
    };
    world.socket.close();
    Ok(shown)
}

/// The remade rows, each a count of the watches or subscribers made again as they were.
fn remaking(shown: &Remade) -> bool {
    let [before, after] = &shown.held;
    let made: BTreeSet<u32> = after
        .iter()
        .flatten()
        .filter(|watch| !before.contains(&Some(**watch)))
        .copied()
        .collect();
    rows(
        "core remade",
        &[
            (
                "watches the core opens for four subscribers of three requests at a first source",
                if after.first() == after.last() {
                    made.len() as u64
                } else {
                    0
                },
                3,
            ),
            (
                "hosted subscribers made again at a first source that answer their own list",
                own(&shown.listed, true),
                3,
            ),
            (
                "subscribers not hosted made again at a first source that answer from the store",
                own(&shown.listed, false),
                1,
            ),
        ],
    )
}

/// The rewatched rows, each a count of the subscribers, watches or calls that stand as they did.
fn rewatching(shown: &Rewatched) -> bool {
    let [before, after] = &shown.held;
    let mut distinct: Vec<u32> = before.iter().flatten().copied().collect();
    distinct.sort_unstable();
    distinct.dedup();
    let counts = [
        (
            "subscribers the reopened core holds under the watch they had",
            before
                .iter()
                .zip(after)
                .filter(|(before, after)| before.is_some() && before == after)
                .count() as u64,
            4,
        ),
        (
            "watches the reopened core runs in the order they were opened",
            if shown.opened == distinct {
                distinct.len() as u64
            } else {
                0
            },
            3,
        ),
        (
            "hosted subscribers the reopened core answers their own list from the deployment",
            own(&shown.listed, true),
            3,
        ),
        (
            "subscribers not hosted the reopened core answers from the emptied store",
            own(&shown.listed, false),
            1,
        ),
        (
            "publications of the reopened core naming one subscriber of a shared watch alone",
            shown.parted,
            0,
        ),
        (
            "query calls waiting for a first answer as the store ends that answer their own list",
            u64::from(shown.called == ["called"]),
            1,
        ),
    ];
    rows("core reopen watched", &counts)
}

/// The posted rows: Alice's host holds the POST of a file she attached, and she goes offline, so
/// her client is idle; her store's engine then reads corrupt, and the POST's network failure
/// arrives in the run whose read of the store ends it, before the core reopens. The reopened client
/// carries the POST and the answer queued for it (docs/spec/runtime/kernel.yaml, Reopened), so once
/// she is online again a close answers (docs/spec/files/upload.yaml, Answer; runtime/kernel.yaml,
/// Freed): whether it did.
fn posted(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let upload = world.call(
        0,
        CallKind::Mutation,
        "vaults:generateUploadUrl",
        &object(&[]),
    )?;
    let upload = upload.as_str().ok_or("no upload URL")?.to_owned();
    world.hold_uploads(0, true)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let file = Value::String(peer.driven.uploaded(&upload, b"a file", "text/plain")?);
    world.call(
        0,
        CallKind::Mutation,
        "vaults:attach",
        &object(&[
            ("run", Value::String("posted".to_owned())),
            ("n", Value::Float64(0.0)),
            ("file", file),
        ]),
    )?;
    world.network(0, false)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let held = peer.posting.take().unwrap_or_default();
    if held.is_empty() {
        return Err("the host held no POST".to_owned());
    }
    peer.driven.corrupted();
    let failed = held
        .into_iter()
        .map(|(op, _)| CoreInput::Uploaded {
            op,
            reply: None,
            failure: Some(binding::HostFailure {
                kind: binding::HostFailureKind::Network,
                message: "the network is down".to_owned(),
            }),
        })
        .collect();
    peer.driven.drive(failed)?;
    world.network(0, true)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let close = peer.driven.next_call();
    let closed = peer
        .driven
        .drive(vec![CoreInput::Close { call: close }])
        .is_ok()
        && peer.driven.settled(close).is_some();
    world.socket.close();
    Ok(closed)
}

/// The staged rows: her host stops replication, so her client is idle, and Alice opens `n` file
/// stages, one a turn, and holds them, so it holds `n` operations, none a POST: the operations the idle core visits to
/// settle answered POSTs, which cost what is answered (docs/spec/files/upload.yaml, Answer;
/// docs/spec/principles.yaml, Cost).
fn staged(pack: &str, program: &str, dir: &Path, n: usize) -> Result<u64, String> {
    const PATH: &str = "/__convex_embedded/upload/";
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    let stop = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Stop { call: stop }])?;
    let before = remote::ANSWERS_VISITED.load(std::sync::atomic::Ordering::Relaxed);
    for _ in 0..n {
        let url = world.call(
            0,
            CallKind::Mutation,
            "vaults:generateUploadUrl",
            &object(&[]),
        )?;
        let token = url
            .as_str()
            .and_then(|url| url.split_once(PATH))
            .map(|(_, token)| token.to_owned())
            .ok_or("no upload URL")?;
        let peer = world.peers.first_mut().ok_or("no device")?;
        let call = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Stage {
            call,
            url: Some(token),
        }])?;
    }
    let visited = remote::ANSWERS_VISITED.load(std::sync::atomic::Ordering::Relaxed) - before;
    world.socket.close();
    Ok(visited)
}

/// The posts rows: Alice holds `n` file stages open, as an app storing many files at once does,
/// and stores `n` files, each posted and settled while those stages stay lent: the operations the
/// core visits to name the outstanding POSTs' claims, which cost what is posting, never what is
/// lent (docs/spec/sync/remote.yaml, Tabled; docs/spec/principles.yaml, Cost).
fn posts(pack: &str, program: &str, dir: &Path, n: usize) -> Result<u64, String> {
    const PATH: &str = "/__convex_embedded/upload/";
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    for _ in 0..n {
        let url = world.call(
            0,
            CallKind::Mutation,
            "vaults:generateUploadUrl",
            &object(&[]),
        )?;
        let token = url
            .as_str()
            .and_then(|url| url.split_once(PATH))
            .map(|(_, token)| token.to_owned())
            .ok_or("no upload URL")?;
        let peer = world.peers.first_mut().ok_or("no device")?;
        let call = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Stage {
            call,
            url: Some(token),
        }])?;
    }
    let before = remote::POSTS_VISITED.load(std::sync::atomic::Ordering::Relaxed);
    for at in 0..n {
        let url = world.call(
            0,
            CallKind::Mutation,
            "vaults:generateUploadUrl",
            &object(&[]),
        )?;
        let url = url.as_str().ok_or("no upload URL")?.to_owned();
        let peer = world.peers.first_mut().ok_or("no device")?;
        let file = Value::String(peer.driven.uploaded(
            &url,
            format!("file {at}").as_bytes(),
            "text/plain",
        )?);
        world.call(
            0,
            CallKind::Mutation,
            "vaults:attach",
            &object(&[
                ("run", Value::String("posts".to_owned())),
                (
                    "n",
                    Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX))),
                ),
                ("file", file),
            ]),
        )?;
    }
    world.settle()?;
    let visited = remote::POSTS_VISITED.load(std::sync::atomic::Ordering::Relaxed) - before;
    let posted = world.socket.files.len();
    world.socket.close();
    if posted != n {
        return Err(format!("{posted} of {n} files reached the deployment"));
    }
    Ok(visited)
}

/// The posts rows: the operations visited a file at 10, 100 and 1,000 files beside as many lent
/// stages, red where a tenfold grows it more than twofold.
fn posting_many(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let sizes = [10_u64, 100, 1000];
    let mut counts = Vec::new();
    for n in sizes {
        let visited = posts(
            pack,
            program,
            &dir.join(format!("posts-{n}")),
            usize::try_from(n).map_err(|error| error.to_string())?,
        )?;
        counts.push(visited);
    }
    let mut pass = true;
    for at in 1..sizes.len() {
        let (Some(&small), Some(&big), Some(&n), Some(&m)) = (
            counts.get(at - 1),
            counts.get(at),
            sizes.get(at - 1),
            sizes.get(at),
        ) else {
            return Err("no posts count".to_owned());
        };
        let holds = big * n <= 2 * small * m;
        pass &= holds;
        println!(
            "{}",
            gate(
                "core reopen posted",
                "operations visited to name the outstanding POSTs' claims, a file stored beside as many lent stages",
                "operations",
                (n, m),
                (small, big),
                "<= 2x a file",
                holds
            )
        );
    }
    Ok(pass)
}

/// The posted and staged rows, each a count its gate meets exactly.
fn posting(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let closed = posted(pack, program, &dir.join("posted"))?;
    let few = staged(pack, program, &dir.join("few"), 10)?;
    let many = staged(pack, program, &dir.join("many"), 100)?;
    Ok(rows(
        "core reopen posted",
        &[
            (
                "closes that answer once a POST's failure arrived in the run that ended its store",
                u64::from(closed),
                1,
            ),
            (
                "operations the idle core visits to settle answered POSTs while it holds 10 file stages and no POST",
                few,
                0,
            ),
            (
                "operations the idle core visits to settle answered POSTs while it holds 100 file stages and no POST",
                many,
                0,
            ),
        ],
    ))
}

/// What stands of Alice's world as she labels the memo.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Handed {
    /// A label of her other memo was queued unsent as her store ended.
    Queued,
    /// Every push had settled.
    Settled,
    /// Every push had settled, and she names the memo by its hosted id.
    Hosted,
}

/// One if the first mutation the deployment decides after Alice's store ended corrupt runs there
/// and answers her with no later input.
fn handed(at: (&str, &str, &Path), case: Handed) -> Result<u64, String> {
    let (mut world, _, [memo, other]) = super::moved::pair(at, "handed")?;
    let hosted = |world: &mut World| -> Result<serde_json::Value, String> {
        (world.socket.rows("memos")?.into_iter())
            .find(|row| row["n"] == 0.0)
            .ok_or_else(|| "the deployment holds no memo".to_owned())
    };
    let label = |world: &mut World, memo: &str, label: &str| {
        let args = object(&[
            ("memo", Value::String(memo.to_owned())),
            ("label", Value::String(label.to_owned())),
        ]);
        world.loaded(0, CallKind::Mutation, "vaults:relabel", &args)
    };
    let named = match case {
        Handed::Queued | Handed::Settled => memo,
        Handed::Hosted => hosted(&mut world)?["_id"]
            .as_str()
            .ok_or("a memo without an id")?
            .to_owned(),
    };
    if case == Handed::Queued {
        world.refuse(0, true)?;
        label(&mut world, &other, "queued")?.ok_or("the queued label never committed")?;
    }
    let alice = world.peer_mut(0)?;
    alice.driven.corrupted();
    alice.driven.drive(Vec::new())?;
    if case == Handed::Queued {
        world.refuse(0, false)?;
    }
    world.settle()?;
    let answered = label(&mut world, &named, "handed")?.is_some();
    let ran = hosted(&mut world)?["label"] == "handed";
    world.socket.close();
    Ok(u64::from(answered && ran))
}

fn handing(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let cases = [
        (
            "calls handed to the deployment by a store reopened in place, a push queued as it ended, that answer with no later input",
            Handed::Queued,
        ),
        (
            "calls handed to the deployment by a store reopened in place, no push queued as it ended, that answer with no later input",
            Handed::Settled,
        ),
        (
            "calls naming a hosted id handed to the deployment by a store reopened in place that answer with no later input",
            Handed::Hosted,
        ),
    ];
    let mut counts = Vec::new();
    for (name, case) in cases {
        let at = dir.join("handed");
        let count = handed((pack, program, &at), case);
        std::fs::remove_dir_all(&at).ok();
        counts.push((name, count?, 1));
    }
    Ok(rows("core reopen handed", &counts))
}

/// Prints each `(name, count, bound)` of `item` as a gate the count meets exactly.
fn rows(item: &str, counts: &[(&str, u64, u64)]) -> bool {
    let mut pass = true;
    for (name, count, bound) in counts {
        let stands = count == bound;
        pass &= stands;
        println!(
            "{}",
            gate(
                item,
                name,
                "count",
                (1, 1),
                (*count, *count),
                &format!("= {bound}"),
                stands
            )
        );
    }
    pass
}

fn kind(answer: &CoreAnswer) -> String {
    match answer {
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => format!(
            "{} {}",
            failure.code.as_deref().unwrap_or("uncoded"),
            failure.message
        ),
        CoreAnswer::Left => "left".to_owned(),
        CoreAnswer::Returned { .. } => "returned".to_owned(),
        _ => "other".to_owned(),
    }
}

/// The hosted calls the core visits while Alice's signed-out device, its store reopened empty,
/// makes `claims` more claims offline, each refused where it is taken and waiting at its barrier
/// (docs/spec/sync/auth/switch.yaml, `PartitionedLane`).
fn grown(pack: &str, program: &str, dir: &Path, claims: u32) -> Result<u64, String> {
    let (mut world, _, _) = waiting(pack, program, dir, true)?;
    world.settle()?;
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.driven.corrupted();
    peer.driven.drive(Vec::new())?;
    let before = peer.driven.core.hosted_visits();
    for claim in 0..claims {
        taken(&mut world, &format!("grown {claim}"))?;
    }
    let peer = world.peers.first_mut().ok_or("no device")?;
    let visits = peer.driven.core.hosted_visits() - before;
    world.socket.close();
    std::fs::remove_dir_all(dir).ok();
    Ok(visits)
}

/// Prints what each case showed and its rows; whether every row stands.
fn forwarding(shown: &[Reopened]) -> bool {
    let [carried, twice, failed, signed, rotted, out, tabbed, retired] = shown else {
        return false;
    };
    println!(
        "reopened {}",
        serde_json::json!({
            "carried": carried.shown(),
            "twice": twice.shown(),
            "failed": failed.shown(),
            "signed": signed.shown(),
            "rotted": rotted.shown(),
            "out": out.shown(),
            "tabbed": tabbed.shown(),
            "retired": retired.shown(),
        })
    );
    let forwarded = [
        (
            "forwarded calls at their barrier when their store ends corrupt that answer as their kept forward does",
            carried.answers(TAKEN),
            1,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt the deployment runs",
            carried.sent as u64,
            1,
        ),
        (
            "forwarded calls at their barrier whose corrupt store ends corrupt again that answer hosted indeterminate",
            twice.answers(INDETERMINATE),
            1,
        ),
        (
            "forwarded calls at their barrier whose corrupt store's reopen fails that answer hosted indeterminate",
            failed.answers(INDETERMINATE),
            1,
        ),
        (
            "forwarded calls at their barrier whose kept forward rots before their store ends corrupt that answer hosted indeterminate",
            rotted.answers(INDETERMINATE),
            1,
        ),
        (
            "forwarded calls at their barrier whose kept forward rots before their store ends corrupt the deployment runs",
            rotted.sent as u64,
            0,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt that answer left once it signs in",
            u64::from(signed.answered.as_deref() == Some("left")),
            1,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt the deployment runs once it signs in",
            signed.sent as u64,
            0,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt that answer left once it signs out before it is admitted",
            u64::from(out.answered.as_deref() == Some("left")),
            1,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt the deployment runs once it signs out before it is admitted",
            out.sent as u64,
            0,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt that answer left once a second tab, holding the store, signs out before it is admitted",
            u64::from(tabbed.answered.as_deref() == Some("left")),
            1,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt the deployment runs once a second tab, holding the store, signs out before it is admitted",
            tabbed.sent as u64,
            0,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt the deployment runs once their provider retires and the next tab signs out before it is admitted",
            retired.sent as u64,
            0,
        ),
        (
            "reopened stores still holding their carried calls unjudged once the provider holding them stood",
            [out, tabbed, retired]
                .iter()
                .filter(|case| case.held)
                .count() as u64,
            0,
        ),
        (
            "forwarded calls at their barrier when their store ends corrupt that answer left once their provider retires and the next tab signs out before it is admitted",
            u64::from(retired.answered.as_deref() == Some("left")),
            1,
        ),
    ];
    rows("core reopen forwarded", &forwarded)
}

/// Whether the hosted calls the core visits a claim stay flat from 10 claims to 100.
fn grows(pack: &str, program: &str, dir: &Path) -> bool {
    let [Ok(few), Ok(many)] = [10, 100].map(|claims| {
        grown(pack, program, &dir.join(format!("grown-{claims}")), claims)
            .map_err(|error| eprintln!("reopened grown: {error}"))
    }) else {
        return false;
    };
    bench_trace::flat(
        "core reopen forwarded",
        "hosted calls visited per claim a signed-out reopened store makes offline",
        "visits",
        10,
        few.div_ceil(10),
        many.div_ceil(100),
    )
}

/// Every case, each in its own directory under `dir`.
fn measured_all(pack: &str, program: &str, dir: &Path) -> Result<Vec<Reopened>, String> {
    let cases = [
        ("carried", Case::Carried),
        ("twice", Case::Twice),
        ("failed", Case::Failed),
        ("signed", Case::Signed),
        ("rotted", Case::Rotted),
        ("out", Case::Out),
        ("tabbed", Case::Tabbed),
        ("retired", Case::Retired),
    ];
    let mut shown = Vec::new();
    for (name, case) in cases {
        let measured = measured(pack, program, &dir.join(name), case);
        std::fs::remove_dir_all(dir.join(name)).ok();
        shown.push(measured.map_err(|error| format!("{name}: {error}"))?);
    }
    std::fs::remove_dir_all(dir).ok();
    Ok(shown)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale reopened <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("reopened"),
        PathBuf::from,
    );
    let shown = match measured_all(pack, program, &dir) {
        Ok(shown) => shown,
        Err(error) => {
            eprintln!("reopened {error}");
            return ExitCode::FAILURE;
        }
    };
    let again = [
        rewatched(pack, program, &dir.join("rewatched")).map(|shown| rewatching(&shown)),
        remade(pack, program, &dir.join("remade")).map(|shown| remaking(&shown)),
        posting(pack, program, &dir),
        posting_many(pack, program, &dir),
        handing(pack, program, &dir),
    ]
    .map(|stands| {
        stands.unwrap_or_else(|error| {
            eprintln!("reopened watches: {error}");
            false
        })
    });
    std::fs::remove_dir_all(&dir).ok();
    if forwarding(&shown) && grows(pack, program, &dir) && again == [true; 5] {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
