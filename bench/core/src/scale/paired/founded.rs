//! `founded <notes pack> <pack> <socket> [dir]`: a private space created while its creator's keys
//! load (docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Unkeyed;
//! `lean/Embedded/Rode.lean`, Kept).
//!
//! - The space, a proposed rule change: today a creation's sealed argument is laid as a stand-in
//!   while its keys load, since its audience is the row the call inserts (docs/spec/fields/sealed.yaml,
//!   Laid), so its rerun is refused. Alice's network drops and returns, and before her keys answer again
//!   she creates a private space in the notes demo (`spaces:create`), its name sealed: the call
//!   parks. Her app is killed and opened again, and her keys land. The deployment holds the space
//!   once, its keyring orders its first `Key` right after its root, and Alice invites Bob by link, adds him
//!   (`members:create`), and Bob opens the space and reads its name (docs/spec/sync/keys.yaml,
//!   Borne, Added; docs/spec/storage/outbox.md, Parked).
//! - First: a new account's first device, straight after its user signs up, creates a private space
//!   before its account's root is appended (docs/spec/sync/keys.yaml, Recovery): online, the call
//!   waits in memory, its caller unanswered, and runs again once the root's append is answered
//!   (docs/spec/fields/sealed.yaml, Unkeyed): the caller hears the space's id and the deployment
//!   holds it once, its keyring ordering its first `Key` right after its root.
//! - Unreached: the same call with the device's link lost before the root's append is answered:
//!   the wait ends on the socket's event and the caller hears `EMBEDDED_UNHELD`, nothing laid, so
//!   once the link returns the deployment holds no space of it (docs/spec/fields/sealed.yaml,
//!   Unkeyed; principles.Events).
//! - Refused: the First call where the deployment refuses the account root's append: that refusal
//!   ends the wait, the caller hearing a refusal with its code, and no space lands, so no call
//!   waits on an append that will never be answered (docs/spec/sync/keys.yaml, Unlocked;
//!   docs/spec/fields/sealed.yaml, Unkeyed; principles.Events).
//! - Twice: two first devices of one new user each create a private space before either's
//!   account root append is answered. The deployment admits one first root of a user
//!   (docs/spec/sync/keys.yaml, Appended), so it holds one account keyring of the user, and the
//!   losing device stands locked under the winner's root, its creation waiting
//!   (docs/spec/sync/keys.yaml, Unlocked): once the winner approves it, its creation lands and both
//!   devices read both spaces by name, so the loser loses nothing. With two keyrings, each space
//!   the other device reads only as its envelope is reported, measuring what two roots cost.
//! - Resumed: bob's locked second device starts him over by an invite link offline and is killed
//!   before the root's append is sent; reopened online, its start-over replaces the root it
//!   showed when he started over, so the deployment holds his first root and that one start-over
//!   (docs/spec/sync/keys.yaml, Unlock, Appended).
//! - Raced: the same, with his third device starting him over before the second reopens: the
//!   second's stale start-over is refused and ends, never replacing a root it did not choose, and
//!   it stands locked; its retry of the same invite then answers, starting him over from the root
//!   it shows and joining him by the invite (docs/spec/sync/keys.yaml, Unlock, Unlocked, Invited).
//! - Retried: the same, retrying the invite once the deployment handed its escrow and while the
//!   stale start-over's append is unanswered: the retry answers, starting him over from the root
//!   it shows, its caller never hearing the stale refusal, and the escrow handed before it files
//!   his join (docs/spec/sync/keys.yaml, Unlock, Invited).
//! - Owed: alice adds bob to a private space and unlocks his fingerprint, and her device is killed
//!   once that unlock is answered and before the Add it owes him lands, her frames answered one at
//!   a time under her own session: once it reopens, bob opens the space by name
//!   (docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Owes).
//! - Removed: alice's first device owes bob's `Add` when her second device removes it from her
//!   account (`keys.remove`): once it learns of its removal it appends nothing, and alice's trust
//!   of bob there is refused (docs/spec/sync/keys.yaml, Leave, Anchored).
//! - Spent: bob joins alice's space by her link through the application's join (`spaces:join`),
//!   and she removes him and invites again. Read as bob by another client under that link, the
//!   deployment answers no entry past his `Remove` and no recipient of a generation
//!   (docs/spec/sync/keys.yaml, Invited, Appended), nor the escrow, and a second link opens to him.
//! - Entered: bob's join is ordered as his app is killed, its answer lost: reopened, his device
//!   opens the space, and so does a second device of his that opens the link
//!   (docs/spec/sync/keys.yaml, Invited, Join).
//! - Ended: the same with bob removed before his app opens again: his join ends unanswered by the
//!   escrow, and a second link opens to him.
//! - Returned: bob, removed, joins again by a second link on the same device.
//! - Dead: the demo's own reads of an invite (`invites:get`, `invites:members`) answer bob, joined
//!   by the link and then removed, as they answer a link that never existed.
//! - Minted: the same under a link bob mints, alice having added him herself and he holding her
//!   fingerprint; before his removal the link opens the log to carol, who is in no space.
//! - Heard: a second device of Bob's, in the bench application, holds no key of his account, its
//!   keys `locked` (docs/spec/sync/keys.yaml, Unlocked). It creates a sealed vault (`vaults:create`)
//!   while its keys load, and goes offline with its app alive: the call waits, its caller
//!   unanswered, and the device keeps no revision of it (docs/spec/runtime/kernel.yaml, Loaded).
//! - Halted, a proposed rule change: the same with the app killed and opened offline, its keys still
//!   held by no device of its own. Today its rerun meets the stand-in its sealed pay was laid as
//!   (docs/spec/fields/sealed.yaml, Laid) and refuses it `EMBEDDED_UNHELD`, keeping a `rejected`
//!   revision whose pay is null; proposed, it waits as with the app alive (principles.NoLoss).
//! - Bare: offline, alice creates a sealed vault in the bench application by a run that seals
//!   nothing (`vaults:rooted`), then writes a sealed pay into it, and her store is emptied before
//!   either is pushed. Once online one keyed keyring roots the vault and she opens the pay
//!   (docs/spec/sync/keys.yaml, Borne; docs/spec/storage/outbox.md, Seals;
//!   `lean/Embedded/Rode.lean`, Kept). Reopened is its control: the same with her store kept.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Stand};
use seal::Invitation;
use value::Value;

use super::parked::{booted, text};
use super::{Driven, Peer, Socket, URL, World, object, paginated, request, token};

const SPACE: &str = "proposed, changing fields/sealed.yaml, Laid: a private space created while its creator's keys load, its app killed and opened again, is held once by the deployment once the keys land, its root carrying its first Key, and a member added after opens it (runtime/kernel.yaml, Loaded; sync/keys.yaml, Borne, Added; storage/outbox.md, Parked; principles.NoLoss)";
const FIRST: &str = "a private space created on a new account's first device straight after its user signs up, before the account's root is appended, waits in memory while the deployment can answer and runs again once the root's append is answered: its caller hears no answer before then and the space's id after, and the deployment holds the space once, its keyring ordering its first Key right after its root (fields/sealed.yaml, Unkeyed; sync/keys.yaml, Recovery, Borne)";
const UNREACHED: &str = "the same call with the device's link lost before the account's root append is answered: the caller hears EMBEDDED_UNHELD at the socket's event, nothing laid, and once the link returns the deployment holds no space of it (fields/sealed.yaml, Unkeyed; principles.Events)";
const REFUSED: &str = "the first call where the deployment refuses the account root's append: that refusal ends the wait, its caller hearing a refusal with its code, and no space lands (sync/keys.yaml, Unlocked; fields/sealed.yaml, Unkeyed; principles.Events)";
const TWICE: &str = "two first devices of one new user each create a private space before either's account root append is answered: the deployment holds one account keyring of the user, the losing device stands locked under the winner's root with its creation waiting, and once the winner approves it its creation lands, both devices reading both spaces by name (sync/keys.yaml, Appended, Unlocked, Trusted; lean/Embedded/OneRoot.lean, chain_inv)";
const RESUMED: &str = "bob's locked second device starts him over by an invite link while offline and is killed before its root's append is sent: reopened online, its start-over replaces the root it showed when he started over, so the deployment holds his first root and that one start-over (sync/keys.yaml, Unlock, Appended; lean/Embedded/OneRoot.lean, redraw)";
const RACED: &str = "the same, with bob's third device starting him over online before the second is reopened: the second's start-over, replacing a root no longer his newest, is refused and ends, never replacing the third's root it did not choose, and the second stands locked, and its retry of the same invite then answers once its device runs the application's join, starting him over from the root it shows and joining him by that invite, so it reads alice's space by name (sync/keys.yaml, Unlock, Appended, Unlocked, Invited; lean/Embedded/OneRoot.lean, redraw, retry_admitted)";
const RETRIED: &str = "the same, with the second device retrying the same invite once the deployment handed it the invite's escrow and while its stale start-over's append is unanswered: the retry answers once its device runs the application's join, starting him over from the root it shows, its caller never hearing the stale one's refusal, and the escrow handed before it files his join, so it reads alice's space by name (sync/keys.yaml, Unlock, Appended, Invited; lean/Embedded/OneRoot.lean, retry_admitted, escrow_stays)";
const OWED: &str = "alice adds bob to her private space and unlocks his fingerprint, and her device is killed once that unlock is answered and before the Add it owes him lands: once her device reopens the Add lands and bob opens the space by name (sync/keys.yaml, Added, Trusted; sync/sealer.yaml, Owes; lean/Embedded/Rode.lean, owed_ends)";
const REMOVED: &str = "alice's first device owes bob's Add when her second device removes it from her account: once it learns of its removal it appends nothing, refusing alice's trust of bob (sync/keys.yaml, Leave, Anchored; lean/Embedded/Rode.lean, owed_leaves)";
const SPENT: &str = "a member who joined a space, shared or private, by its link through the application's join, and whom its owner removes, reads nothing of the space's log past his removal under that link, nor who a generation wraps to, nor the link's escrow: the deployment answers him as one naming no link, the log through his Remove, and a second link opens to him while the first stays shut (sync/keys.yaml, Invited, Appended)";
const MINTED: &str = "a member the owner added to a space, shared or private, who mints a link of his own and is then removed reads nothing of the space's log past his removal under his link, nor who a generation wraps to: the deployment answers him as one naming no link, the log through his Remove (sync/keys.yaml, Invited, Appended)";
const ENTERED: &str = "a join by a space's link, shared or private, ordered as the joiner's app is killed before it hears so: reopened, his device is in by his seat and reads the space by name, and a second device of his that opens the link is told the space admits him already and reads it by name (sync/keys.yaml, Invited, Join)";
const ENDED: &str = "the same join, the joiner removed before his app is opened again: his device is answered no escrow, its join ends, and a second link opens to him while the first stays shut (sync/keys.yaml, Invited, Join)";
const DEAD: &str = "the notes demo answers whoever joined by a link, still in the space or removed from it, as it answers a link that never existed: no invite, and no list of who is in the space, his join having answered the space he opens as a member (sync/keys.yaml, Invited)";
const RETURNED: &str = "a member removed from a space, shared or private, joins it again by a second link on the device he first joined on: the deployment takes his join and he reads the space by name (sync/keys.yaml, Invited, Admitted; sync/push.yaml, Answered)";
const HEARD: &str = "a sealed vault created while its keys load on a device holding no key of its account, locked, which then goes offline with its app alive: the call waits, its caller unanswered, its outbox holding it once with its run, and the device keeps no revision of it, and no vault lands (runtime/kernel.yaml, Loaded; storage/outbox.md, Parked; mutations/revisions.yaml, Called)";
const HALTED: &str = "proposed, changing fields/sealed.yaml, Laid: the same call with its app killed and opened offline still waits as it waited with the app alive, for a relaunch moves no fact it waits on, its outbox holding it once with its run and its sealed pay as an envelope its rerun can open, never a stand-in, which would lose the pay the user gave (runtime/kernel.yaml, Loaded; storage/outbox.md, Parked; principles.NoLoss)";
const BARE: &str = "a sealed vault created offline by a run that seals nothing, a sealed pay written into it after, and the store emptied before either is pushed: once online the deployment holds the vault once, one keyed keyring rooting it, and its creator opens the pay (sync/keys.yaml, Borne; storage/outbox.md, Seals; principles.NoLoss)";
const REOPENED: &str = "the same vault and pay with the app only opened again, its store kept, land and open (sync/keys.yaml, Borne)";
const NAME: &str = "Founded";
const APPEND: &str = "_embedded/keyrings:append";
/// The words the bench deployment fails a function with (`packages/embedded/bench/oracle/socket.ts`,
/// `fail`).
const INJECTED: &str = "Too many reads in a single function execution";
const RUN: &str = "founded";
const MEMBERS: u32 = 15;
/// Bob's second device, which holds no key of his account.
const FRESH: usize = 2;

/// A case of the row: its faults, run in the directory it is handed.
type Case<'a> = &'a dyn Fn(&Path) -> Result<Vec<String>, String>;

/// Device `at`'s app opened again and its host's token read answered, so its provider stands
/// admitted while its keys load until the deployment answers, then its call of `name`, driven
/// before the world takes a turn: the call.
fn loading(world: &mut World, at: usize, name: &str, args: &Value) -> Result<u32, String> {
    world.relaunched(at, true, &mut |driven| driven.relaunch_crashed(true))?;
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let heard = peer
        .driven
        .heard
        .as_mut()
        .map_or_else(Vec::new, std::mem::take);
    let answers = heard
        .into_iter()
        .filter_map(|effect| match effect {
            CoreEffect::Auth { op, provider, .. } => Some(peer.answer(op, provider, None)),
            _ => None,
        })
        .collect();
    peer.driven.drive(answers)?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, name, args)
        },
    }])?;
    if let Some(answer) = peer.driven.settled(call) {
        return Err(format!("{name} settled at once, not parked: {answer:?}"));
    }
    Ok(call)
}

/// The deployment's rows of `table` whose `field` is `value`.
fn rows_where(
    socket: &mut Socket,
    table: &str,
    field: &str,
    value: &serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    Ok(socket
        .rows(table)?
        .into_iter()
        .filter(|row| &row[field] == value)
        .collect())
}

/// Whether the space's keyring, which names the row by its lineage, orders its first `Key` right
/// after its root, the generation its keyring stands keyed under (docs/spec/sync/keys.yaml,
/// Borne): a fault where it does not.
fn first_key(socket: &mut Socket, space: &serde_json::Value) -> Result<Option<String>, String> {
    let lineage = &space["embedded"]["lineage"];
    let rings: Vec<serde_json::Value> = socket
        .rows("keyrings")?
        .into_iter()
        .filter(|ring| ring["table"] == "spaces" && &ring["row"] == lineage)
        .collect();
    let [ring] = rings.as_slice() else {
        return Ok(Some(format!(
            "the space has {} keyrings, not one",
            rings.len()
        )));
    };
    let mut entries = rows_where(socket, "entries", "keyring", &ring["_id"])?;
    entries.retain(|entry| entry["staged"].is_null());
    entries.sort_by(|a, b| {
        a["at"]
            .as_f64()
            .partial_cmp(&b["at"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let key = &ring["status"]["key"];
    let second = entries.get(1);
    Ok((ring["status"]["kind"] != "keyed"
        || second.is_none_or(|entry| &entry["key"] != key || !entry["member"].is_null()))
    .then(|| {
        format!(
            "the space's keyring is {} and its entry after the root is {second:?}, not its first Key",
            ring["status"]
        )
    }))
}

/// `members:create`'s arguments adding bob to `space` as an editor.
fn member(space: &Value) -> Value {
    object(&[
        ("space", space.clone()),
        ("user", text("bob")),
        ("name", text("bob")),
        ("role", text("editor")),
    ])
}

/// Alice watches the members of `space`, as the demo's member list does.
fn listed(world: &mut World, space: &Value) -> Result<(), String> {
    let alice = world.peers.first_mut().ok_or("no alice")?;
    let provider = alice.provider;
    alice.driven.drive(vec![CoreInput::Watch {
        watch: MEMBERS,
        provider,
        request: request(
            CallKind::Query,
            "members:list",
            &paginated(&[("space", space.clone())]),
        ),
        hosted: true,
    }])?;
    Ok(())
}

/// Alice invites bob to `space` by link and bob unlocks it, alice watching the space's members as
/// the demo's member list does, and adds him (`members:create`), his `Add` owed until she trusts
/// him (docs/spec/sync/keys.yaml, Unverified, Trusted): the `keys.unlock` arguments that trust him.
fn invited(world: &mut World, space: &Value) -> Result<Value, String> {
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[("audience", space.clone()), ("url", text(URL))]),
    )?;
    let link = world
        .peers
        .first()
        .and_then(|alice| alice.shares.last())
        .and_then(|link| link.split_once('#'))
        .map(|(_, text)| text.to_owned())
        .ok_or("no invite link")?;
    world.call(
        1,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(link))]),
    )?;
    listed(world, space)?;
    world.settle()?;
    world.call(0, CallKind::Mutation, "members:create", &member(space))?;
    let state = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let fingerprint = state
        .get("fingerprint")
        .and_then(Value::as_str)
        .ok_or("bob's keys show no fingerprint")?
        .to_owned();
    Ok(object(&[("value", Value::String(fingerprint))]))
}

/// [`invited`], then `trust` has alice unlock bob's fingerprint with those arguments: the space's
/// name bob then opens.
fn joined(
    world: &mut World,
    space: &Value,
    trust: &mut dyn FnMut(&mut World, Value) -> Result<(), String>,
) -> Result<String, String> {
    let args = invited(world, space)?;
    trust(world, args)?;
    world.settle()?;
    let got = world.call(
        1,
        CallKind::Query,
        "spaces:get",
        &object(&[("id", space.clone())]),
    )?;
    Ok(got
        .get("name")
        .and_then(|row| row.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned())
}

/// The faults of [`SPACE`], none when the space is held once and Bob reads its name.
fn space(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?);
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    world.socket.write(
        "samples:workspace",
        &serde_json::json!({
            "user": "alice",
            "name": "alice",
            "image": { "storageId": "j1700000000000000000000000001qje", "size": 0 },
        }),
    )?;
    let seeded: Vec<serde_json::Value> = world.socket.rows("spaces")?;
    loading(
        &mut world,
        0,
        "spaces:create",
        &object(&[("kind", text("private")), ("name", text(NAME))]),
    )?;
    world.relaunched(0, true, &mut |driven| driven.relaunch_crashed(true))?;
    world.settle()?;
    let mut faults = Vec::new();
    let created: Vec<serde_json::Value> = world
        .socket
        .rows("spaces")?
        .into_iter()
        .filter(|row| !seeded.iter().any(|sample| sample["_id"] == row["_id"]))
        .collect();
    if created.len() != 1 {
        faults.push(format!(
            "the deployment holds {} spaces of the parked create, not one",
            created.len()
        ));
    }
    let Some(row) = created.first() else {
        world.socket.close();
        return Ok(faults);
    };
    let id = row["_id"].clone();
    let names = rows_where(&mut world.socket, "names", "space", &id)?.len();
    if names != 1 {
        faults.push(format!("the space holds {names} names, not one"));
    }
    faults.extend(first_key(&mut world.socket, row)?);
    let space = Value::String(id.as_str().unwrap_or_default().to_owned());
    let joined = joined(&mut world, &space, &mut |world, args| {
        world
            .call(0, CallKind::Mutation, "_embedded/keys:unlock", &args)
            .map(drop)
    });
    match joined {
        Ok(name) if name == NAME => {}
        Ok(name) => faults.push(format!("bob opens the space named {name:?}, not {NAME:?}")),
        Err(error) => faults.push(format!("bob never opens the space: {error}")),
    }
    world.socket.close();
    Ok(faults)
}

/// The faults of [`FIRST`], none when the call waits unanswered until its account's root is
/// appended, then lands once and answers its caller, or of [`UNREACHED`], once the link is lost
/// before that: none when the caller hears `EMBEDDED_UNHELD` and no space lands.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the first create, its held root append, and what its caller and the deployment hold"
)]
fn first(pack: &str, program: &str, dir: &Path, unreached: bool) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let ran = (|| -> Result<Vec<String>, String> {
        world.socket.write(
            "samples:workspace",
            &serde_json::json!({
                "user": "alice",
                "name": "alice",
                "image": { "storageId": "j1700000000000000000000000001qje", "size": 0 },
            }),
        )?;
        let seeded: Vec<serde_json::Value> = world.socket.rows("spaces")?;
        let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
        alice.token = token("alice");
        alice.boot()?;
        let call = alice.driven.next_call();
        let stand = Stand::Provider {
            provider: alice.provider,
        };
        alice.driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                stand,
                ..request(
                    CallKind::Mutation,
                    "spaces:create",
                    &object(&[("kind", text("private")), ("name", text(NAME))]),
                )
            },
        }])?;
        let mut faults = Vec::new();
        if let Some(answer) = alice.driven.settled(call) {
            faults.push(format!(
                "spaces:create made before the account's root was appended settles at once: {answer:?}"
            ));
        }
        world.socket.withhold(APPEND);
        world.peers.push(alice);
        world.settle()?;
        if world.socket.withholds() == 0 {
            faults.push("alice's device sends no root append to hold".to_owned());
        }
        let alice = world.peers.first_mut().ok_or("no alice")?;
        if let Some(answer) = alice.driven.settled(call) {
            faults.push(format!(
                "spaces:create answers {answer:?} while the account's root append is unanswered"
            ));
        }
        if unreached {
            alice.online = false;
            alice
                .driven
                .drive(vec![CoreInput::Network { online: false }])?;
        } else {
            world.socket.unwithhold(&mut alice.driven)?;
        }
        world.settle()?;
        let alice = world.peers.first_mut().ok_or("no alice")?;
        let heard = alice.driven.settled(call);
        if unreached {
            if !heard
                .as_ref()
                .is_some_and(|answer| format!("{answer:?}").contains("EMBEDDED_UNHELD"))
            {
                faults.push(format!(
                    "spaces:create made before the account's root was appended, its link then lost, answers {heard:?}, not EMBEDDED_UNHELD"
                ));
            }
            alice.online = true;
            world.socket.unwithhold(&mut alice.driven)?;
            alice
                .driven
                .drive(vec![CoreInput::Network { online: true }])?;
            world.settle()?;
            let landed = world
                .socket
                .rows("spaces")?
                .into_iter()
                .filter(|row| !seeded.iter().any(|sample| sample["_id"] == row["_id"]))
                .count();
            if landed != 0 {
                faults.push(format!(
                    "the deployment holds {landed} spaces of the refused first create"
                ));
            }
            return Ok(faults);
        }
        let returned = match heard {
            Some(CoreAnswer::Returned { value }) => Value::decode(&value).ok(),
            Some(answer) => {
                faults.push(format!(
                    "spaces:create made before the account's root was appended answers {answer:?}, not the space's id"
                ));
                None
            }
            None => {
                faults.push(
                    "spaces:create made before the account's root was appended is never answered"
                        .to_owned(),
                );
                None
            }
        };
        let created: Vec<serde_json::Value> = world
            .socket
            .rows("spaces")?
            .into_iter()
            .filter(|row| !seeded.iter().any(|sample| sample["_id"] == row["_id"]))
            .collect();
        match created.as_slice() {
            [space] => {
                let lineage = space["embedded"]["lineage"].as_str().map(str::to_owned);
                if returned.as_ref().and_then(Value::as_str) != lineage.as_deref() {
                    faults.push(format!(
                        "spaces:create answers {returned:?}, not the lineage {lineage:?} of the space it created"
                    ));
                }
                faults.extend(first_key(&mut world.socket, space)?);
            }
            created => faults.push(format!(
                "the deployment holds {} spaces of the first create, not one",
                created.len()
            )),
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The faults of [`REFUSED`], none when the caller hears a refusal and no space lands.
fn refused(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let ran = (|| -> Result<Vec<String>, String> {
        world.socket.write(
            "samples:workspace",
            &serde_json::json!({
                "user": "alice",
                "name": "alice",
                "image": { "storageId": "j1700000000000000000000000001qje", "size": 0 },
            }),
        )?;
        let seeded: Vec<serde_json::Value> = world.socket.rows("spaces")?;
        world.socket.fail(Some(APPEND))?;
        let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
        alice.token = token("alice");
        alice.boot()?;
        let call = alice.driven.next_call();
        let stand = Stand::Provider {
            provider: alice.provider,
        };
        alice.driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                stand,
                ..request(
                    CallKind::Mutation,
                    "spaces:create",
                    &object(&[("kind", text("private")), ("name", text(NAME))]),
                )
            },
        }])?;
        world.peers.push(alice);
        world.settle()?;
        let mut faults = Vec::new();
        match world.peers.first_mut().ok_or("no alice")?.driven.settled(call) {
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure })
                if failure.message.contains(INJECTED) => {}
            Some(answer) => faults.push(format!(
                "spaces:create waiting on a refused account root append answers {answer:?}, not the deployment's refusal of it"
            )),
            None => faults.push(
                "spaces:create waiting on a refused account root append is never answered"
                    .to_owned(),
            ),
        }
        world.socket.fail(None)?;
        world.settle()?;
        let landed = world
            .socket
            .rows("spaces")?
            .into_iter()
            .filter(|row| !seeded.iter().any(|sample| sample["_id"] == row["_id"]))
            .count();
        if landed != 0 {
            faults.push(format!(
                "the deployment holds {landed} spaces of the create whose root append it refused"
            ));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The faults of [`TWICE`]'s device whose first root lost the race: its creation answered before
/// it holds its account's keys, its keys not locked under the winner's root, or, once the winner
/// approves it, its creation unanswered or a space either device cannot open by name.
fn outrooted(world: &mut World, calls: &[u32]) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    let mut ids = Vec::new();
    let mut waiting = Vec::new();
    for (at, call) in calls.iter().enumerate() {
        let peer = world.peers.get_mut(at).ok_or("no device")?;
        match peer.driven.settled(*call) {
            Some(CoreAnswer::Returned { value }) => {
                ids.push((
                    at,
                    Value::decode(&value).map_err(|error| format!("{error:?}"))?,
                ));
            }
            None => waiting.push((at, *call)),
            Some(answer) => faults.push(format!(
                "device {at}'s first spaces:create answers {answer:?}, neither its space nor a wait"
            )),
        }
    }
    let ([(winner, _)], [(loser, call)]) = (ids.as_slice(), waiting.as_slice()) else {
        faults.push(format!(
            "{} first spaces:create answered and {} waiting, not one of each",
            ids.len(),
            waiting.len()
        ));
        return Ok(faults);
    };
    let (winner, loser, call) = (*winner, *loser, *call);
    let state = world.call(loser, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let kind = state
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(asked) = state.get("request").cloned().filter(|_| kind == "locked") else {
        faults.push(format!(
            "device {loser}, whose first root lost, shows keys {kind:?}, not locked with a request"
        ));
        return Ok(faults);
    };
    world.call(
        winner,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", asked)]),
    )?;
    world.settle()?;
    let peer = world.peers.get_mut(loser).ok_or("no device")?;
    match peer.driven.settled(call) {
        Some(CoreAnswer::Returned { value }) => {
            ids.push((
                loser,
                Value::decode(&value).map_err(|error| format!("{error:?}"))?,
            ));
        }
        answer => {
            faults.push(format!(
                "device {loser}'s first spaces:create answers {answer:?} once approved, not its space"
            ));
            return Ok(faults);
        }
    }
    for (at, id) in &ids {
        for reader in [0, 1] {
            let shown = match world.call(
                reader,
                CallKind::Query,
                "spaces:get",
                &object(&[("id", id.clone())]),
            ) {
                Ok(got) => format!("{:?}", got.get("name")),
                Err(error) => error,
            };
            if !shown.contains(&format!("{NAME} {}", at + 1)) {
                faults.push(format!(
                    "device {reader} reads device {at}'s space name as {shown}"
                ));
            }
        }
    }
    Ok(faults)
}

/// Alice's next invite link to `space`, the text after its `#`, and its token, under which her
/// app files its own row of the invite (`invites:create`), as the demo's Share sheet does.
fn link(world: &mut World, space: &Value) -> Result<(String, Value), String> {
    let minted = world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[("audience", space.clone()), ("url", text(URL))]),
    )?;
    let token = minted
        .get("token")
        .cloned()
        .ok_or("an invite with no token")?;
    world.call(
        0,
        CallKind::Mutation,
        "invites:create",
        &object(&[
            ("space", space.clone()),
            ("token", token.clone()),
            ("role", text("editor")),
        ]),
    )?;
    let link = world
        .peers
        .first()
        .and_then(|alice| alice.shares.last())
        .and_then(|link| link.split_once('#'))
        .map(|(_, text)| text.to_owned())
        .ok_or("no invite link")?;
    Ok((link, token))
}

/// Device `at` runs the application's join of the invite `token` (`spaces:join`) once its `watch` of
/// the app's row of the invite (`invites:get`) holds that row, as the demo's Join page does: what
/// the join answered.
fn watched_join(
    world: &mut World,
    (at, watch): (usize, u32),
    token: &Value,
) -> Result<Value, String> {
    let peer = world.peers.get_mut(at).ok_or("no device")?;
    let provider = peer.provider;
    peer.driven.drive(vec![CoreInput::Watch {
        watch,
        provider,
        request: CallRequest {
            stand: Stand::Provider { provider },
            ..request(
                CallKind::Query,
                "invites:get",
                &object(&[("token", token.clone())]),
            )
        },
        hosted: true,
    }])?;
    world.settle()?;
    world.call(
        at,
        CallKind::Mutation,
        "spaces:join",
        &object(&[("token", token.clone())]),
    )
}

/// Device `at` unlocks `value`, its caller left waiting while the world turns: the call.
fn unlocking(world: &mut World, at: usize, value: String) -> Result<u32, String> {
    let peer = world.peers.get_mut(at).ok_or("no device")?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(
                CallKind::Mutation,
                "_embedded/keys:unlock",
                &object(&[("value", Value::String(value))]),
            )
        },
    }])?;
    Ok(call)
}

/// How [`resumed`]'s reopened start-over meets another start-over of its user.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Over {
    /// [`RESUMED`]: none.
    Alone,
    /// [`RACED`]: the third device's, landed before the reopen; the same invite retried once the
    /// stale start-over ends.
    Raced,
    /// [`RETRIED`]: the same, the invite retried while the stale start-over's append is unanswered.
    Retried,
}

/// The number of bob's account keyrings.
fn rings(world: &mut World) -> Result<usize, String> {
    Ok(world
        .socket
        .rows("keyrings")?
        .into_iter()
        .filter(|ring| ring["user"] == "bob")
        .count())
}

/// [`resumed`]'s world: alice, bob's first device and, raced, a third, alice's private space,
/// and bob's locked second device starting him over offline by alice's first invite link, then,
/// raced, his third device starting him over by her second: the first link, the space's hosted
/// id and the first link's token.
fn started(
    world: &mut World,
    pack: &str,
    dir: &Path,
    over: Over,
) -> Result<(String, Value, Value), String> {
    let sessions: &[(&'static str, u32)] = if over == Over::Alone {
        &[("alice", 1), ("bob", 2), ("bob", 3)]
    } else {
        &[("alice", 1), ("bob", 2), ("bob", 3), ("bob", 4)]
    };
    for &(user, session) in sessions {
        let mut peer = Peer::new(
            user,
            session,
            Driven::apart(pack, &dir.join(format!("{user}-{session}")))?,
        );
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
        world.settle()?;
    }
    let id = world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[("kind", text("private")), ("name", text(NAME))]),
    )?;
    world.settle()?;
    let space = hosted(world, &id)?;
    let (first, token) = link(world, &space)?;
    let bob = world.peers.get_mut(2).ok_or("no second device of bob")?;
    bob.online = false;
    bob.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    unlocking(world, 2, first.clone())?;
    world.settle()?;
    if over != Over::Alone {
        let (second, _) = link(world, &space)?;
        unlocking(world, 3, second)?;
        world.settle()?;
    }
    Ok((first, id, token))
}

/// The faults of [`RESUMED`], [`RACED`] and [`RETRIED`]: bob's account keyrings other than his
/// first root and the start-overs that replaced it, raced, his second device not locked once its
/// stale start-over ends, retried, no escrow handed before the retry, and a retry of the same
/// invite unanswered or refused once its device runs the application's join (`spaces:join`), or
/// one whose device cannot read alice's space by name.
fn resumed(pack: &str, program: &str, dir: &Path, over: Over) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let ran = (|| -> Result<Vec<String>, String> {
        let (first, id, joined) = started(&mut world, pack, dir, over)?;
        let session = world.peers.get(2).ok_or("no second device of bob")?.session;
        let invite = Invitation::decode(&first)
            .ok_or("the first link is no invite")?
            .1
            .token()
            .map_err(|error| format!("{error:?}"))?;
        let escrowed = world.socket.escrowed(session, &invite)?;
        if over == Over::Retried {
            world.socket.withhold(APPEND);
        }
        world.relaunched(2, true, &mut |driven| driven.relaunch_crashed(true))?;
        world.settle()?;
        let mut faults = Vec::new();
        let call = match over {
            Over::Alone => {
                let rings = rings(&mut world)?;
                if rings != 2 {
                    faults.push(format!(
                        "the deployment holds {rings} account keyrings of bob, not his first root and the one start-over that replaced it"
                    ));
                }
                return Ok(faults);
            }
            Over::Raced => {
                let rings = rings(&mut world)?;
                if rings != 2 {
                    faults.push(format!(
                        "the deployment holds {rings} account keyrings of bob, not his first root and the third device's start-over"
                    ));
                }
                let kind =
                    match world.call(2, CallKind::Query, "_embedded/keys:state", &object(&[])) {
                        Ok(state) => state
                            .get("kind")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        Err(error) => error,
                    };
                if kind != "locked" {
                    faults.push(format!(
                        "bob's second device, its start-over stale, shows keys {kind}, not locked"
                    ));
                }
                let call = unlocking(&mut world, 2, first)?;
                world.settle()?;
                call
            }
            Over::Retried => {
                if world.socket.withholds() == 0 {
                    faults.push(
                        "the deployment withheld no stale start-over append of bob's second device before its retry"
                            .to_owned(),
                    );
                }
                if world.socket.escrowed(session, &invite)? <= escrowed {
                    faults.push(
                        "the deployment handed bob's second device no escrow of the first invite after its relaunch and before its retry"
                            .to_owned(),
                    );
                }
                let call = unlocking(&mut world, 2, first)?;
                world.settle()?;
                let bob = world.peers.get_mut(2).ok_or("no second device of bob")?;
                world.socket.seat(bob.session);
                world.socket.unwithhold(&mut bob.driven)?;
                world.settle()?;
                call
            }
        };
        faults.extend(rejoined(&mut world, call, &joined, id)?);
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The faults of [`RACED`]'s and [`RETRIED`]'s retry, the call `call` of bob's second device, once
/// that device runs the application's join of the invite `joined`: the retry answering other than
/// `{ audience, token }`, the space `id` and `joined`, before that join, the join refused, bob's
/// account keyrings other than three, or the space `id` his device cannot read by name.
fn rejoined(
    world: &mut World,
    call: u32,
    joined: &Value,
    id: Value,
) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    let peer = world.peers.get_mut(2).ok_or("no second device of bob")?;
    let answered = match peer.driven.settled(call) {
        Some(CoreAnswer::Returned { value }) => Value::decode(&value).ok(),
        _ => None,
    };
    let entered = answered.as_ref().is_some_and(|answered| {
        answered.get("token") == Some(joined) && answered.get("audience") == Some(&id)
    });
    if !entered {
        faults.push(format!(
            "bob's second device's retry of the same invite answers {answered:?} before the application's join, not the invite's token and alice's space"
        ));
    }
    if let Err(error) = watched_join(world, (2, 0), joined) {
        faults.push(format!(
            "bob's second device's spaces:join of the invite it retried answers {error}"
        ));
    }
    world.settle()?;
    let rings = rings(world)?;
    if rings != 3 {
        faults.push(format!(
            "after the retry the deployment holds {rings} account keyrings of bob, not three"
        ));
    }
    let shown = match world.call(2, CallKind::Query, "spaces:get", &object(&[("id", id)])) {
        Ok(got) => format!("{:?}", got.get("name")),
        Err(error) => error,
    };
    if !shown.contains(NAME) {
        faults.push(format!(
            "bob's second device, joined by the invite it retried, reads alice's space name as {shown}"
        ));
    }
    Ok(faults)
}

/// The faults of [`TWICE`]: the user's account keyrings past one, then [`outrooted`]'s; with two,
/// each space the other device cannot open by name is reported to measure what two roots cost.
fn twice(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let ran = (|| -> Result<Vec<String>, String> {
        world.socket.write(
            "samples:workspace",
            &serde_json::json!({
                "user": "alice",
                "name": "alice",
                "image": { "storageId": "j1700000000000000000000000001qje", "size": 0 },
            }),
        )?;
        let mut calls = Vec::new();
        for session in [1, 2] {
            let mut alice = Peer::new(
                "alice",
                session,
                Driven::apart(pack, &dir.join(format!("alice-{session}")))?,
            );
            alice.token = token("alice");
            alice.boot()?;
            let call = alice.driven.next_call();
            let stand = Stand::Provider {
                provider: alice.provider,
            };
            let name = format!("{NAME} {session}");
            alice.driven.drive(vec![CoreInput::Call {
                call,
                request: CallRequest {
                    stand,
                    ..request(
                        CallKind::Mutation,
                        "spaces:create",
                        &object(&[("kind", text("private")), ("name", Value::String(name))]),
                    )
                },
            }])?;
            calls.push(call);
            world.peers.push(alice);
        }
        world.settle()?;
        let mut faults = Vec::new();
        let rings: Vec<String> = world
            .socket
            .rows("keyrings")?
            .into_iter()
            .filter(|ring| ring["user"] == "alice")
            .map(|ring| ring["root"].as_str().unwrap_or_default().to_owned())
            .collect();
        if rings.len() == 1 {
            return outrooted(&mut world, &calls);
        }
        faults.push(format!(
            "the deployment holds {} account keyrings of alice, roots {rings:?}, not one",
            rings.len()
        ));
        let mut ids = Vec::new();
        for (at, call) in calls.into_iter().enumerate() {
            let peer = world.peers.get_mut(at).ok_or("no device")?;
            match peer.driven.settled(call) {
                Some(CoreAnswer::Returned { value }) => {
                    ids.push(Value::decode(&value).map_err(|error| format!("{error:?}"))?);
                }
                answer => {
                    let report = format!("device {at}'s first spaces:create answers {answer:?}");
                    println!("report founded: {report}");
                    return Ok(faults);
                }
            }
        }
        for (at, id) in ids.iter().enumerate() {
            for reader in [0, 1] {
                let shown = match world.call(
                    reader,
                    CallKind::Query,
                    "spaces:get",
                    &object(&[("id", id.clone())]),
                ) {
                    Ok(got) => format!("{:?}", got.get("name")),
                    Err(error) => error,
                };
                if !shown.contains(&format!("{NAME} {}", at + 1)) {
                    let read = if shown.contains("Bytes(") {
                        "only its sealed envelope"
                    } else {
                        shown.as_str()
                    };
                    println!(
                        "report founded: device {reader} reads device {at}'s space name as {read}"
                    );
                }
            }
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The faults of [`OWED`], none when bob opens the space once alice's device, killed once her
/// `keys.unlock` of his fingerprint answered and before his `Add` landed, reopens.
fn owed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let ran = (|| -> Result<Vec<String>, String> {
        for (user, session) in [("alice", 1), ("bob", 2)] {
            let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?);
            peer.token = token(user);
            peer.boot()?;
            world.peers.push(peer);
        }
        world.settle()?;
        let id = world.call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[("kind", text("private")), ("name", text(NAME))]),
        )?;
        world.settle()?;
        let id = hosted(&mut world, &id)?;
        let joined = joined(&mut world, &id, &mut |world, args| {
            let alice = world.peers.first_mut().ok_or("no alice")?;
            let call = alice.driven.next_call();
            let stand = Stand::Provider {
                provider: alice.provider,
            };
            alice.driven.drive(vec![CoreInput::Call {
                call,
                request: CallRequest {
                    stand,
                    ..request(CallKind::Mutation, "_embedded/keys:unlock", &args)
                },
            }])?;
            world.socket.seat(alice.session);
            let before = entries(&mut world.socket, &id)?;
            let mut answer = None;
            let mut added = false;
            while answer.is_none() && world.socket.step(&mut alice.driven)? {
                answer = alice.driven.settled(call);
                added = entries(&mut world.socket, &id)? > before;
            }
            match answer {
                Some(CoreAnswer::Returned { .. }) => {}
                answer => return Err(format!("alice's keys.unlock answers {answer:?}")),
            }
            if added {
                return Err("alice's Add lands before her keys.unlock answers, so no kill falls between them".to_owned());
            }
            world.relaunched(0, true, &mut |driven| driven.relaunch_crashed(true))?;
            world.settle()
        });
        Ok(match joined {
            Ok(name) if name == NAME => Vec::new(),
            Ok(name) => vec![format!(
                "bob opens the space named {name:?}, not {NAME:?}, once alice's device reopens owing his Add"
            )],
            Err(error) => vec![format!(
                "bob never opens the space once alice's device reopens owing his Add: {error}"
            )],
        })
    })();
    world.socket.close();
    ran
}

/// The faults of [`REMOVED`], none when alice's first device, owing bob's `Add` when her second
/// device removes it, appends nothing once it learns it was removed.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the owing device, its linked twin, the removal and what the removed device does"
)]
fn removed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let ran = (|| -> Result<Vec<String>, String> {
        for (user, session) in [("alice", 1), ("bob", 2)] {
            let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?);
            peer.token = token(user);
            peer.boot()?;
            world.peers.push(peer);
        }
        world.settle()?;
        let id = world.call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[("kind", text("private")), ("name", text(NAME))]),
        )?;
        world.settle()?;
        let space = hosted(&mut world, &id)?;
        let trust = invited(&mut world, &space)?;
        let mut second = Peer::new("alice", 3, Driven::apart(pack, &dir.join("alice-2"))?);
        second.token = token("alice");
        second.boot()?;
        world.peers.push(second);
        world.settle()?;
        let state = world.call(2, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
        let asked = state
            .get("request")
            .cloned()
            .ok_or("alice's second device shows no request")?;
        world.call(
            0,
            CallKind::Mutation,
            "_embedded/keys:unlock",
            &object(&[("value", asked)]),
        )?;
        world.settle()?;
        let listed = world.call(2, CallKind::Query, "_embedded/keys:devices", &object(&[]))?;
        let first = listed
            .as_array()
            .and_then(|devices| {
                devices
                    .iter()
                    .find(|device| device.get("current") == Some(&Value::Boolean(false)))
            })
            .and_then(|device| device.get("device"))
            .cloned()
            .ok_or("alice's second device lists no other device")?;
        let appended = |world: &mut World| -> Result<u64, String> {
            Ok(world
                .socket
                .handed(1)?
                .get(APPEND)
                .copied()
                .unwrap_or_default())
        };
        world.call(
            2,
            CallKind::Mutation,
            "_embedded/keys:remove",
            &object(&[("device", first)]),
        )?;
        world.settle()?;
        let before = appended(&mut world)?;
        let mut faults = Vec::new();
        let state = world.call(0, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
        let kind = state
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind != "locked" {
            faults.push(format!(
                "alice's removed device shows its keys {kind:?}, not locked"
            ));
        }
        let alice = world.peers.first_mut().ok_or("no alice")?;
        let call = alice.driven.next_call();
        let stand = Stand::Provider {
            provider: alice.provider,
        };
        alice.driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                stand,
                ..request(CallKind::Mutation, "_embedded/keys:unlock", &trust)
            },
        }])?;
        world.settle()?;
        match world
            .peers
            .first_mut()
            .ok_or("no alice")?
            .driven
            .settled(call)
        {
            Some(CoreAnswer::Threw { .. } | CoreAnswer::Failed { .. }) => {}
            answer => faults.push(format!(
                "alice's removed device answers her trust of bob {answer:?}, not a refusal"
            )),
        }
        world.settle()?;
        let after = appended(&mut world)?;
        if after != before {
            faults.push(format!(
                "alice's removed device appends {} bytes once it learned its removal",
                after - before
            ));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// How the deployment answers the query `path` of `args` asked by another client of `user`.
fn queried(
    world: &mut World,
    user: &'static str,
    path: &str,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 1,
        "newVersion": 2,
        "modifications": [{
            "type": "Add",
            "queryId": 0,
            "udfPath": path,
            "args": [args],
        }],
    });
    world
        .socket
        .read_as(Some(&token(user)), &frame.to_string())?
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .find_map(|told| {
            let told = told["modifications"].as_array()?;
            told.iter().find(|told| told["queryId"] == 0).cloned()
        })
        .ok_or_else(|| format!("the deployment answered no {path}"))
}

/// What the deployment answers the read `kind` of `args` asked by another client of `user`.
fn asked(
    world: &mut World,
    user: &'static str,
    kind: &str,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let reads = serde_json::json!({
        "reads": [{ "key": kind, "read": { "kind": kind, "args": args } }],
    });
    queried(world, user, "_embedded/keyrings:reads", &reads)?["value"]
        .get(0)
        .cloned()
        .ok_or_else(|| format!("the deployment answered no {kind} read"))
}

/// The faults of the demo's two reads of an invite (`invites:get`, `invites:members`) as bob asks
/// them of `token`, each answering other than it answers a link that never existed.
fn dead(world: &mut World, when: &str, token: &Value) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    let paged = serde_json::json!({ "numItems": 10, "cursor": null });
    for path in ["invites:get", "invites:members"] {
        let mut said = |token: &str| -> Result<(serde_json::Value, serde_json::Value), String> {
            let mut args = serde_json::json!({ "token": token });
            if path == "invites:members" {
                args["paginationOpts"] = paged.clone();
            }
            let told = queried(world, "bob", path, &args)?;
            Ok((told["value"].clone(), told["errorData"]["code"].clone()))
        };
        let (never, spent) = (said(&"0".repeat(32))?, said(token_of(token))?);
        if spent != never {
            faults.push(format!(
                "{when}, {path} of the link he joined by answers {spent:?}, not {never:?} as of no link"
            ));
        }
    }
    Ok(faults)
}

/// The faults of [`DEAD`] for a space of `kind`.
fn forgotten(
    (notes, program): (&str, &str),
    dir: &Path,
    kind: &str,
) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let ran = (|| -> Result<Vec<String>, String> {
        let (id, space) = shared(&mut world, notes, dir, kind)?;
        listed(&mut world, &space)?;
        let (spent, token) = link(&mut world, &space)?;
        world.call(
            1,
            CallKind::Mutation,
            "_embedded/keys:unlock",
            &object(&[("value", text(&spent))]),
        )?;
        let joined = watched_join(&mut world, (1, 0), &token)?;
        world.settle()?;
        let mut faults = dead(&mut world, "once in", &token)?;
        if joined != id && joined != space {
            faults.push(format!("his join answers {joined:?}, not the space"));
        }
        let name = shown(&mut world, 1, &joined);
        if !name.contains(NAME) {
            faults.push(format!(
                "the space his join answers shows its name as {name}"
            ));
        }
        dismissed(&mut world, &space)?;
        faults.extend(dead(&mut world, "once removed", &token)?);
        Ok(faults)
    })();
    world.socket.close();
    ran.map(|faults| {
        faults
            .into_iter()
            .map(|fault| format!("{kind}: {fault}"))
            .collect()
    })
}

/// The faults of [`RETURNED`] for a space of `kind`.
fn returned((notes, program): (&str, &str), dir: &Path, kind: &str) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let ran = (|| -> Result<Vec<String>, String> {
        let (id, space) = shared(&mut world, notes, dir, kind)?;
        listed(&mut world, &space)?;
        for watch in [0, 1] {
            let (text_of, token) = link(&mut world, &space)?;
            world.call(
                1,
                CallKind::Mutation,
                "_embedded/keys:unlock",
                &object(&[("value", text(&text_of))]),
            )?;
            watched_join(&mut world, (1, watch), &token)?;
            world.settle()?;
            if watch == 0 {
                dismissed(&mut world, &space)?;
            }
        }
        let mut faults = Vec::new();
        for refused in world.socket.rejected()? {
            faults.push(format!(
                "the deployment refuses his {} {}, his device having inserted {}",
                refused["path"], refused["code"], refused["inserts"]
            ));
        }
        let name = shown(&mut world, 1, &id);
        if !name.contains(NAME) {
            faults.push(format!("he reads the space's name as {name}"));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran.map(|faults| {
        faults
            .into_iter()
            .map(|fault| format!("{kind}: {fault}"))
            .collect()
    })
}

/// Alice, bob and her space of `kind`: its id and its hosted id.
fn shared(
    world: &mut World,
    notes: &str,
    dir: &Path,
    kind: &str,
) -> Result<(Value, Value), String> {
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(
            user,
            session,
            Driven::apart(notes, &dir.join(format!("{kind}-{user}")))?,
        );
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
        world.settle()?;
    }
    let id = world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[("kind", text(kind)), ("name", text(NAME))]),
    )?;
    world.settle()?;
    let space = hosted(world, &id)?;
    Ok((id, space))
}

/// Alice removes bob from `space`, as the demo's member list does.
fn dismissed(world: &mut World, space: &Value) -> Result<(), String> {
    let member = rows_where(&mut world.socket, "members", "user", &"bob".into())?
        .into_iter()
        .find(|row| row["space"].as_str() == space.as_str())
        .and_then(|row| row["_id"].as_str().map(text))
        .ok_or("the deployment holds no membership of bob's")?;
    world.call(
        0,
        CallKind::Mutation,
        "members:remove",
        &object(&[("id", member)]),
    )?;
    world.settle()
}

fn token_of(token: &Value) -> &str {
    token.as_str().unwrap_or_default()
}

/// What device `at` shows of the space `id`: its row's name, or the refusal of its read.
fn shown(world: &mut World, at: usize, id: &Value) -> String {
    match world.call(
        at,
        CallKind::Query,
        "spaces:get",
        &object(&[("id", id.clone())]),
    ) {
        Ok(got) => format!("{:?}", got.get("name")),
        Err(error) => error,
    }
}

/// Whether the deployment refuses bob, asking from another client, the escrow of the invite
/// `token` and, naming that token, the entries of the keyring `root`.
fn shut(world: &mut World, root: &serde_json::Value, token: &Value) -> Result<bool, String> {
    let escrow = serde_json::json!({ "token": token_of(token) });
    let entries =
        serde_json::json!({ "root": root, "from": 0, "count": 100, "token": token_of(token) });
    Ok(asked(world, "bob", "escrow", &escrow)?
        .get("refused")
        .is_some()
        && asked(world, "bob", "entries", &entries)?
            .get("refused")
            .is_some())
}

/// The faults of a second invite of bob, removed, to the space `id` (its hosted id `space`), whose
/// first link was `spent` of token `token`: the first link opening once the second is minted, or
/// the second not opening.
fn again(
    world: &mut World,
    (id, space): (&Value, &Value),
    (spent, token): (&str, &Value),
) -> Result<Vec<String>, String> {
    let row = serde_json::Value::String(token_of(id).to_owned());
    let mut faults = Vec::new();
    let (second, fresh) = link(world, space)?;
    world.settle()?;
    let ring = rows_where(&mut world.socket, "keyrings", "row", &row)?
        .pop()
        .ok_or("the space has no keyring")?;
    if !shut(world, &ring["root"], token)? {
        faults.push("the first link opens the keyring again once a second is minted".to_owned());
    }
    let unlock = |world: &mut World, value: &str| {
        world.call(
            1,
            CallKind::Mutation,
            "_embedded/keys:unlock",
            &object(&[("value", text(value))]),
        )
    };
    match unlock(world, spent) {
        Err(error) if error.contains("EMBEDDED_INVALID_ARGUMENT") => {}
        answer => faults.push(format!(
            "bob's device, removed, unlocks the first link: {answer:?}, not EMBEDDED_INVALID_ARGUMENT"
        )),
    }
    match unlock(world, &second) {
        Ok(opened) if opened.get("token") == Some(&fresh) => {}
        answer => faults.push(format!(
            "bob's device, removed, unlocks a second link: {answer:?}, not its token"
        )),
    }
    Ok(faults)
}

/// The faults of [`ENTERED`], or of [`ENDED`] once `removed`, for a space of `kind`: bob's join by
/// alice's link is ordered as his app is killed, so his device never hears its append answered.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the join, its lost answer, and what each of his devices then does"
)]
fn unheard(
    (notes, program): (&str, &str),
    dir: &Path,
    kind: &str,
    removed: bool,
) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let ran = (|| -> Result<Vec<String>, String> {
        let (id, space) = shared(&mut world, notes, dir, kind)?;
        listed(&mut world, &space)?;
        let (spent, token) = link(&mut world, &space)?;
        world.call(
            1,
            CallKind::Mutation,
            "_embedded/keys:unlock",
            &object(&[("value", text(&spent))]),
        )?;
        world.socket.withhold(APPEND);
        watched_join(&mut world, (1, 0), &token)?;
        world.settle()?;
        if world.socket.withholds() == 0 {
            return Err(format!("{kind}: bob's device appends no `Invited`"));
        }
        let before = entries(&mut world.socket, &space)?;
        world.relaunched(1, !removed, &mut |driven| driven.relaunch_crashed(true))?;
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        let session = bob.session;
        world.socket.seat(session);
        world.socket.unwithhold(&mut bob.driven)?;
        if entries(&mut world.socket, &space)? <= before {
            return Err(format!("{kind}: bob's join is not ordered"));
        }
        let mut faults = Vec::new();
        if removed {
            dismissed(&mut world, &space)?;
            let before = world.socket.escrowed(session, token_of(&token))?;
            let bob = world.peers.get_mut(1).ok_or("no bob")?;
            bob.online = true;
            bob.driven
                .drive(vec![CoreInput::Network { online: true }])?;
            world.settle()?;
            let handed = world.socket.escrowed(session, token_of(&token))? - before;
            if handed != 0 {
                faults.push(format!(
                    "the deployment answers his reopened device the escrow {handed} times"
                ));
            }
            faults.extend(again(&mut world, (&id, &space), (&spent, &token))?);
            return Ok(faults);
        }
        world.settle()?;
        if world.socket.escrowed(session, token_of(&token))? == 0 {
            faults.push("his reopened device is answered no escrow".to_owned());
        }
        let first = shown(&mut world, 1, &id);
        if !first.contains(NAME) {
            faults.push(format!(
                "his reopened device reads the space's name as {first}"
            ));
        }
        let mut second = Peer::new(
            "bob",
            3,
            Driven::apart(notes, &dir.join(format!("{kind}-bob-2")))?,
        );
        second.token = super::token("bob");
        second.boot()?;
        world.peers.push(second);
        world.settle()?;
        let state = world.call(2, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
        let request = state
            .get("request")
            .cloned()
            .ok_or("bob's second device shows no request")?;
        world.call(
            1,
            CallKind::Mutation,
            "_embedded/keys:unlock",
            &object(&[("value", request)]),
        )?;
        world.settle()?;
        match world.call(
            2,
            CallKind::Mutation,
            "_embedded/keys:unlock",
            &object(&[("value", text(&spent))]),
        ) {
            Err(error) if error.contains("admits this account already") => {}
            answer => faults.push(format!(
                "his second device's unlock of the link answers {answer:?}, not that he is in"
            )),
        }
        let other = shown(&mut world, 2, &id);
        if !other.contains(NAME) {
            faults.push(format!(
                "his second device reads the space's name as {other}"
            ));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran.map(|faults| {
        faults
            .into_iter()
            .map(|fault| format!("{kind}: {fault}"))
            .collect()
    })
}

/// The faults of [`MINTED`], or of [`SPENT`] unless `minted`, for a space of `kind`.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the member, his link, his removal and his reads"
)]
fn linked(
    (notes, program): (&str, &str),
    dir: &Path,
    kind: &str,
    minted: bool,
) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let ran = (|| -> Result<Vec<String>, String> {
        let (id, space) = shared(&mut world, notes, dir, kind)?;
        let invite = object(&[("audience", space.clone()), ("url", text(URL))]);
        let mut spent = None;
        let link = if minted {
            joined(&mut world, &space, &mut |world, args| {
                world
                    .call(0, CallKind::Mutation, "_embedded/keys:unlock", &args)
                    .map(drop)
            })?;
            let state = world.call(0, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
            let hers = state.get("fingerprint").cloned().ok_or("no fingerprint")?;
            world.call(
                1,
                CallKind::Mutation,
                "_embedded/keys:unlock",
                &object(&[("value", hers)]),
            )?;
            world.settle()?;
            world
                .call(1, CallKind::Mutation, "_embedded/keys:invite", &invite)?
                .get("token")
                .cloned()
                .ok_or("bob's invite has no token")?
        } else {
            listed(&mut world, &space)?;
            let (link, token) = link(&mut world, &space)?;
            world.call(
                1,
                CallKind::Mutation,
                "_embedded/keys:unlock",
                &object(&[("value", text(&link))]),
            )?;
            watched_join(&mut world, (1, 0), &token)?;
            spent = Some(link);
            token
        };
        world.settle()?;

        let row = serde_json::Value::String(id.as_str().unwrap_or_default().to_owned());
        let held = rows_where(&mut world.socket, "keyrings", "row", &row)?
            .pop()
            .ok_or("the space has no keyring")?;
        let mut read = serde_json::json!({
            "root": held["root"], "from": 0, "count": 100, "token": link.as_str(),
        });
        if minted {
            let told = asked(&mut world, "carol", "entries", &read)?;
            if told.get("value").is_none() {
                return Err(format!("{kind}: bob's link opens no log to carol: {told}"));
            }
        }
        let session = world.peers.get(1).ok_or("no bob")?.session;
        let escrowed = world.socket.escrowed(session, token_of(&link))?;
        dismissed(&mut world, &space)?;
        world.call(0, CallKind::Mutation, "_embedded/keys:invite", &invite)?;
        world.settle()?;

        let ring = rows_where(&mut world.socket, "keyrings", "row", &row)?
            .pop()
            .ok_or("the space has no keyring")?;
        let mut entries = rows_where(&mut world.socket, "entries", "keyring", &ring["_id"])?;
        entries.retain(|entry| entry["staged"].is_null());
        let at = |entry: &serde_json::Value| entry["at"].as_f64().unwrap_or(-1.0);
        let removal = entries
            .iter()
            .filter(|entry| entry["removed"] == true)
            .map(at)
            .reduce(f64::max)
            .ok_or("alice's device appended no Remove of bob")?;
        let newest = entries.iter().map(at).fold(-1.0, f64::max);
        if newest <= removal {
            return Err(format!("{kind}: the log takes no entry past his removal"));
        }
        let mut faults = Vec::new();
        read["root"] = ring["root"].clone();
        let told = asked(&mut world, "bob", "entries", &read)?;
        let refused = told.get("refused").is_some();
        let log = told
            .get("value")
            .unwrap_or_else(|| &told["refused"]["data"]["removed"]);
        let last = log["entries"]
            .as_array()
            .and_then(|entries| entries.last())
            .map_or(-1.0, at);
        if !refused || last > removal {
            faults.push(format!(
                "{kind}: a removed member reads the log to entry {last} of {newest} under the link, his removal at {removal}"
            ));
        } else if last < removal {
            faults.push(format!(
                "{kind}: a removed member naming the link is not told of his removal: {told}"
            ));
        }
        if let Some(key) = ring["status"]["key"].as_str() {
            let read = serde_json::json!({
                "root": ring["root"], "key": key, "after": "", "count": 100, "token": link.as_str(),
            });
            let told = asked(&mut world, "bob", "recipients", &read)?;
            if told.get("refused").is_none() {
                faults.push(format!(
                    "{kind}: a removed member reads who the newest generation wraps to under the link"
                ));
            }
        }
        if let Some(spent) = spent {
            if !shut(&mut world, &ring["root"], &link)? {
                faults.push(format!(
                    "{kind}: a removed member is answered the escrow or the log under the link"
                ));
            }
            let handed = world.socket.escrowed(session, token_of(&link))? - escrowed;
            if handed != 0 {
                faults.push(format!(
                    "{kind}: his device is answered the escrow {handed} times once removed"
                ));
            }
            faults.extend(
                again(&mut world, (&id, &space), (&spent, &link))?
                    .into_iter()
                    .map(|fault| format!("{kind}: {fault}")),
            );
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The faults of `case` for a shared space and a private one.
fn both(case: &dyn Fn(&str) -> Result<Vec<String>, String>) -> Result<Vec<String>, String> {
    let mut faults = case("shared")?;
    faults.extend(case("private")?);
    Ok(faults)
}

/// The entries the deployment's keyring of the space `space` (its hosted id) holds.
fn entries(socket: &mut Socket, space: &Value) -> Result<usize, String> {
    let lineage = socket
        .rows("spaces")?
        .into_iter()
        .find(|row| row["_id"].as_str() == space.as_str())
        .map(|row| row["embedded"]["lineage"].clone())
        .ok_or("the deployment holds no such space")?;
    let ring = socket
        .rows("keyrings")?
        .into_iter()
        .find(|ring| ring["table"] == "spaces" && ring["row"] == lineage)
        .ok_or("the space has no keyring")?;
    Ok(rows_where(socket, "entries", "keyring", &ring["_id"])?.len())
}

/// The deployment's id of the space whose lineage is the id `minted` its creating device returned.
fn hosted(world: &mut World, minted: &Value) -> Result<Value, String> {
    let lineage = serde_json::Value::String(minted.as_str().unwrap_or_default().to_owned());
    world
        .socket
        .rows("spaces")?
        .into_iter()
        .find(|row| row["embedded"]["lineage"] == lineage)
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or_else(|| "the deployment holds no space of the create".to_owned())
}

/// The faults of [`HEARD`], with the app alive, or of [`HALTED`], once `killed`: none when the
/// call still waits, no revision of it is kept, and no vault lands.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the locked device, its parked call, its end and what its store keeps"
)]
fn halted(pack: &str, program: &str, dir: &Path, killed: bool) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let mut fresh = Peer::new("bob", 3, Driven::apart(pack, &dir.join("bob-fresh"))?);
        fresh.token = token("bob");
        fresh.boot()?;
        world.peers.push(fresh);
        world.settle()?;
        let mut faults = Vec::new();
        let locked = |world: &mut World, when: &str, offline: bool| -> Option<String> {
            match world.call(FRESH, CallKind::Query, "_embedded/keys:state", &object(&[])) {
                Ok(state) => {
                    let kind = state
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    (kind != "locked").then(|| {
                        format!("bob's fresh device shows keys {kind:?} {when}, not locked")
                    })
                }
                // docs/spec/sync/keys.yaml, Unlocked: offline, a device holding no key of its
                // account may be refused its state.
                Err(error) if offline && error.contains("EMBEDDED_UNHELD") => None,
                Err(error) => Some(format!("bob's fresh device's keys {when}: {error}")),
            }
        };
        faults.extend(locked(&mut world, "before its call", false));
        let pay = object(&[("owner", text("bob")), ("salary", Value::Float64(1.0))]);
        let call = loading(
            &mut world,
            FRESH,
            "vaults:create",
            &object(&[("run", text(RUN)), ("pay", pay)]),
        )?;
        if killed {
            world.relaunched(FRESH, false, &mut |driven| driven.relaunch_crashed(false))?;
        } else {
            let bob = world.peers.get_mut(FRESH).ok_or("no fresh device")?;
            bob.online = false;
            bob.driven
                .drive(vec![CoreInput::Network { online: false }])?;
        }
        world.settle()?;
        if !killed {
            let heard = world
                .peers
                .get_mut(FRESH)
                .ok_or("no fresh device")?
                .driven
                .settled(call);
            if let Some(answer) = heard {
                faults.push(format!(
                    "the waiting caller of vaults:create hears {answer:?}"
                ));
            }
        }
        faults.extend(locked(&mut world, "once offline", true));
        let called = world.call(FRESH, CallKind::Query, "vaults:called", &object(&[]))?;
        let kept: Vec<&Value> =
            called
                .get("page")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |page| {
                    page.iter()
                        .filter(|revision| {
                            revision.get("path").and_then(Value::as_str) == Some("vaults:create")
                        })
                        .collect()
                });
        if let Some(revision) = kept.first() {
            let pay = revision
                .get("data")
                .and_then(|data| data.get("args"))
                .and_then(|args| args.get("pay"));
            faults.push(format!(
                "bob's fresh device keeps {} revisions of vaults:create, the first {:?}, its sealed pay {}",
                kept.len(),
                super::oracle::rejected(revision),
                if pay == Some(&Value::Null) {
                    "the stand-in null, so the pay the user gave is lost".to_owned()
                } else {
                    format!("{pay:?}")
                }
            ));
        }
        let standing = world
            .peers
            .get(FRESH)
            .ok_or("no fresh device")?
            .driven
            .core
            .standing();
        let held = std::cell::RefCell::new(Vec::new());
        world.restart_between(FRESH, false, &|path| {
            *held.borrow_mut() = waiting(path, &standing)?;
            Ok(())
        })?;
        match held.into_inner().as_slice() {
            [recoverable] if *recoverable || !killed => {}
            [_] => faults.push(
                "the waiting vaults:create holds its sealed pay as a stand-in, so the pay the user gave is lost"
                    .to_owned(),
            ),
            held => faults.push(format!(
                "bob's fresh device's outbox holds {} waiting vaults:create of its run, not one",
                held.len()
            )),
        }
        let bob = world.peers.get_mut(FRESH).ok_or("no fresh device")?;
        bob.online = true;
        bob.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        world.settle()?;
        let landed = rows_where(&mut world.socket, "vaults", "run", &serde_json::json!(RUN))?.len();
        if landed != 0 {
            faults.push(format!("the deployment holds {landed} vaults of the call"));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The faults of [`BARE`], where alice's store is `emptied`, or of [`REOPENED`].
fn bare(pack: &str, program: &str, dir: &Path, emptied: bool) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        world.network(0, false)?;
        let seats = object(&[
            ("seats", Value::Float64(1.0)),
            ("count", Value::Float64(0.0)),
        ]);
        let vault = world.call(0, CallKind::Mutation, "vaults:rooted", &seats)?;
        let pay = object(&[("owner", text("alice")), ("salary", Value::Float64(7.0))]);
        let stock = object(&[
            ("vault", vault.clone()),
            ("count", Value::Float64(1.0)),
            ("pay", pay.clone()),
        ]);
        world.call(0, CallKind::Mutation, "vaults:stock", &stock)?;
        if emptied {
            world.peer(0)?.driven.unlaid()?;
        }
        world.restart_between(0, false, &|_| Ok(()))?;
        world.network(0, true)?;
        world.settle()?;
        let vaults = world.socket.rows("vaults")?;
        let [held] = vaults.as_slice() else {
            return Ok(vec![format!(
                "the deployment holds {} vaults, not alice's one",
                vaults.len()
            )]);
        };
        let mut faults = Vec::new();
        if held["embedded"]["lineage"].as_str() != vault.as_str() {
            faults.push("the deployment's vault is not the one alice created".to_owned());
        }
        let rings = rows_where(
            &mut world.socket,
            "keyrings",
            "row",
            &held["embedded"]["lineage"],
        )?;
        if rings.len() != 1 || rings.iter().any(|ring| ring["status"]["kind"] != "keyed") {
            faults.push(format!(
                "the vault has {} keyrings, not one keyed",
                rings.len()
            ));
        }
        let secrets = rows_where(&mut world.socket, "secrets", "vault", &held["_id"])?;
        let [secret] = secrets.as_slice() else {
            faults.push(format!(
                "the vault holds {} secrets, not one",
                secrets.len()
            ));
            return Ok(faults);
        };
        let named = object(&[("secret", text(secret["_id"].as_str().unwrap_or_default()))]);
        match world.loaded(0, CallKind::Query, "vaults:secret", &named) {
            Ok(Some(read)) if read.get("pay") == Some(&pay) => {}
            Ok(Some(_)) => faults.push("alice reads her pay as its envelope".to_owned()),
            Ok(None) => faults.push("alice's read of her pay never settles".to_owned()),
            Err(error) => faults.push(format!("alice's read of her pay: {error}")),
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The waiting calls of `vaults:create` naming [`RUN`] that the closed store at `path` holds in
/// its outbox under `standing`, each whether its sealed pay is laid as an envelope, which its rerun
/// can open, rather than a stand-in (docs/spec/fields/sealed.yaml, Laid).
fn waiting(path: &Path, standing: &str) -> Result<Vec<bool>, String> {
    let store = storage::EmbeddedStore::open(
        &path.to_string_lossy(),
        "",
        standing,
        super::super::device::entropy(),
        crate::KEY,
        super::super::device::now(1),
    )
    .map_err(|error| error.to_string())?;
    let requeued = store
        .outbox()
        .carry(&[], &[])
        .map_err(|error| error.to_string())?;
    let held = requeued
        .replays
        .iter()
        .chain(requeued.waiting.iter().map(|(carried, ..)| carried))
        .chain(requeued.loading.iter().map(|(carried, _)| carried))
        .filter(|carried| {
            carried.path == "vaults:create"
                && carried.args.get("run").and_then(Value::as_str) == Some(RUN)
        })
        .map(|carried| {
            matches!(
                carried
                    .args
                    .get("pay")
                    .and_then(|pay| pay.get(storage::LAID)),
                Some(Value::Bytes(_))
            )
        })
        .collect();
    store.close().map_err(|error| error.to_string())?;
    Ok(held)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(notes), Some(pack), Some(program)) = (args.first(), args.get(1), args.get(2)) else {
        eprintln!("usage: bench-core scale founded <notes pack> <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(3).map_or_else(
        || std::env::temp_dir().join("device-harness").join("founded"),
        PathBuf::from,
    );
    let cases: [(&str, Case<'_>); 20] = [
        (SPACE, &|at| space(notes, program, at)),
        (FIRST, &|at| first(notes, program, at, false)),
        (UNREACHED, &|at| first(notes, program, at, true)),
        (REFUSED, &|at| refused(notes, program, at)),
        (TWICE, &|at| twice(notes, program, at)),
        (RESUMED, &|at| resumed(notes, program, at, Over::Alone)),
        (RACED, &|at| resumed(notes, program, at, Over::Raced)),
        (RETRIED, &|at| resumed(notes, program, at, Over::Retried)),
        (OWED, &|at| owed(notes, program, at)),
        (REMOVED, &|at| removed(notes, program, at)),
        (SPENT, &|at| {
            both(&|kind| linked((notes, program), at, kind, false))
        }),
        (MINTED, &|at| {
            both(&|kind| linked((notes, program), at, kind, true))
        }),
        (ENTERED, &|at| {
            both(&|kind| unheard((notes, program), at, kind, false))
        }),
        (ENDED, &|at| {
            both(&|kind| unheard((notes, program), at, kind, true))
        }),
        (DEAD, &|at| {
            both(&|kind| forgotten((notes, program), at, kind))
        }),
        (RETURNED, &|at| {
            both(&|kind| returned((notes, program), at, kind))
        }),
        (HEARD, &|at| halted(pack, program, at, false)),
        (HALTED, &|at| halted(pack, program, at, true)),
        (BARE, &|at| bare(pack, program, at, true)),
        (REOPENED, &|at| bare(pack, program, at, false)),
    ];
    let mut pass = true;
    for (gate, case) in cases {
        let at = dir.join(match gate {
            SPACE => "space",
            FIRST => "first",
            UNREACHED => "unreached",
            REFUSED => "refused",
            TWICE => "twice",
            RESUMED => "resumed",
            RACED => "raced",
            RETRIED => "retried",
            OWED => "owed",
            REMOVED => "removed",
            SPENT => "spent",
            MINTED => "minted",
            ENTERED => "entered",
            ENDED => "ended",
            DEAD => "dead",
            RETURNED => "returned",
            HEARD => "heard",
            BARE => "bare",
            REOPENED => "reopened",
            _ => "halted",
        });
        let faults = match std::fs::create_dir_all(&dir).and_then(|()| std::fs::create_dir(&at)) {
            Ok(()) => {
                let ran = case(&at);
                std::fs::remove_dir_all(&at).ok();
                ran.unwrap_or_else(|error| vec![format!("could not run: {error}")])
            }
            Err(error) => vec![format!("could not run: {}: {error}", at.display())],
        };
        println!(
            "gate {}",
            serde_json::json!({ "gate": gate, "pass": faults.is_empty() })
        );
        for fault in &faults {
            eprintln!("RED founded: {fault}");
        }
        pass &= faults.is_empty();
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
