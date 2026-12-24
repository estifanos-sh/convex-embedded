//! `authored <bench pack> <socket> [dir]`: an author reads his own refused sealed write after his
//! store was emptied (docs/spec/storage/outbox.md, Seals; docs/spec/mutations/revisions.yaml, Kept;
//! `lean/Embedded/Rode.lean`, Own), over the bench application's deployment in process as
//! `paired.rs` plays it. Alice creates a sealed vault and Bob seats himself. Each case leaves one
//! refused sealed write whose keyring no answer gives its author again, then empties his store:
//!
//! - removed: Bob's write waits offline while Alice removes him.
//! - unsent: the same with Bob's first sealed write, its sender record unfiled as he is removed.
//! - deleted: Bob's write is refused, and Alice deletes the vault later.
//! - created: the application refuses Alice's creation of another vault, so its root is never filed.
//! - reclaimed: Alice's creation is saved, and a copy of her device, its store and seed as they were
//!   when she made it, sends it again and is refused `EMBEDDED_REPLAY_RECLAIMED`
//!   (docs/spec/mutations/admission.yaml, Clone). Bob then removes her. She holds another refused
//!   write too, of a row whose pay is Bob's, which must stay an envelope once her store is emptied:
//!   nothing her outbox keeps may open his words.
//! - cleared: as removed, Bob clearing his data while his write waits
//!   (docs/spec/sync/auth/partitions.yaml, Clear), and with it a write of the row while its pay was
//!   Alice's.
//! - moved: as deleted, his revision moved to a kept file before the emptying
//!   (docs/spec/storage/outbox.md, Kept).
//!
//! Each case's control opens the app again with its store kept. Whatever a read opens, it settles: a
//! value no key the deployment gives will open is answered as its envelope
//! (docs/spec/sync/sealer.yaml, Asked). A keyring read still unanswered as its account signs out is
//! none of the next account's, nor is an answer held for it (docs/spec/sync/sealer.yaml, Withheld).

use std::path::Path;
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::Value;

use super::copied::backup;
use super::forged::sealed;
use super::ordered::{
    Vault, apart, booted, member, opened, pay, repay, seated, stock, text, watch,
};
use super::{Peer, World, object, request, token};
use crate::scale::scratch;

const ITEM: &str = "core own words";
const RUN: &str = "authored";
/// The run the deployment flagged, whose calls it refuses.
const FLAGGED: &str = "authored-flagged";
/// The salary of every refused pay, which no filed one holds.
const SALARY: f64 = 7.0;
const RECLAIMED: &str = "EMBEDDED_REPLAY_RECLAIMED";
/// A device's watch of the secret, which discloses the row its write patches.
const PAID: u32 = 9_201;
/// The remover's watch of the vault's memberships, so its own run deletes the row it reads
/// (docs/spec/sync/keys.yaml, Removed).
const MEMBERS: u32 = 9_203;
/// A device's watch of the vault, which discloses the audience its write names.
const VAULT: u32 = 9_202;
/// A member's watch of the vault's memos.
const MEMOS: u32 = 9_204;
/// The rows of an account that signed in while another's keyring reads were unanswered.
const SWITCHED: [(&str, &str); 2] = [
    (
        "an account signed in while another's keyring reads were unanswered sends none of them",
        "reads",
    ),
    (
        "a query's answer held for another account's keys is never shown once that account signed out",
        "rows shown",
    ),
];
/// The kind of the record a commit carries kept items in (docs/spec/storage/outbox.md, Records).
const ITEMS: u8 = 0x09;
/// The writes that may pass before the outbox's compaction, and the bytes of each.
const WRITES: usize = 64;
const WRITTEN: usize = 24 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Removed,
    Unsent,
    Deleted,
    Created,
    Reclaimed,
    Cleared,
    Moved,
}

impl Case {
    const ALL: [(Self, &'static str, &'static str); 7] = [
        (
            Self::Removed,
            "removed",
            "a member removed while his sealed write waited reads it on its refused revision",
        ),
        (
            Self::Unsent,
            "unsent",
            "a member removed while his first sealed write waited, its sender record never filed, hears it refused and reads it on its refused revision",
        ),
        (
            Self::Deleted,
            "deleted",
            "a member whose sealed write was refused, its vault deleted since, reads it on its refused revision",
        ),
        (
            Self::Created,
            "created",
            "the creator of a sealed vault the application refused reads what she wrote in it on its refused revision",
        ),
        (
            Self::Reclaimed,
            "reclaimed",
            "the creator of a sealed vault saved but refused EMBEDDED_REPLAY_RECLAIMED, removed from it since, reads what she wrote on its refused revision and, once emptied, no other member's words",
        ),
        (
            Self::Cleared,
            "cleared",
            "a member who cleared his data while his sealed write waited, removed since, reads it on its refused revision",
        ),
        (
            Self::Moved,
            "moved",
            "a member whose refused revision moved to a kept file, its vault deleted since, reads his sealed write on it",
        ),
    ];

    /// Leaves the case's refused writes: the device that made them.
    fn play(self, world: &mut World, vault: &Vault, dir: &Path) -> Result<usize, String> {
        match self {
            Self::Removed | Self::Unsent | Self::Cleared => {
                if self != Self::Unsent {
                    repay(world, 1, vault, RUN, 2.0)?;
                    world.settle()?;
                }
                if self == Self::Cleared {
                    repay(world, 0, vault, RUN, 3.0)?;
                    world.settle()?;
                }
                world.network(1, false)?;
                if self == Self::Cleared {
                    renumber(world, 1, &vault.secret)?;
                }
                repay(world, 1, vault, FLAGGED, SALARY)?;
                if self == Self::Cleared {
                    let peer = world.peer_mut(1)?;
                    let call = peer.driven.next_call();
                    peer.driven.drive(vec![CoreInput::Reset { call }])?;
                    world.settle()?;
                }
                remove(world, 0, (&vault.local, &vault.local), "bob")?;
                world.network(1, true)?;
                Ok(1)
            }
            Self::Deleted | Self::Moved => {
                repay(world, 1, vault, FLAGGED, SALARY)?;
                if self == Self::Moved {
                    shelved(world, 1)?;
                }
                let razed = object(&[("vault", vault.local.clone())]);
                world.call(0, CallKind::Mutation, "vaults:raze", &razed)?;
                world.settle()?;
                Ok(1)
            }
            Self::Created => {
                world.call(
                    0,
                    CallKind::Mutation,
                    "vaults:createFlagged",
                    &made(FLAGGED),
                )?;
                world.settle()?;
                Ok(0)
            }
            Self::Reclaimed => reclaimed(world, dir),
        }
    }
}

fn made(run: &str) -> Value {
    object(&[
        ("run", Value::String(run.to_owned())),
        ("pay", pay("alice", SALARY)),
    ])
}

/// Device `at` makes a write the deployment refuses of `secret`, whose pay another member sealed.
fn renumber(world: &mut World, at: usize, secret: &Value) -> Result<(), String> {
    let numbered = object(&[
        ("secret", secret.clone()),
        ("n", Value::Float64(1.0)),
        ("run", Value::String(FLAGGED.to_owned())),
    ]);
    world
        .call(at, CallKind::Mutation, "vaults:renumber", &numbered)
        .map(drop)
}

/// Device `at` removes `name` from the vault it names `named` and Alice's device `local`.
fn remove(
    world: &mut World,
    at: usize,
    (local, named): (&Value, &Value),
    name: &str,
) -> Result<(), String> {
    let user = Value::String(member(world, local, name)?);
    let gone = object(&[("vault", named.clone()), ("user", user)]);
    world.call(at, CallKind::Mutation, "vaults:remove", &gone)?;
    world.settle()
}

/// [`Case::Reclaimed`]'s two refused writes, made on a backup of Alice's store: its device.
fn reclaimed(world: &mut World, dir: &Path) -> Result<usize, String> {
    world.network(0, false)?;
    let created = world.call(0, CallKind::Mutation, "vaults:create", &made(RUN))?;
    let copy = dir.join("copy");
    world.restart_between(0, false, &|db| backup(db, &copy))?;
    let seeds = world
        .peers
        .first()
        .map(|alice| (alice.slots.clone(), alice.markers.clone()))
        .ok_or("no alice")?;
    world.network(0, true)?;
    let vault = Value::String(text(&created, "vault")?);
    let secret = Value::String(text(&created, "secret")?);
    seated(world, 1, &vault)?;
    let vault = Vault {
        hosted: filed(world, "vaults", &vault)?,
        local: vault,
        secret,
    };
    let shown = object(&[("vault", vault.hosted.clone())]);
    watch(world, 1, VAULT, "vaults:named", &shown)?;
    let paid = object(&[
        ("vault", vault.hosted.clone()),
        ("count", Value::Float64(1.0)),
        ("pay", pay("bob", 2.0)),
    ]);
    world.call(1, CallKind::Mutation, "vaults:stock", &paid)?;
    world.settle()?;
    let own = filed(world, "secrets", &vault.secret)?;
    let bobs = world
        .socket
        .rows("secrets")?
        .into_iter()
        .filter(|row| row["vault"].as_str() == vault.hosted.as_str())
        .find_map(|row| {
            row["_id"]
                .as_str()
                .map(|id| Value::String(id.to_owned()))
                .filter(|id| *id != own)
        })
        .ok_or("the deployment holds no secret of bob's")?;
    // Each a push past the creation's, so the deployment lets the creation's receipt go.
    for _ in 0..2 {
        stock(world, &vault.local, 1.0, 1.0)?;
        world.settle()?;
    }
    let alice = world.peers.first().ok_or("no alice")?;
    let mut second = Peer::new("alice", 3, alice.driven.copy(&copy.join("device.db"))?);
    (second.slots, second.markers) = seeds;
    second.boot()?;
    world.peers.push(second);
    let at = world.peers.len() - 1;
    world.network(at, true)?;
    watch(
        world,
        at,
        PAID,
        "vaults:secret",
        &object(&[("secret", bobs.clone())]),
    )?;
    renumber(world, at, &bobs)?;
    world.settle()?;
    watch(world, 1, MEMBERS, "vaults:members", &shown)?;
    remove(world, 1, (&vault.local, &vault.hosted), "alice")?;
    Ok(at)
}

/// The id the deployment files `table`'s row of lineage `local` under.
fn filed(world: &mut World, table: &str, local: &Value) -> Result<Value, String> {
    world
        .socket
        .rows(table)?
        .into_iter()
        .find(|row| row["embedded"]["lineage"].as_str() == local.as_str())
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or_else(|| format!("the deployment holds no such row of {table}"))
}

/// Device `at` writes until its outbox's compaction moved every kept item to a kept file.
fn shelved(world: &mut World, at: usize) -> Result<(), String> {
    let note = world.call(at, CallKind::Mutation, "notes:create", &object(&[]))?;
    for turn in 0..WRITES {
        let anatomy = world
            .peer(at)?
            .driven
            .core
            .outbox_anatomy()
            .map_err(|error| error.to_string())?;
        if turn > 0 && !anatomy.kinds.contains_key(&ITEMS) {
            return Ok(());
        }
        let run = format!("{turn}").repeat(WRITTEN);
        let written = object(&[("id", note.clone()), ("run", Value::String(run))]);
        world.call(at, CallKind::Mutation, "notes:rerun", &written)?;
        world.settle()?;
    }
    Err("no compaction moved the refused revision to a kept file".to_owned())
}

/// The pays on a device's refused revisions.
#[derive(Debug, Default)]
struct Words {
    /// His own refused pay, opened.
    own: usize,
    /// Any other pay opened, another member's words.
    others: usize,
    /// Pays left as envelopes.
    sealed: usize,
    /// The calls his outbox still holds unanswered.
    queued: usize,
    codes: Vec<String>,
}

fn words(world: &mut World, at: usize) -> Result<Words, String> {
    let refused = world.call(at, CallKind::Query, "vaults:refusedPays", &object(&[]))?;
    let mut words = Words::default();
    for each in refused
        .as_array()
        .ok_or("vaults:refusedPays answered no list")?
    {
        words.codes.push(text(each, "code")?);
        let args = each.get("call").and_then(|data| data.get("args"));
        let pay = each.get("row").or(args).and_then(|held| held.get("pay"));
        match pay.and_then(|pay| pay.get("salary")) {
            Some(salary) if *salary == Value::Float64(SALARY) => words.own += 1,
            Some(_) => words.others += 1,
            None => words.sealed += 1,
        }
    }
    world
        .peer(at)?
        .driven
        .core
        .outbox_calls(&mut |_| words.queued += 1)
        .map_err(|error| error.to_string())?;
    Ok(words)
}

/// What the author of `case`'s refused write reads once his store is `emptied`, or only opened
/// again.
fn read(
    (pack, program): (&str, &str),
    dir: &Path,
    case: Case,
    emptied: bool,
) -> Result<Words, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let ran = (|| {
        let vault = opened(&mut world, 1, RUN)?;
        let flag = serde_json::json!({ "run": FLAGGED });
        world.socket.write("notes:flag", &flag)?;
        world.settle()?;
        let at = case.play(&mut world, &vault, dir)?;
        if emptied {
            world.peer(at)?.driven.unlaid()?;
        }
        world.restart_between(at, true, &|_| Ok(()))?;
        world.settle()?;
        words(&mut world, at)
    })();
    world.socket.close();
    ran
}

/// The keyring reads of `vault` in `message`, a frame a device sends: each named by its keyring's
/// root or by its row.
fn asks(message: &str, vault: &[&str]) -> (usize, usize) {
    let Ok(frame) = serde_json::from_str::<serde_json::Value>(message) else {
        return (0, 0);
    };
    let reads: Vec<String> = frame["modifications"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|asked| asked["udfPath"] == "_embedded/keyrings:reads")
        .map(|asked| asked["args"].to_string())
        .collect();
    let named = |read: &&String| vault.iter().any(|name| read.contains(name));
    (reads.iter().filter(named).count(), reads.len())
}

/// What a device did for the account that signed in while another's keyring reads were unanswered.
struct Switched {
    /// The keyring reads it sent once she stood, of the other's vault and in all.
    theirs: usize,
    asked: usize,
    /// The other's rows its watch was handed once he signed out.
    shown: usize,
}

/// Bob's provider given `account`'s token, or signed out where empty.
fn sourced(world: &mut World, account: String) -> Result<(), String> {
    let peer = world.peer_mut(1)?;
    let source = !account.is_empty();
    peer.token = account;
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Auth {
        call,
        provider: peer.provider,
        source,
        fresh: true,
    }])
}

/// Bob's store emptied and his device relaunched, it asks the vault's keyring to open the memos he
/// watches, which only its members may list; he signs out before any answer, and Carol, who is no
/// member, signs in on his device, the watch still open (docs/spec/sync/sealer.yaml, Withheld).
fn switched(pack: &str, program: &str, dir: &Path) -> Result<Switched, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let ran = (|| {
        let vault = opened(&mut world, 1, RUN)?;
        let id = |id: &Value| id.as_str().map(str::to_owned).ok_or("no vault id");
        let (local, hosted) = (id(&vault.local)?, id(&vault.hosted)?);
        sealed(&mut world, &local, (0.0, RUN))?;
        let root = world
            .socket
            .rows("keyrings")?
            .into_iter()
            .find(|row| row["row"] == local || row["row"] == hosted)
            .and_then(|row| row["root"].as_str().map(str::to_owned))
            .ok_or("no keyring of the vault")?;
        let names = [local.as_str(), hosted.as_str(), root.as_str()];
        world.peer(1)?.driven.unlaid()?;
        world.relaunched(1, true, &mut |mut driven| {
            driven.relaunch_between(true, &|_| Ok(()))?;
            Ok(driven)
        })?;
        let memos = object(&[("vault", vault.hosted)]);
        let peer = world.peer_mut(1)?;
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Watch {
            watch: MEMOS,
            provider,
            request: request(CallKind::Query, "vaults:memos", &memos),
            hosted: true,
        }])?;
        let pending = |world: &World| -> Result<bool, String> {
            Ok(world.peer(1)?.driven.wire.iter().any(|effect| {
                matches!(effect, CoreEffect::Send { message, .. } if asks(message, &names).0 > 0)
            }))
        };
        while !pending(&world)? {
            if !world.serve(1)? {
                return Err("Bob's device never asked the vault's keyring".to_owned());
            }
        }
        world.socket.hearing = Some(world.peer(1)?.session);
        world.socket.heard = Some(Vec::new());
        world.peer_mut(1)?.driven.published = Some(Vec::new());
        sourced(&mut world, String::new())?;
        sourced(&mut world, token("carol"))?;
        world.settle()?;
        let frames = world.socket.heard.take().unwrap_or_default();
        let carol = token("carol");
        let stood = frames
            .iter()
            .position(|frame| frame.contains("\"Authenticate\"") && frame.contains(&carol))
            .ok_or("Carol never stood")?;
        let (theirs, asked) = frames[stood..]
            .iter()
            .map(|frame| asks(frame, &names))
            .fold((0, 0), |(own, all), (named, asked)| {
                (own + named, all + asked)
            });
        let published = world.peer_mut(1)?.driven.published.take();
        let shown = published
            .into_iter()
            .flatten()
            .filter(|each| each.subscribers.contains(&MEMOS))
            .filter_map(|each| match each.answer {
                Some(CoreAnswer::Returned { value }) => Value::decode(&value).ok(),
                _ => None,
            })
            .filter_map(|value| value.as_array().map(<[Value]>::len))
            .sum();
        Ok(Switched {
            theirs,
            asked,
            shown,
        })
    })();
    world.socket.close();
    ran
}

/// Bob's device, signed out and offline, watches the vault's secret from its store, whose pay no key
/// opens there, and he signs in online with the watch still open: the salaries it shows him, the
/// deployment's answer the same for both.
fn returned(pack: &str, program: &str, dir: &Path) -> Result<usize, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let ran = (|| {
        let vault = opened(&mut world, 1, RUN)?;
        repay(&mut world, 0, &vault, RUN, SALARY)?;
        world.settle()?;
        let peer = world.peer_mut(1)?;
        let bob = std::mem::take(&mut peer.token);
        sourced(&mut world, String::new())?;
        world.settle()?;
        let secret = object(&[("secret", vault.secret)]);
        watch(&mut world, 1, PAID, "vaults:secret", &secret)?;
        world.restart_between(1, false, &|_| Ok(()))?;
        world.peer_mut(1)?.driven.published = Some(Vec::new());
        watch(&mut world, 1, PAID, "vaults:secret", &secret)?;
        let peer = world.peer_mut(1)?;
        peer.online = true;
        peer.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        sourced(&mut world, bob)?;
        world.settle()?;
        let published = world.peer_mut(1)?.driven.published.take();
        Ok(published
            .into_iter()
            .flatten()
            .filter(|each| each.subscribers.contains(&PAID))
            .filter_map(|each| match each.answer {
                Some(CoreAnswer::Returned { value }) => Value::decode(&value).ok(),
                _ => None,
            })
            .filter(|row| {
                let pay = row.get("pay").and_then(|pay| pay.get("salary"));
                pay == Some(&Value::Float64(SALARY))
            })
            .count())
    })();
    world.socket.close();
    ran
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale authored <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "authored");
    let mut pass = true;
    for (case, name, row) in Case::ALL {
        for (emptied, state) in [(true, "his store emptied"), (false, "his store kept")] {
            let (held, settled, bound) = match apart(&dir, &format!("{name}-{emptied}"), |dir| {
                read((pack, program), dir, case, emptied)
            }) {
                Ok(words) => {
                    let whole = words.own > 0
                        && (!emptied || words.others == 0)
                        && (case != Case::Reclaimed
                            || (!emptied || words.sealed > 0)
                                && words.codes.iter().any(|code| code == RECLAIMED));
                    (whole, true, format!("{words:?}"))
                }
                Err(error) => (false, false, error),
            };
            let rows = [
                (format!("{row}, {state}"), "authors", held),
                (
                    format!("the read settles where {row}, {state}"),
                    "reads",
                    settled,
                ),
            ];
            for (row, unit, held) in rows {
                pass &= held;
                let at = u64::from(!held);
                println!("{}", gate(ITEM, &row, unit, (1, 1), (at, at), &bound, held));
            }
        }
    }
    let rows = match apart(&dir, "switched", |dir| switched(pack, program, dir)) {
        Ok(Switched {
            theirs,
            asked,
            shown,
        }) => {
            let bound = format!("= 0, beside {asked} of its own");
            [
                (theirs, bound, theirs == 0 && asked > 0),
                (shown, "= 0".to_owned(), shown == 0),
            ]
        }
        Err(error) => [
            (usize::MAX, error.clone(), false),
            (usize::MAX, error, false),
        ],
    };
    for ((at, bound, held), (row, unit)) in rows.into_iter().zip(SWITCHED) {
        pass &= held;
        let at = at as u64;
        println!("{}", gate(ITEM, row, unit, (1, 1), (at, at), &bound, held));
    }
    let row = "a watch whose sealed answer nobody signed in could open shows it opened once a member signs in";
    let (at, bound, held) = match apart(&dir, "returned", |dir| returned(pack, program, dir)) {
        Ok(shown) => (shown as u64, ">= 1".to_owned(), shown > 0),
        Err(error) => (0, error, false),
    };
    pass &= held;
    println!(
        "{}",
        gate(ITEM, row, "publications", (1, 1), (at, at), &bound, held)
    );
    std::fs::remove_dir_all(&dir).ok();
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
