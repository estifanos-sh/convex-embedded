//! `tampered <bench pack> <socket> [dir]`: a list of sealed files beside one whose stored bytes were
//! replaced, over the bench application's deployment in process as `paired.rs` plays it
//! (docs/spec/fields/sealed.yaml, Served). Alice names two sealed files in the vault she shares with
//! Bob, and the deployment then holds a third row naming a copy of the first, altered and stated
//! sealed under its own sha256. Bob watches one query that reads every file's URL, as the notes
//! demo's `files:list` does: the run whose opening was refused answers that refusal, so the list
//! shows no file, though each other file's URL answers in a query of its own. A list whose handler
//! catches the refusal answers what the handler returned, the other files, and a file whose bytes are no envelope is refused
//! `forged`, never served as it is stored. Nor is an envelope only a row's plain field names: no
//! audience of it is known, so its opening is refused as unheld, until a row's sealed field names it,
//! a new row's or one that named it plain before, by its member's write or the device's own. A file
//! many rows of one vault name is tried once for each field they name it in, whatever their number.
//! A device action refused a file's URL reads it anew after each effect it awaits.

#![expect(clippy::use_debug, reason = "a red row says what each list answered")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use bench_trace::{exact, flat, linear};
use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, FetchReply};
use value::Value;

use super::ordered::{Vault, apart, booted, filed, opened, watch};
use super::parked::drive;
use super::{World, object};

const ITEM: &str = "core tampered file";
const RUN: &str = "tampered";
/// Bob's watch of the vault's file rows, which his device downloads each file by.
const ROWS: u32 = 9_106;
/// Bob's watch of every file's URL, read by one run that lets a refusal out.
const THROWN: u32 = 9_107;
/// The same, by a run that catches it.
const CAUGHT: u32 = 9_108;
/// Bob's list that catches a refusal, opened once the altered file stands.
const LATE: u32 = 9_109;
/// Bob's watch of the altered file's URL alone.
const ALONE: u32 = 9_110;
/// Bob's watch of the rows whose file field is plain.
const PLAIN: u32 = 9_111;
/// Bob's watch of a second file's URL alone.
const SECOND: u32 = 9_112;
/// Bob's watch of every row that names one file.
const SHARED: u32 = 9_113;

/// Where a sealed file's header names its sender's handle.
const HANDLE: usize = 10;

/// What stands in the altered file's place.
#[derive(Clone, Copy)]
enum Tamper {
    /// The envelope under a suite no version reads.
    Suite,
    /// Plain words behind the newest suite's number and a header no layout reads.
    Plain,
    /// The envelope as Alice sealed it, named by a row whose file field is not sealed.
    Elsewhere,
    /// The envelope under a handle no sender's record names.
    Unfiled,
}

impl Tamper {
    fn alter(self, sealed: &[u8]) -> Vec<u8> {
        let (suite, rest) = sealed.split_at(sealed.len().min(1));
        match self {
            Self::Suite => [&[0x4d], rest].concat(),
            Self::Plain => [suite, &[0xff; 10], b"words no member sealed"].concat(),
            Self::Elsewhere => sealed.to_vec(),
            Self::Unfiled => sealed
                .iter()
                .enumerate()
                .map(|(at, byte)| if at == HANDLE { !byte } else { *byte })
                .collect(),
        }
    }
}

/// Stores the vault's first file again as `tamper` alters it: its id, and the row that named the
/// first, less what its insert gave it.
fn stored(world: &mut World, tamper: Tamper) -> Result<(String, serde_json::Value), String> {
    let mut row = world
        .socket
        .rows("sealedFiles")?
        .into_iter()
        .next()
        .ok_or("the deployment holds no file row")?;
    let file = row["file"]
        .as_str()
        .ok_or("a row names no file")?
        .to_owned();
    let bytes = tamper.alter(world.socket.files.get(&file).ok_or("no stored file")?);
    let id = world
        .socket
        .upload(Some("application/octet-stream"), &bytes)?;
    let mut upload = world
        .socket
        .rows("uploads")?
        .into_iter()
        .find(|upload| upload["status"]["storageId"].as_str() == Some(&file))
        .ok_or("the file is no bound upload")?;
    for doc in [&mut row, &mut upload] {
        let doc = doc.as_object_mut().ok_or("a row is no object")?;
        doc.remove("_id");
        doc.remove("_creationTime");
    }
    upload["localStorageId"] = serde_json::json!(format!("tampered {id}"));
    upload["sha256"] = serde_json::json!(pack::Digest::of(&bytes).hex());
    upload["size"] = serde_json::json!(bytes.len());
    upload["status"]["storageId"] = serde_json::json!(id);
    row["n"] = serde_json::json!(0.5);
    if let Some(embedded) = row["embedded"].as_object_mut() {
        embedded.remove("lineage");
    }
    world.socket.insert("uploads", &[upload])?;
    Ok((id, row))
}

/// Stores the vault's first file again as `tamper` alters it, a row of the vault naming it: its id.
fn planted(world: &mut World, tamper: Tamper) -> Result<String, String> {
    let (id, mut row) = stored(world, tamper)?;
    row["file"] = serde_json::json!(id);
    let table = match tamper {
        Tamper::Suite | Tamper::Plain | Tamper::Unfiled => "sealedFiles",
        Tamper::Elsewhere => {
            row["run"] = serde_json::json!(RUN);
            if let Some(row) = row.as_object_mut() {
                row.remove("vault");
            }
            "attachments"
        }
    };
    world.socket.insert(table, &[row])?;
    world.settle()?;
    Ok(id)
}

/// The world where Bob, a member, watches the rows of a vault that holds two sealed files.
fn shelved(pack: &str, program: &str, dir: &Path) -> Result<(World, Vault), String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    filed(&mut world, 0, &vault, 0.0)?;
    world.settle()?;
    filed(&mut world, 0, &vault, 1.0)?;
    world.settle()?;
    let rows = object(&[("vault", vault.hosted.clone())]);
    watch(&mut world, 1, ROWS, "vaults:attached", &rows)?;
    Ok((world, vault))
}

/// The world where Bob, a member, watches the vault's files, the first of them stored again as
/// `tamper` alters it: with the vault and the stored copy's id.
fn world(
    pack: &str,
    program: &str,
    dir: &Path,
    tamper: Tamper,
) -> Result<(World, Vault, String), String> {
    let (mut world, vault) = shelved(pack, program, dir)?;
    let listing = |caught: bool| {
        object(&[
            ("vault", vault.hosted.clone()),
            ("caught", Value::Boolean(caught)),
        ])
    };
    let plain = object(&[("run", Value::String(RUN.to_owned()))]);
    watch(&mut world, 1, PLAIN, "attachments:list", &plain)?;
    watch(&mut world, 1, THROWN, "vaults:linked", &listing(false))?;
    watch(&mut world, 1, CAUGHT, "vaults:linked", &listing(true))?;
    let files = alone(&mut world, &vault)?;
    if files.len() != 2 || files.contains(&Value::Null) {
        return Err("bob opens not both files before the plant".to_owned());
    }
    let files = Shown::Returned(Value::Array(files));
    if [THROWN, CAUGHT].map(|watch| shown(&world, watch) == files) != [true, true] {
        return Err("bob's lists answer not both files before the plant".to_owned());
    }
    let file = planted(&mut world, tamper)?;
    Ok((world, vault, file))
}

/// What the last publication of one of Bob's watches answers.
#[derive(Debug, PartialEq)]
enum Shown {
    /// It loads, or nothing was published.
    Nothing,
    /// Its code and refusal.
    Refused(String, String),
    Returned(Value),
}

fn shown(world: &World, watch: u32) -> Shown {
    let last = world
        .peers
        .get(1)
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flatten()
        .rfind(|publication| publication.subscribers.contains(&watch));
    match last.and_then(|publication| publication.answer.as_ref()) {
        Some(CoreAnswer::Returned { value }) => {
            Value::decode(value).map_or(Shown::Nothing, Shown::Returned)
        }
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => Shown::Refused(
            failure.code.clone().unwrap_or_default(),
            failure.refusal.clone().unwrap_or_default(),
        ),
        _ => Shown::Nothing,
    }
}

/// The URL each file of the vault, in order, answers Bob in a query of its own, or null.
fn alone(world: &mut World, vault: &Vault) -> Result<Vec<Value>, String> {
    let rows = object(&[("vault", vault.hosted.clone())]);
    let Value::Array(rows) = world.call(1, CallKind::Query, "vaults:attached", &rows)? else {
        return Err("vaults:attached answered no rows".to_owned());
    };
    rows.iter()
        .map(|row| {
            let file = row.get("file").cloned().ok_or("a row names no file")?;
            let link = object(&[("id", file)]);
            Ok(world
                .loaded(1, CallKind::Query, "vaults:link", &link)
                .ok()
                .flatten()
                .unwrap_or(Value::Null))
        })
        .collect()
}

/// The refusal of a sealed file, for `reason`.
fn refusal(reason: &str) -> Shown {
    Shown::Refused("EMBEDDED_SEALED".to_owned(), reason.to_owned())
}

fn listed(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, vault, _) = world(pack, program, dir, Tamper::Suite)?;
    watch(
        &mut world,
        1,
        LATE,
        "vaults:linked",
        &object(&[
            ("vault", vault.hosted.clone()),
            ("caught", Value::Boolean(true)),
        ]),
    )?;
    let alone = alone(&mut world, &vault)?;
    let [thrown, caught, late] = [THROWN, CAUGHT, LATE].map(|watch| shown(&world, watch));
    world.socket.close();
    eprintln!("tampered: thrown {thrown:?}, caught {caught:?}, late {late:?}, alone {alone:?}");
    let others = matches!(
        alone.as_slice(),
        [Value::String(first), Value::Null, Value::String(last)] if first != last
    );
    let listed = Shown::Returned(Value::Array(alone));
    let whole = exact(
        ITEM,
        "one refused file refuses the whole query that reads its URL, and no query of another file's alone",
        "wrong answers",
        u64::from(thrown != refusal("unsuited")) + u64::from(!others),
        0,
    );
    let left = [caught, late]
        .iter()
        .filter(|shown| **shown != listed)
        .count();
    let settled = exact(
        ITEM,
        "a watched list whose handler catches a file's refusal answers what the handler returned, one open before the file came and one opened after",
        "lists left",
        u64::try_from(left).unwrap_or(u64::MAX),
        0,
    );
    Ok(whole & settled)
}

/// Whether Bob's device refuses a call of `name` for the file it names.
fn refuses(world: &mut World, name: &str, args: &[(&str, Value)]) -> bool {
    let called = world.loaded(1, CallKind::Mutation, name, &object(args));
    eprintln!("tampered: {name} {called:?}");
    called.is_err_and(|error| error.contains("EMBEDDED_INVALID_ARGUMENT"))
}

fn unsealed(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, vault, file) = world(pack, program, dir, Tamper::Plain)?;
    let hosted = Value::String(file.clone());
    let link = object(&[("id", hosted.clone())]);
    watch(&mut world, 1, ALONE, "vaults:link", &link)?;
    let shown = shown(&world, ALONE);
    eprintln!("tampered: alone {shown:?}");
    let refused = exact(
        ITEM,
        "a file stated sealed whose stored bytes are no envelope is refused forged, never served as it is stored",
        "files not refused",
        u64::from(shown != refusal("forged")),
        0,
    );
    let rows = object(&[("vault", vault.hosted.clone())]);
    let Value::Array(rows) = world.call(1, CallKind::Query, "vaults:attached", &rows)? else {
        return Err("vaults:attached answered no rows".to_owned());
    };
    let named = rows
        .get(1)
        .and_then(|row| row.get("file"))
        .cloned()
        .ok_or("the altered file's row is not listed")?;
    eprintln!("tampered: bob names it {named:?}, the deployment {file}");
    let plain = refuses(
        &mut world,
        "vaults:attach",
        &[
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(2.0)),
            ("file", named),
        ],
    );
    let opened = object(&[
        ("vault", vault.hosted.clone()),
        ("other", vault.hosted),
        ("n", Value::Float64(1.0)),
        ("kind", Value::String("inserted".to_owned())),
    ]);
    world.call(1, CallKind::Mutation, "vaults:serial", &opened)?;
    world.settle()?;
    let open = world
        .socket
        .rows("vaults")?
        .iter()
        .find(|row| row["run"] == "fresh1")
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("no keyless vault is stored")?;
    let open = Value::String(open);
    let seat = object(&[
        ("vault", open.clone()),
        ("seats", Value::Float64(1.0)),
        ("count", Value::Float64(0.0)),
    ]);
    world.call(1, CallKind::Mutation, "vaults:seat", &seat)?;
    world.settle()?;
    let keyless = refuses(
        &mut world,
        "vaults:file",
        &[
            ("vault", open),
            ("n", Value::Float64(3.0)),
            ("file", hosted),
        ],
    );
    world.socket.close();
    let named = exact(
        ITEM,
        "a call naming a file stated sealed that its device cannot open is refused, in a plain argument and in a keyless audience's",
        "calls let through",
        u64::from(!plain) + u64::from(!keyless),
        0,
    );
    Ok(refused & named)
}

/// An envelope only a row's plain field names, then a row of the vault naming it as well, which
/// lands with no answer of the keys: what Bob's watch of its URL alone answers before and after.
fn elsewhere(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, _, file) = world(pack, program, dir, Tamper::Elsewhere)?;
    let link = object(&[("id", Value::String(file.clone()))]);
    watch(&mut world, 1, ALONE, "vaults:link", &link)?;
    let before = shown(&world, ALONE);
    let mut row = world
        .socket
        .rows("sealedFiles")?
        .into_iter()
        .next()
        .ok_or("the deployment holds no file row")?;
    let named = row.as_object_mut().ok_or("a row is no object")?;
    named.remove("_id");
    named.remove("_creationTime");
    row["file"] = serde_json::json!(file);
    row["n"] = serde_json::json!(0.5);
    if let Some(embedded) = row["embedded"].as_object_mut() {
        embedded.remove("lineage");
    }
    world.socket.insert("sealedFiles", &[row])?;
    world.settle()?;
    let after = shown(&world, ALONE);
    world.socket.close();
    eprintln!("tampered: elsewhere {before:?}, then named {after:?}");
    let unheld = exact(
        ITEM,
        "an envelope no sealed field names is refused unheld, never served as it is stored",
        "files not refused",
        u64::from(before != Shown::Refused("EMBEDDED_UNHELD".to_owned(), String::new())),
        0,
    );
    let opened = exact(
        ITEM,
        "a row that comes to name such an envelope in a sealed field opens it to a watch already refused it",
        "files not opened",
        u64::from(!matches!(after, Shown::Returned(Value::String(_)))),
        0,
    );
    Ok(unheld & opened)
}

/// The answer of Bob's watch of one file's URL, opened as `watch_id`.
fn linked(world: &mut World, watch_id: u32, file: &str) -> Result<Shown, String> {
    let link = object(&[("id", Value::String(file.to_owned()))]);
    watch(world, 1, watch_id, "vaults:link", &link)?;
    Ok(shown(world, watch_id))
}

/// The world where two rows of the vault, `2` and `3`, each name an envelope in their plain field
/// and another file in their sealed one, so Bob's watches of the two URLs are refused: with the
/// vault and the two envelopes' ids.
fn mistaken(pack: &str, program: &str, dir: &Path) -> Result<(World, Vault, [String; 2]), String> {
    let (mut world, vault) = shelved(pack, program, dir)?;
    let rows = object(&[("vault", vault.hosted.clone())]);
    watch(&mut world, 0, ROWS, "vaults:attached", &rows)?;
    let mut files = Vec::new();
    for n in [2.0, 3.0] {
        let (id, mut row) = stored(&mut world, Tamper::Elsewhere)?;
        row["plain"] = serde_json::json!(id);
        row["n"] = serde_json::json!(n);
        world.socket.insert("sealedFiles", &[row])?;
        world.settle()?;
        files.push(id);
    }
    let files: [String; 2] = files
        .try_into()
        .map_err(|_| "not two envelopes are stored".to_owned())?;
    let before = [
        linked(&mut world, ALONE, &files[0])?,
        linked(&mut world, SECOND, &files[1])?,
    ];
    let unheld = Shown::Refused("EMBEDDED_UNHELD".to_owned(), String::new());
    if before.iter().any(|shown| *shown != unheld) {
        return Err(format!("a plain field names both, answered {before:?}"));
    }
    Ok((world, vault, files))
}

/// Each of [`mistaken`]'s rows, its sealed field then naming the envelope its plain one does, so the
/// files either row names gain none: the first by Alice's write, the second by Bob's own, offline.
/// What Bob's watches of the two URLs answer.
fn renamed(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, vault, _) = mistaken(pack, program, dir)?;
    rename(&mut world, 0, &vault, 2.0)?;
    world.settle()?;
    let other = shown(&world, ALONE);
    // going offline runs every watch again, so each answer is read before the next event
    world.network(1, false)?;
    rename(&mut world, 1, &vault, 3.0)?;
    world.settle()?;
    let after = [other, shown(&world, SECOND)];
    world.socket.close();
    eprintln!("tampered: renamed {after:?}");
    let mut pass = true;
    for (shown, name) in after.iter().zip([
        "a row whose plain field named an envelope and whose sealed field comes to name it too, by another member's write, opens it to a watch already refused it",
        "the same by the device's own write, offline",
    ]) {
        let unopened = u64::from(!matches!(shown, Shown::Returned(Value::String(_))));
        pass &= exact(ITEM, name, "files not opened", unopened, 0);
    }
    Ok(pass)
}

/// The call of `vaults:rename` by which device `at` names, in the sealed field of the vault's row
/// `n`, the file its plain field names.
fn renaming(world: &mut World, at: usize, vault: &Vault, n: f64) -> Result<Value, String> {
    let rows = object(&[("vault", vault.hosted.clone())]);
    let Value::Array(rows) = world.call(at, CallKind::Query, "vaults:attached", &rows)? else {
        return Err("vaults:attached answered no rows".to_owned());
    };
    let row = rows
        .iter()
        .find(|row| row.get("n") == Some(&Value::Float64(n)))
        .ok_or("the row is not listed")?;
    let of = |key: &str| row.get(key).cloned().ok_or("the row lacks a field");
    Ok(object(&[
        ("vault", vault.hosted.clone()),
        ("id", of("_id")?),
        ("file", of("plain")?),
    ]))
}

fn rename(world: &mut World, at: usize, vault: &Vault, n: f64) -> Result<(), String> {
    let args = renaming(world, at, vault, n)?;
    world.call(at, CallKind::Mutation, "vaults:rename", &args)?;
    Ok(())
}

/// Bob's device actions that read the URL of one of [`mistaken`]'s envelopes, await an effect, and
/// read it again: the first awaits a mutation of its own that names the envelope in the row's sealed
/// field, the second a `fetch` its host answers once Alice's write that does so has landed.
fn reread(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, vault, [first, second]) = mistaken(pack, program, dir)?;
    let args = object(&[
        ("id", Value::String(first)),
        ("rename", renaming(&mut world, 1, &vault, 2.0)?),
    ]);
    let nested = world.call(1, CallKind::Action, "local/files:fileReread", &args)?;
    world.peer_mut(1)?.driven.others = Some(Vec::new());
    let args = object(&[("id", Value::String(second))]);
    let call = drive(
        &mut world,
        CallKind::Action,
        "local/files:fileReread",
        &args,
    )?;
    let op = world
        .peer_mut(1)?
        .driven
        .others
        .take()
        .into_iter()
        .flatten()
        .find_map(|effect| match effect {
            CoreEffect::Fetch { op, .. } => Some(op),
            _ => None,
        })
        .ok_or("the action asked no fetch")?;
    rename(&mut world, 0, &vault, 3.0)?;
    world.settle()?;
    let driven = &mut world.peer_mut(1)?.driven;
    driven.drive(vec![CoreInput::Fetched {
        op,
        reply: Some(FetchReply {
            status: 200,
            status_text: String::new(),
            headers: Vec::new(),
            body: Vec::new(),
            url: String::new(),
        }),
        failure: None,
    }])?;
    let landed = match driven.settled(call) {
        Some(CoreAnswer::Returned { value }) => {
            Value::decode(&value).map_err(|_| "the action answered no value".to_owned())?
        }
        answer => return Err(format!("the action answered {answer:?}")),
    };
    world.socket.close();
    eprintln!("tampered: reread, its own write {nested:?}, a landing {landed:?}");
    let mut pass = true;
    for (read, name) in [nested, landed].iter().zip([
        "a device action refused a file's URL reads it once a mutation it ran names the file in a sealed field",
        "the same once another member's write that names it so lands while the action awaits",
    ]) {
        let [Value::Null, after] = read.as_array().unwrap_or_default() else {
            return Err(format!("the action's first read answered {read:?}"));
        };
        let unopened = u64::from(!matches!(after, Value::String(_)));
        pass &= exact(ITEM, name, "files not opened", unopened, 0);
    }
    Ok(pass)
}

/// The work of one read of a file's URL.
#[derive(Clone, Copy, Debug)]
struct Work {
    /// The audiences and fields it was tried under.
    tried: u64,
    /// The rows naming it that were asked.
    asked: u64,
}

/// What one call by Bob of `name` costs, and what it answered.
fn read(world: &mut World, kind: CallKind, name: &str, args: &Value) -> (Work, Option<Value>) {
    let counted = || {
        [&kernel::OPENINGS.tried, &kernel::OPENINGS.asked]
            .map(|count| count.load(Ordering::Relaxed))
    };
    let [tried, asked] = counted();
    let answered = world.loaded(1, kind, name, args);
    let [now, then] = counted();
    let work = Work {
        tried: now - tried,
        asked: then - asked,
    };
    (work, answered.ok().flatten())
}

/// An envelope `rows` rows of the vault name in the sealed field it was not sealed as, then one more
/// in the field it was, which opens it: what one query that reads its URL costs before, refused, and
/// what one that reads it for each of those rows does, and a device action that awaits after each.
fn shared(pack: &str, program: &str, dir: &Path, rows: u32) -> Result<[Work; 3], String> {
    let (mut world, vault) = shelved(pack, program, dir)?;
    let (file, mut row) = stored(&mut world, Tamper::Elsewhere)?;
    let sealed = row["file"].clone();
    let named: Vec<serde_json::Value> = (0..rows)
        .map(|at| {
            row["also"] = serde_json::json!(file);
            row["n"] = serde_json::json!(10.0 + f64::from(at));
            row.clone()
        })
        .collect();
    world.socket.insert("sealedFiles", &named)?;
    let listing = object(&[
        ("vault", vault.hosted.clone()),
        ("count", Value::Float64(f64::from(rows + 10))),
    ]);
    watch(&mut world, 1, SHARED, "vaults:attached", &listing)?;
    let link = object(&[("id", Value::String(file.clone()))]);
    let (once, url) = read(&mut world, CallKind::Query, "vaults:link", &link);
    if url.is_some() {
        return Err(format!("a field it was not sealed as answered {url:?}"));
    }
    let every = object(&[("vault", vault.hosted)]);
    let (each, count) = read(&mut world, CallKind::Query, "vaults:refused", &every);
    let reads = Value::Float64(f64::from(rows));
    let polling = object(&[
        ("id", Value::String(file.clone())),
        ("reads", reads.clone()),
    ]);
    let (polled, polls) = read(
        &mut world,
        CallKind::Action,
        "local/files:filePolled",
        &polling,
    );
    if [&count, &polls] != [&Some(reads.clone()), &Some(reads)] {
        return Err(format!(
            "{rows} rows' reads are refused {count:?} and {polls:?} times"
        ));
    }
    row["also"] = sealed;
    row["file"] = serde_json::json!(file);
    row["n"] = serde_json::json!(5.0);
    world.socket.insert("sealedFiles", &[row])?;
    world.settle()?;
    let (_, url) = read(&mut world, CallKind::Query, "vaults:link", &link);
    world.socket.close();
    if !matches!(url, Some(Value::String(_))) {
        return Err(format!("the field it was sealed as answered {url:?}"));
    }
    eprintln!("tampered: shared by {rows}: {once:?}, by a list {each:?}, by an action {polled:?}");
    Ok([once, each, polled])
}

/// The rows asked by one query that reads, for each of `rows` rows of the vault, the URL of the one
/// envelope they all name, while the sender's record it names is asked of the deployment.
fn loading(pack: &str, program: &str, dir: &Path, rows: u32) -> Result<u64, String> {
    let (mut world, vault) = shelved(pack, program, dir)?;
    let (file, mut row) = stored(&mut world, Tamper::Unfiled)?;
    let named: Vec<serde_json::Value> = (0..rows)
        .map(|at| {
            row["also"] = serde_json::json!(file);
            row["n"] = serde_json::json!(10.0 + f64::from(at));
            row.clone()
        })
        .collect();
    world.socket.insert("sealedFiles", &named)?;
    let listing = object(&[
        ("vault", vault.hosted.clone()),
        ("count", Value::Float64(f64::from(rows + 10))),
    ]);
    watch(&mut world, 1, SHARED, "vaults:attached", &listing)?;
    let every = object(&[("vault", vault.hosted)]);
    let asked = kernel::OPENINGS.asked.load(Ordering::Relaxed);
    let call = drive(&mut world, CallKind::Query, "vaults:refused", &every)?;
    let asked = kernel::OPENINGS.asked.load(Ordering::Relaxed) - asked;
    let answer = world.peer_mut(1)?.driven.settled(call);
    world.socket.close();
    eprintln!("tampered: loading, {rows} rows, {asked} asked, {answer:?}");
    if answer.is_some() || asked == 0 {
        return Err(format!(
            "{asked} rows asked and answered {answer:?} before the record's read"
        ));
    }
    Ok(asked)
}

fn grown(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let small = apart(dir, "small", |dir| shared(pack, program, dir, 100))?;
    let large = apart(dir, "large", |dir| shared(pack, program, dir, 1_000))?;
    let tried = flat(
        ITEM,
        "a read of a file whose rows, all of one vault, name it in a field it was not sealed as tries it once, however many they are, and a row that names it as it was sealed still opens it",
        "tries",
        100,
        small[0].tried,
        large[0].tried,
    );
    let asked = linear(
        ITEM,
        "a list of the rows naming a file no row opens, reading its URL for each, asks each row once",
        "rows asked",
        100,
        small[1].asked,
        large[1].asked,
    );
    let polled = linear(
        ITEM,
        "a device action that reads such a file's URL once for each of its rows, awaiting an effect after each, asks each row once",
        "rows asked",
        100,
        small[2].asked,
        large[2].asked,
    );
    let small = apart(dir, "few", |dir| loading(pack, program, dir, 100))?;
    let large = apart(dir, "many", |dir| loading(pack, program, dir, 1_000))?;
    let waited = linear(
        ITEM,
        "the same list asks each row once while the file's sender record is still loading",
        "rows asked",
        100,
        small,
        large,
    );
    Ok(tried & asked & polled & waited)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale tampered <bench pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("tampered"),
        PathBuf::from,
    );
    let played = [
        apart(&dir, "listed", |dir| listed(pack, program, dir)),
        apart(&dir, "unsealed", |dir| unsealed(pack, program, dir)),
        apart(&dir, "elsewhere", |dir| elsewhere(pack, program, dir)),
        apart(&dir, "renamed", |dir| renamed(pack, program, dir)),
        apart(&dir, "reread", |dir| reread(pack, program, dir)),
        apart(&dir, "grown", |dir| grown(pack, program, dir)),
    ];
    let mut pass = true;
    for played in played {
        pass &= played.unwrap_or_else(|error| {
            eprintln!("tampered: {error}");
            false
        });
    }
    ExitCode::from(u8::from(!pass))
}
