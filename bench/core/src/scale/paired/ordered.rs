//! `ordered <bench pack> <socket> [dir]`: a device's sender record is ordered before any push
//! sealing under it (docs/spec/sync/keys.yaml, Withheld), over the bench application's deployment in
//! process as `paired.rs` plays it. Alice creates a sealed vault; Bob unlocks it by her link and
//! seats himself. Bob's first sealed write draws his record online; Alice's first write after she
//! removes Carol draws hers under the new generation; and Bob's first write in a fresh vault,
//! drawn offline, is followed by a relaunch before he reconnects. Each push leaves its device only
//! once the deployment answered the append carrying its record. So does Bob's write naming a sealed
//! file, whose sender handle only the file's own bytes carry, drawn offline and refused once Alice
//! removed him, so it goes as a stub, while a file named after his record was answered goes out with no append
//! ahead of it. A push sealing nothing reads no sender record to decide its order.
//!
//! A record the deployment refuses refuses the writes sealed under it, and those alone. Bob's first
//! sealed write to a vault waits offline while Alice removes him from it: his write to another
//! vault, made behind it, lands; once she seats him again his next write lands; and seated again
//! before he reconnects, the waiting write itself lands. An append that fails untyped decides
//! nothing: the write waits, and lands once the append is answered. Neither does a reset
//! (docs/spec/sync/reset.md, Refused), beside a write whose record was filed before it. Nor does
//! an answer lost: a record filed whose device never heard so is sent again, and the write behind it
//! ends as one whose device heard does, its author removed since.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use bench_trace::gate;
use binding::{CallKind, CoreInput};
use value::Value;

use super::{Driven, Peer, URL, World, object, request};
use crate::scale::scratch;

const ITEM: &str = "core ordered record";
/// Alice's watch of the vault's memberships.
const MEMBERS: u32 = 9_101;
/// A member's watch of the secret, which discloses the row his write patches.
const PAID: u32 = 9_102;
/// A member's watch of the vault, which discloses the audience his write's sealed argument names.
const VAULT: u32 = 9_103;
/// The driver's reads of the sender records a push's handles leave unsent.
static ORDERING: AtomicU64 = AtomicU64::new(0);

fn entered(label: &'static str) {
    if label == "dispatch: ordered read" {
        ORDERING.fetch_add(1, Ordering::Relaxed);
    }
}

const fn left() {}

/// The order reads the driver takes while `act` plays.
fn reads(
    world: &mut World,
    act: impl FnOnce(&mut World) -> Result<(), String>,
) -> Result<u64, String> {
    let began = ORDERING.load(Ordering::Relaxed);
    act(world)?;
    Ok(ORDERING.load(Ordering::Relaxed) - began)
}

pub(super) fn pay(owner: &str, salary: f64) -> Value {
    object(&[
        ("owner", Value::String(owner.to_owned())),
        ("salary", Value::Float64(salary)),
    ])
}

pub(super) fn text(value: &Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("no {key} in {value:?}"))
}

pub(super) fn watch(
    world: &mut World,
    at: usize,
    watch: u32,
    name: &str,
    args: &Value,
) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let provider = peer.provider;
    peer.driven.drive(vec![CoreInput::Watch {
        watch,
        provider,
        request: request(CallKind::Query, name, args),
        hosted: true,
    }])?;
    world.settle()
}

/// A sealed vault Alice creates, each of the others unlocking it by her link and seating himself.
pub(super) struct Vault {
    /// The vault as Alice's device names it.
    pub(super) local: Value,
    /// The vault as the deployment names it, which the others' devices hold.
    pub(super) hosted: Value,
    /// The vault's secret as the deployment names it.
    pub(super) secret: Value,
}

/// The devices of Alice and of `invited`, booted on `world`.
pub(super) fn booted(
    pack: &str,
    program: &str,
    dir: &Path,
    invited: &[&'static str],
) -> Result<World, String> {
    let mut world = World::open(program)?;
    for (session, user) in std::iter::once(&"alice").chain(invited).enumerate() {
        let session = u32::try_from(session + 1).map_err(|error| error.to_string())?;
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    Ok(world)
}

/// Alice creates a vault, and devices `1..=invited` unlock it and seat themselves.
pub(super) fn opened(world: &mut World, invited: usize, run: &str) -> Result<Vault, String> {
    let created = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String(run.to_owned())),
            ("pay", pay("alice", 1.0)),
        ]),
    )?;
    world.settle()?;
    let vault = Value::String(text(&created, "vault")?);
    let secret = Value::String(text(&created, "secret")?);
    for at in 1..=invited {
        seated(world, at, &vault)?;
    }
    let lineage = |rows: Vec<serde_json::Value>, of: &Value, what: &str| {
        rows.into_iter()
            .find(|row| row["embedded"]["lineage"].as_str() == of.as_str())
            .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
            .ok_or_else(|| format!("the deployment holds no {what}"))
    };
    let hosted = lineage(world.socket.rows("vaults")?, &vault, "vault")?;
    let secret = lineage(world.socket.rows("secrets")?, &secret, "secret")?;
    watch(
        world,
        0,
        MEMBERS,
        "vaults:members",
        &object(&[("vault", vault.clone())]),
    )?;
    for at in 1..=invited {
        watch(
            world,
            at,
            PAID,
            "vaults:secret",
            &object(&[("secret", secret.clone())]),
        )?;
        watch(
            world,
            at,
            VAULT,
            "vaults:named",
            &object(&[("vault", hosted.clone())]),
        )?;
    }
    Ok(Vault {
        local: vault,
        hosted,
        secret,
    })
}

/// Alice invites device `at` to her vault by link, and it unlocks the vault and seats itself.
pub(super) fn seated(world: &mut World, at: usize, vault: &Value) -> Result<(), String> {
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", vault.clone()),
            ("url", Value::String(URL.to_owned())),
        ]),
    )?;
    let link = world
        .peers
        .first()
        .and_then(|alice| alice.shares.last())
        .and_then(|link| link.split_once('#'))
        .map(|(_, link)| link.to_owned())
        .ok_or("no invite link")?;
    world.call(
        at,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(link))]),
    )?;
    world.settle()?;
    world.call(
        at,
        CallKind::Mutation,
        "vaults:seat",
        &object(&[
            ("vault", vault.clone()),
            ("seats", Value::Float64(1.0)),
            ("count", Value::Float64(0.0)),
        ]),
    )?;
    world.settle()
}

pub(super) fn member(world: &mut World, vault: &Value, name: &str) -> Result<String, String> {
    world
        .socket
        .rows("vaultMembers")?
        .into_iter()
        .filter(|row| {
            let hosted = row["vault"].as_str().unwrap_or_default();
            super::lineage(row, "vaults", hosted).as_deref() == vault.as_str()
        })
        .filter_map(|row| row["user"].as_str().map(str::to_owned))
        .find(|user| user.contains(name))
        .ok_or_else(|| format!("the deployment seats no {name} in the vault"))
}

/// Device `at` sets the secret's pay, a sealed argument it writes.
pub(super) fn repay(
    world: &mut World,
    at: usize,
    vault: &Vault,
    run: &str,
    salary: f64,
) -> Result<(), String> {
    world.call(
        at,
        CallKind::Mutation,
        "vaults:repay",
        &object(&[
            ("secret", vault.secret.clone()),
            ("vault", vault.hosted.clone()),
            ("run", Value::String(run.to_owned())),
            ("pay", pay("bob", salary)),
        ]),
    )?;
    Ok(())
}

/// Alice adds `count` secrets to her vault, each paid one sealed value.
pub(super) fn stock(
    world: &mut World,
    vault: &Value,
    count: f64,
    salary: f64,
) -> Result<(), String> {
    world.call(
        0,
        CallKind::Mutation,
        "vaults:stock",
        &object(&[
            ("vault", vault.clone()),
            ("count", Value::Float64(count)),
            ("pay", pay("alice", salary)),
        ]),
    )?;
    Ok(())
}

/// Whether, among the frames `session`'s socket carried, the first push of `function` went out
/// after the first append carrying a sender record was answered, `filed` or refused, or `None` where
/// either is missing.
fn ordered(frames: &[String], function: &str, filed: bool) -> Option<bool> {
    let parsed: Vec<serde_json::Value> = frames
        .iter()
        .filter_map(|frame| serde_json::from_str(frame).ok())
        .collect();
    let appended = parsed.iter().find(|frame| {
        frame["udfPath"] == "_embedded/keyrings:append"
            && frame["args"][0]["senders"]
                .as_array()
                .is_some_and(|senders| !senders.is_empty())
    })?;
    let request = appended["requestId"].clone();
    let answered = parsed.iter().position(|frame| {
        frame["type"] == "MutationResponse"
            && frame["requestId"] == request
            && frame["success"] == filed
    })?;
    let pushed = parsed.iter().position(|frame| {
        frame["udfPath"] == "embedded:push"
            && frame["args"][0]["request"]["records"][0]["n"].as_str() == Some(function)
    })?;
    Some(pushed > answered)
}

/// The frames device `at`'s socket carries while `act` plays.
fn heard(
    world: &mut World,
    at: usize,
    act: impl FnOnce(&mut World) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let session = world.peers.get(at).ok_or("no such device")?.session;
    world.socket.hearing = Some(session);
    world.socket.heard = Some(Vec::new());
    let acted = act(world);
    let frames = world.socket.heard.take().unwrap_or_default();
    world.socket.hearing = None;
    acted.map(|()| frames)
}

/// Bob's first sealed write, online.
fn first(pack: &str, program: &str, dir: &Path) -> Result<Option<bool>, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    let frames = heard(&mut world, 1, |world| {
        repay(world, 1, &vault, "ordered", 2.0)?;
        world.settle()
    })?;
    Ok(ordered(&frames, "vaults:repay", true))
}

/// Alice's first write after she removes Carol, under the generation the removal re-keys to
/// (docs/spec/sync/keys.yaml, Generation).
fn rekeyed(pack: &str, program: &str, dir: &Path) -> Result<Option<bool>, String> {
    let mut world = booted(pack, program, dir, &["carol"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    let carol = member(&mut world, &vault.local, "carol")?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:remove",
        &object(&[
            ("vault", vault.local.clone()),
            ("user", Value::String(carol)),
        ]),
    )?;
    world.settle()?;
    let frames = heard(&mut world, 0, |world| {
        stock(world, &vault.local, 1.0, 5.0)?;
        world.settle()
    })?;
    Ok(ordered(&frames, "vaults:stock", true))
}

/// Bob's first sealed write, offline, then a relaunch before he reconnects.
fn relaunched(pack: &str, program: &str, dir: &Path) -> Result<Option<bool>, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    world.network(1, false)?;
    repay(&mut world, 1, &vault, "ordered", 2.0)?;
    world.restart_between(1, false, &|_| Ok(()))?;
    let frames = heard(&mut world, 1, |world| {
        world.network(1, true)?;
        world.settle()
    })?;
    Ok(ordered(&frames, "vaults:repay", true))
}

/// The order reads Alice's plain push takes, and Bob's first sealed write's, which shows the count
/// is taken at all.
fn plain(pack: &str, program: &str, dir: &Path) -> Result<(u64, u64), String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    let mut frames = Vec::new();
    let plain = reads(&mut world, |world| {
        frames = heard(world, 0, |world| {
            world.call(
                0,
                CallKind::Mutation,
                "vaults:open",
                &object(&[("run", Value::String("ordered".to_owned()))]),
            )?;
            world.settle()
        })?;
        Ok(())
    })?;
    if !frames.iter().any(|frame| {
        serde_json::from_str::<serde_json::Value>(frame).is_ok_and(|frame| {
            frame["udfPath"] == "embedded:push"
                && frame["args"][0]["request"]["records"][0]["n"].as_str() == Some("vaults:open")
        })
    }) {
        return Err("Alice's plain push was never heard".to_owned());
    }
    let sealed = reads(&mut world, |world| {
        repay(world, 1, &vault, "ordered", 2.0)?;
        world.settle()
    })?;
    Ok((plain, sealed))
}

/// The file device `at` stores, named by no call yet.
pub(super) fn stored(world: &mut World, at: usize) -> Result<Value, String> {
    let upload = world.call(
        at,
        CallKind::Mutation,
        "vaults:generateUploadUrl",
        &object(&[]),
    )?;
    let upload = upload.as_str().ok_or("no upload URL")?.to_owned();
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    Ok(Value::String(peer.driven.uploaded(
        &upload,
        b"a file",
        "text/plain",
    )?))
}

/// Device `at` stores a file and names it in row `n` of the vault's sealed files: the row.
pub(super) fn filed(world: &mut World, at: usize, vault: &Vault, n: f64) -> Result<Value, String> {
    let file = stored(world, at)?;
    world.call(
        at,
        CallKind::Mutation,
        "vaults:file",
        &object(&[
            ("vault", vault.hosted.clone()),
            ("n", Value::Float64(n)),
            ("file", file),
        ]),
    )
}

/// Bob, offline, names a sealed file, drawing his record, and Alice removes him before he
/// reconnects: his record's append is refused, so the push naming the file goes out behind that answer
/// alone, as a stub (docs/spec/fields/sealed.yaml, File; docs/spec/sync/push.yaml, Refused).
fn file(pack: &str, program: &str, dir: &Path) -> Result<Option<bool>, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    let bob = member(&mut world, &vault.local, "bob")?;
    world.network(1, false)?;
    filed(&mut world, 1, &vault, 0.0)?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:remove",
        &object(&[("vault", vault.local.clone()), ("user", Value::String(bob))]),
    )?;
    world.settle()?;
    let frames = heard(&mut world, 1, |world| {
        world.network(1, true)?;
        world.settle()
    })?;
    Ok(Some(
        ordered(&frames, "vaults:file", false) == Some(true)
            && !pushed(&frames, "vaults:file", true),
    ))
}

/// Whether a push of `function` went out among `frames`, as a stub or, `whole`, with its values.
fn pushed(frames: &[String], function: &str, whole: bool) -> bool {
    frames.iter().any(|frame| {
        serde_json::from_str::<serde_json::Value>(frame).is_ok_and(|frame| {
            let records = frame["args"][0]["request"]["records"].as_array();
            frame["udfPath"] == "embedded:push"
                && records.into_iter().flatten().any(|record| {
                    record["n"].as_str() == Some(function) && (!whole || record["x"].is_null())
                })
        })
    })
}

/// Bob names a sealed file once the append carrying his record was answered: the push goes out
/// with no append ahead of it.
fn answered(pack: &str, program: &str, dir: &Path) -> Result<Option<bool>, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    repay(&mut world, 1, &vault, "ordered", 2.0)?;
    world.settle()?;
    let frames = heard(&mut world, 1, |world| {
        filed(world, 1, &vault, 0.0)?;
        world.settle()
    })?;
    Ok(Some(
        pushed(&frames, "vaults:file", true) && ordered(&frames, "vaults:file", true).is_none(),
    ))
}

/// What became of Bob's writes: the refused ones his device tells of, the calls his outbox still
/// holds, and whether Alice reads the pay his last one set.
#[derive(Debug, PartialEq, Eq)]
struct Told {
    refused: usize,
    queued: usize,
    landed: bool,
}

/// The pay of every write [`Told`] names as Bob's last.
const LAST: f64 = 7.0;

/// Bob's device relaunched, then what became of his writes, the last to `vault`.
fn told(world: &mut World, vault: &Vault) -> Result<Told, String> {
    world.restart_between(1, true, &|_| Ok(()))?;
    world.settle()?;
    let refused = world.call(1, CallKind::Query, "vaults:refusedPays", &object(&[]))?;
    let refused = refused.as_array().ok_or("no list of refused pays")?.len();
    let mut queued = 0;
    world
        .peer(1)?
        .driven
        .core
        .outbox_calls(&mut |_| queued += 1)
        .map_err(|error| error.to_string())?;
    Ok(Told {
        refused,
        queued,
        landed: landed(world, vault)?,
    })
}

/// Whether Alice reads the pay Bob's last write to `vault` set.
fn landed(world: &mut World, vault: &Vault) -> Result<bool, String> {
    let read = object(&[("secret", vault.secret.clone())]);
    watch(world, 0, PAID, "vaults:secret", &read)?;
    let row = world.call(0, CallKind::Query, "vaults:secret", &read)?;
    let salary = row.get("pay").and_then(|pay| pay.get("salary"));
    Ok(salary == Some(&Value::Float64(LAST)))
}

/// Bob, offline, makes his first sealed write to `vault`, and Alice removes him from it.
fn outed(world: &mut World, vault: &Vault) -> Result<(), String> {
    let bob = member(world, &vault.local, "bob")?;
    world.network(1, false)?;
    repay(world, 1, vault, "ordered", 2.0)?;
    let gone = object(&[("vault", vault.local.clone()), ("user", Value::String(bob))]);
    world.call(0, CallKind::Mutation, "vaults:remove", &gone)?;
    world.settle()
}

/// Bob writes to two vaults offline, and is removed from the first.
fn spaces(pack: &str, program: &str, dir: &Path) -> Result<Told, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let other = opened(&mut world, 1, "other")?;
    let vault = opened(&mut world, 1, "ordered")?;
    let secret = object(&[("secret", vault.secret.clone())]);
    watch(&mut world, 1, PAID + 10, "vaults:secret", &secret)?;
    let named = object(&[("vault", vault.hosted.clone())]);
    watch(&mut world, 1, VAULT + 10, "vaults:named", &named)?;
    let members = object(&[("vault", vault.local.clone())]);
    watch(&mut world, 0, MEMBERS + 10, "vaults:members", &members)?;
    outed(&mut world, &vault)?;
    repay(&mut world, 1, &other, "ordered", LAST)?;
    world.network(1, true)?;
    world.settle()?;
    told(&mut world, &other)
}

/// Bob is removed, reconnects, and is seated again before he writes once more.
fn reseated(pack: &str, program: &str, dir: &Path) -> Result<Told, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    outed(&mut world, &vault)?;
    world.network(1, true)?;
    world.settle()?;
    seated(&mut world, 1, &vault.local)?;
    repay(&mut world, 1, &vault, "ordered", LAST)?;
    world.settle()?;
    told(&mut world, &vault)
}

/// Bob is removed while his first sealed write waits, and his store is emptied with it queued: the
/// replay is refused, and once he is seated again he seals under a key drawn since.
fn emptied(pack: &str, program: &str, dir: &Path) -> Result<Told, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    outed(&mut world, &vault)?;
    world.peer(1)?.driven.unlaid()?;
    world.restart_between(1, true, &|_| Ok(()))?;
    world.settle()?;
    seated(&mut world, 1, &vault.local)?;
    let secret = object(&[("secret", vault.secret.clone())]);
    watch(&mut world, 1, PAID + 10, "vaults:secret", &secret)?;
    let named = object(&[("vault", vault.hosted.clone())]);
    watch(&mut world, 1, VAULT + 10, "vaults:named", &named)?;
    world.settle()?;
    repay(&mut world, 1, &vault, "ordered", LAST)?;
    world.settle()?;
    told(&mut world, &vault)
}

/// Bob's sealed write waits offline as the deployment's state comes to stand under another wire
/// contract, his sender record `filed` by an earlier write or refused `EMBEDDED_PROTOCOL_MISMATCH`
/// ahead of the reset his return begins (docs/spec/sync/reset.md, Refused).
fn reset(pack: &str, program: &str, dir: &Path, filed: bool) -> Result<Told, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    if filed {
        repay(&mut world, 1, &vault, "ordered", 2.0)?;
        world.settle()?;
    }
    world.network(1, false)?;
    repay(&mut world, 1, &vault, "ordered", LAST)?;
    world.socket.rotate()?;
    let frames = heard(&mut world, 1, |world| {
        world.network(1, true)?;
        world.settle()
    })?;
    if filed == mismatched(&frames) {
        return Err(format!(
            "his record's append refused by the reset: {}",
            !filed
        ));
    }
    told(&mut world, &vault)
}

/// Whether an append carrying a sender record was refused `EMBEDDED_PROTOCOL_MISMATCH`.
fn mismatched(frames: &[String]) -> bool {
    let parsed: Vec<serde_json::Value> = frames
        .iter()
        .filter_map(|frame| serde_json::from_str(frame).ok())
        .collect();
    parsed
        .iter()
        .filter(|frame| {
            frame["udfPath"] == "_embedded/keyrings:append"
                && frame["args"][0]["senders"]
                    .as_array()
                    .is_some_and(|senders| !senders.is_empty())
        })
        .any(|append| {
            parsed.iter().any(|frame| {
                frame["type"] == "MutationResponse"
                    && frame["requestId"] == append["requestId"]
                    && frame["result"]
                        .as_str()
                        .is_some_and(|result| result.contains("EMBEDDED_PROTOCOL_MISMATCH"))
            })
        })
}

/// [`reset`], his record refused by it.
fn unfiled(pack: &str, program: &str, dir: &Path) -> Result<Told, String> {
    reset(pack, program, dir, false)
}

/// [`reset`], his record filed before it.
fn refiled(pack: &str, program: &str, dir: &Path) -> Result<Told, String> {
    reset(pack, program, dir, true)
}

/// Bob's first sealed write, its record's append failing untyped until he reconnects.
fn undecided(pack: &str, program: &str, dir: &Path) -> Result<Told, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    world.socket.fail(Some("_embedded/keyrings:append"))?;
    repay(&mut world, 1, &vault, "ordered", LAST)?;
    world.settle()?;
    if landed(&mut world, &vault)? {
        return Err("his write went out ahead of its record".to_owned());
    }
    world.socket.fail(None)?;
    told(&mut world, &vault)
}

/// What Bob's device knows of his filed record as it reconnects.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filed {
    /// It heard the record answered.
    Heard,
    /// The answer was lost with its socket.
    Lost,
    /// It heard the answer, and its store was emptied since.
    Emptied,
}

/// What became of Bob's first sealed write, its record filed before Alice removes him and its push
/// sent after, his device knowing of it what `filed` says.
fn outlasted(pack: &str, program: &str, dir: &Path, filed: Filed) -> Result<Told, String> {
    const APPEND: &str = "_embedded/keyrings:append";
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, "ordered")?;
    let bob = member(&mut world, &vault.local, "bob")?;
    world.socket.withhold(if filed == Filed::Lost {
        APPEND
    } else {
        "embedded:push"
    });
    repay(&mut world, 1, &vault, "ordered", LAST)?;
    world.settle()?;
    if world.socket.withholds() != 1 {
        return Err(format!(
            "{} frames withheld, not one",
            world.socket.withholds()
        ));
    }
    if filed == Filed::Lost {
        world.socket.unheard()?;
    } else {
        world.socket.unread();
    }
    world.network(1, false)?;
    if filed == Filed::Emptied {
        world.peer(1)?.driven.unlaid()?;
        world.restart_between(1, false, &|_| Ok(()))?;
    }
    let gone = object(&[("vault", vault.local.clone()), ("user", Value::String(bob))]);
    world.call(0, CallKind::Mutation, "vaults:remove", &gone)?;
    world.settle()?;
    world.network(1, true)?;
    world.settle()?;
    told(&mut world, &vault)
}

/// Whether Bob's write ends with `filed` as one whose device heard its record answered does
/// ([`outlasted`]), and both.
fn alike(pack: &str, program: &str, dir: &Path, filed: Filed) -> Result<(bool, String), String> {
    let heard = apart(dir, "heard", |dir| {
        outlasted(pack, program, dir, Filed::Heard)
    })?;
    let other = apart(dir, "other", |dir| outlasted(pack, program, dir, filed))?;
    let bound = format!("heard {heard:?}, else {other:?}");
    Ok((heard == other && heard.queued == 0, bound))
}

/// Alice roots a vault online, its `Key` landing, then offline seals a secret to it under a record
/// her store loses with an emptying before its append goes out: the deployment refuses the push
/// `moved`, once, and her device keeps the write as a rejected revision whose sealed pay still
/// opens, sent no more after a relaunch (docs/spec/sync/keys.yaml, Ordered; docs/spec/storage/outbox.md, Seals).
/// Each of its five facts is a gate of its own, named as `run` prints it.
fn unsealed(
    pack: &str,
    program: &str,
    dir: &Path,
) -> Result<[(&'static str, bool, String); 5], String> {
    let mut world = booted(pack, program, dir, &[])?;
    let rooted = object(&[
        ("seats", Value::Float64(1.0)),
        ("count", Value::Float64(0.0)),
    ]);
    let vault = world.call(0, CallKind::Mutation, "vaults:rooted", &rooted)?;
    world.settle()?;
    world.network(0, false)?;
    let secret = world.call(
        0,
        CallKind::Mutation,
        "vaults:entrust",
        &object(&[("vault", vault), ("pay", pay("alice", 4.0))]),
    )?;
    let frames = heard(&mut world, 0, |world| {
        world.relaunched(0, true, &mut |mut driven| {
            driven.unlaid()?;
            driven.relaunch_between(true, &|_| Ok(()))?;
            Ok(driven)
        })?;
        world.settle()
    })?;
    let sent = frames
        .iter()
        .filter(|frame| {
            serde_json::from_str::<serde_json::Value>(frame).is_ok_and(|frame| {
                frame["udfPath"] == "embedded:push"
                    && frame["args"][0]["request"]["record"]["n"].as_str() == Some("vaults:entrust")
            })
        })
        .count();
    let refused = world
        .socket
        .rejected()?
        .into_iter()
        .find(|record| record["path"].as_str() == Some("vaults:entrust"));
    let again = heard(&mut world, 0, |world| {
        world.restart_between(0, true, &|_| Ok(()))?;
        world.settle()
    })?;
    let resent = again.iter().any(|frame| frame.contains("vaults:entrust"));
    let history = world.call(
        0,
        CallKind::Query,
        "vaults:history",
        &object(&[("secret", secret)]),
    )?;
    let kept = match history.get("page") {
        Some(Value::Array(revisions)) => revisions.first().cloned(),
        _ => None,
    };
    let code = kept.as_ref().and_then(super::oracle::rejected);
    let opened = kept
        .as_ref()
        .and_then(|revision| revision.get("value"))
        .and_then(|value| value.get("pay"))
        .and_then(|pay| pay.get("salary"))
        == Some(&Value::Float64(4.0));
    let reason = refused
        .as_ref()
        .and_then(|record| record["reason"].as_str().map(str::to_owned));
    Ok([
        ("its push is sent once", sent == 1, format!("sent {sent}")),
        (
            "the deployment refuses it moved",
            reason.as_deref() == Some("moved"),
            format!("refused {reason:?}"),
        ),
        (
            "its device keeps it a rejected revision",
            code.as_deref() == Some("EMBEDDED_REJECTED"),
            format!("kept {code:?}"),
        ),
        (
            "a relaunch sends it no more",
            !resent,
            format!("resent {resent}"),
        ),
        (
            "its kept sealed pay opens",
            opened,
            format!("pay opens {opened}"),
        ),
    ])
}

/// Prints each of the emptied row's gates; whether all held.
fn unsealed_gates(pack: &str, program: &str, dir: &Path) -> bool {
    let mut pass = true;
    let row = "a write sealed under a record its store lost to an emptying:";
    let played = apart(dir, "unsealed", |dir| unsealed(pack, program, dir));
    let facts = played.unwrap_or_else(|error| {
        [
            "its push is sent once",
            "the deployment refuses it moved",
            "its device keeps it a rejected revision",
            "a relaunch sends it no more",
            "its kept sealed pay opens",
        ]
        .map(|fact| (fact, false, error.clone()))
    });
    for (fact, held, bound) in facts {
        pass &= held;
        let at = u64::from(!held);
        println!(
            "{}",
            gate(
                ITEM,
                &format!("{row} {fact}"),
                "writes",
                (1, 1),
                (at, at),
                &bound,
                held
            )
        );
    }
    pass
}

/// Plays `scenario` in a directory of its own under `dir`, removed after.
pub(super) fn apart<T>(
    dir: &Path,
    name: &str,
    scenario: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let dir = dir.join(name);
    std::fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let played = scenario(&dir);
    std::fs::remove_dir_all(&dir).ok();
    played.map_err(|error| format!("{name}: {error}"))
}

/// One play of the row: whether its push went out after its record's append was answered.
type Scenario = fn(&str, &str, &Path) -> Result<Option<bool>, String>;

/// One play of a refusal's row: what became of the writes.
type Refusal = fn(&str, &str, &Path) -> Result<Told, String>;

/// The rows of what a refused record takes: whether each held.
fn refusals(pack: &str, program: &str, dir: &Path) -> bool {
    let rows: [(&str, &str, Refusal, usize); 6] = [
        (
            "spaces",
            "a member removed from one vault while his first sealed write to it waited hears that write refused, and his write to another vault behind it lands",
            spaces,
            1,
        ),
        (
            "reseated",
            "a member removed while his first sealed write waited, then seated again, hears that write refused, and his next one lands",
            reseated,
            1,
        ),
        (
            "emptied",
            "a member removed while his first sealed write waited, his store emptied, then seated again, hears that write refused once, and his next one lands",
            emptied,
            1,
        ),
        (
            "undecided",
            "a first sealed write whose record's append failed untyped waits, and lands once the append is answered",
            undecided,
            0,
        ),
        (
            "reset",
            "a first sealed write whose record a reset refused is not refused with it, and lands and opens once the reset ends",
            unfiled,
            0,
        ),
        (
            "refiled",
            "a sealed write waiting as a reset begins, its record filed before, lands and opens once the reset ends",
            refiled,
            0,
        ),
    ];
    let mut pass = true;
    for (name, row, scenario, refused) in rows {
        let expected = Told {
            refused,
            queued: 0,
            landed: true,
        };
        let (held, bound) = match apart(dir, name, |dir| scenario(pack, program, dir)) {
            Ok(told) => (told == expected, format!("{told:?}")),
            Err(error) => (false, error),
        };
        pass &= held;
        let at = u64::from(!held);
        println!(
            "{}",
            gate(ITEM, row, "writers misled", (1, 1), (at, at), &bound, held)
        );
    }
    pass
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale ordered <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    storage::PHASES.get_or_init(|| (entered, left));
    let dir = scratch(args.get(2), "ordered");
    let scenarios: [(&str, &str, Scenario); 5] = [
        (
            "first",
            "a member's first sealed write is pushed only once its record's append is answered",
            first,
        ),
        (
            "rekeyed",
            "a write right after a re-key is pushed only once its new record's append is answered",
            rekeyed,
        ),
        (
            "relaunched",
            "a write drawn offline and relaunched is pushed only once its record's append is answered",
            relaunched,
        ),
        (
            "file",
            "a write naming a sealed file whose record the deployment refuses is pushed only once that is answered, and as a stub",
            file,
        ),
        (
            "answered",
            "a write naming a sealed file after its record's append was answered is pushed with no append ahead",
            answered,
        ),
    ];
    let mut pass = true;
    for (name, row, scenario) in scenarios {
        let played = apart(&dir, name, |dir| scenario(pack, program, dir));
        let (held, bound) = match played {
            Ok(Some(after)) => (after, format!("held: {after}")),
            Ok(None) => (false, "no push or no record append heard".to_owned()),
            Err(error) => (false, error),
        };
        pass &= held;
        let at = u64::from(!held);
        println!(
            "{}",
            gate(ITEM, row, "pushes ahead", (1, 1), (at, at), &bound, held)
        );
    }
    pass &= refusals(pack, program, &dir);
    for (row, filed) in [
        (
            "a sealed write whose filed record's answer was lost, its author removed since, ends as one whose answer was heard",
            Filed::Lost,
        ),
        (
            "a sealed write whose record was filed, its author removed and his store emptied since, ends as one whose store stands",
            Filed::Emptied,
        ),
    ] {
        let (held, bound) =
            alike(pack, program, &dir, filed).unwrap_or_else(|error| (false, error));
        pass &= held;
        let at = u64::from(!held);
        println!(
            "{}",
            gate(ITEM, row, "writers misled", (1, 1), (at, at), &bound, held)
        );
    }
    let row = "a push sealing nothing reads no sender record to decide its order";
    let (at, bound, held) = match apart(&dir, "plain", |dir| plain(pack, program, dir)) {
        Ok((plain, sealed)) => (
            plain,
            format!("= 0, beside {sealed} for Bob's first sealed write"),
            plain == 0 && sealed > 0,
        ),
        Err(error) => (u64::MAX, error, false),
    };
    pass &= held;
    println!(
        "{}",
        gate(
            ITEM,
            row,
            "order reads a plain push",
            (1, 1),
            (at, at),
            &bound,
            held
        )
    );
    pass &= unsealed_gates(pack, program, &dir);
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
