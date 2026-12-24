//! `tampered <bench pack> <socket> [dir]`: a list of sealed files beside one whose stored bytes were
//! replaced, over the bench application's deployment in process as `paired.rs` plays it
//! (docs/spec/fields/sealed.yaml, Served). Alice names two sealed files in the vault she shares with
//! Bob, and the deployment then holds a third row naming a copy of the first, altered and stated
//! sealed under its own sha256. Bob watches one query that reads every file's URL, as the notes
//! demo's `files:list` does: the run whose opening was refused answers that refusal, so the list
//! shows no file, though each other file's URL answers in a query of its own. A list whose handler
//! catches the refusal answers what the handler returned, the other files, and a file whose bytes are no envelope is refused
//! `forged`, never served as it is stored. An envelope opens under the vault the answer that
//! discloses its URL names, whichever row or field names the file, and is refused as unheld until an
//! answer names one (docs/spec/fields/sealed.yaml, Named). A file that does not open is tried once
//! for each file field of its vault's table, whatever the number of rows that name it.
//! A device action refused a file's URL reads it anew after each effect it awaits. A file or a value
//! that names a generation its keyring's log lacks is forged only as far as the deployment last
//! answered (docs/spec/sync/keys.yaml, Sender).

#![expect(clippy::use_debug, reason = "a red row says what each list answered")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use bench_driver::scale::driver::{base64, unbase64};
use bench_trace::{exact, flat, linear};
use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, FetchReply};
use value::Value;

use super::ordered::{Vault, apart, booted, filed, member, opened, watch};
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
/// Bob's watch of every row that names one file.
const SHARED: u32 = 9_113;
/// Bob's watch of a page of the list that catches a refusal.
const PAGED: u32 = 9_114;

/// Bob's watches of the list that returns a refused file's row, and of the one that throws it.
const SWAPPED: [u32; 2] = [9_115, 9_116];
/// The same, opened offline.
const REOPENED: [u32; 2] = [9_117, 9_118];
/// Bob's watch of the list that catches a refusal alone.
const FORGIVEN: u32 = 9_119;
/// Bob's watches of a file's URL and of a pay, each sealed under a generation not yet ordered.
const UNORDERED: [u32; 2] = [9_120, 9_121];
/// Bob's watch of the list of file rows that catches a refusal and then throws.
const RACKED: u32 = 9_122;
/// Bob's watch of the list that catches a refusal and returns each row it reads beside its URL.
const WHOLE: u32 = 9_123;

/// Where a sealed file's header names its sender's handle.
const HANDLE: usize = 2;
/// Where an envelope's header names its generation.
const GENERATION: usize = 1;

/// Who uploaded an envelope of [`Tamper::Unnamed`].
const STRANGER: &str = "stranger";

/// What stands in the altered file's place.
#[derive(Clone, Copy)]
enum Tamper {
    /// The envelope under a suite no version reads.
    Suite,
    /// Plain words behind the newest suite's number and a header no layout reads.
    Plain,
    /// The envelope as Alice sealed it, named by a row whose file field is not sealed.
    Elsewhere,
    /// The envelope, its last byte altered.
    Forged,
    /// The envelope as Alice sealed it, its uploader having filed its sender under no vault.
    Unnamed,
    /// The envelope under a handle no sender's record names.
    Unfiled,
    /// The envelope naming the generation the vault's next `Key` orders.
    Unordered,
}

impl Tamper {
    fn alter(self, sealed: &[u8]) -> Vec<u8> {
        let (suite, rest) = sealed.split_at(sealed.len().min(1));
        match self {
            Self::Suite => [&[0x4d], rest].concat(),
            Self::Plain => [suite, &[0xff; 10], b"words no member sealed"].concat(),
            Self::Elsewhere | Self::Unnamed => sealed.to_vec(),
            Self::Forged => {
                let (body, last) = sealed.split_at(sealed.len().saturating_sub(1));
                let last: Vec<u8> = last.iter().map(|byte| !byte).collect();
                [body, &last].concat()
            }
            Self::Unfiled => sealed
                .iter()
                .enumerate()
                .map(|(at, byte)| if at == HANDLE { !byte } else { *byte })
                .collect(),
            Self::Unordered => sealed
                .iter()
                .enumerate()
                .map(|(at, byte)| if at == GENERATION { byte + 1 } else { *byte })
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
    if matches!(tamper, Tamper::Unnamed) {
        upload["status"]["claim"] = serde_json::json!({ "kind": "open", "user": STRANGER });
    }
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
        Tamper::Suite
        | Tamper::Plain
        | Tamper::Forged
        | Tamper::Unnamed
        | Tamper::Unfiled
        | Tamper::Unordered => "sealedFiles",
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

/// The lists of Bob's that answer other than `files`: the two that catch a refusal, and the page.
fn left(world: &World, files: &[Value]) -> u64 {
    let files = Value::Array(files.to_vec());
    let page = match shown(world, PAGED) {
        Shown::Returned(page) => page.get("page").cloned(),
        _ => None,
    };
    let listed = Shown::Returned(files.clone());
    [CAUGHT, LATE]
        .into_iter()
        .filter(|watch| shown(world, *watch) != listed)
        .count() as u64
        + u64::from(page != Some(files))
}

fn listed(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, vault, refused) = world(pack, program, dir, Tamper::Suite)?;
    let caught = object(&[
        ("vault", vault.hosted.clone()),
        ("caught", Value::Boolean(true)),
    ]);
    watch(&mut world, 1, LATE, "vaults:linked", &caught)?;
    let opts = object(&[("numItems", Value::Float64(10.0)), ("cursor", Value::Null)]);
    let paged = object(&[("vault", vault.hosted.clone()), ("paginationOpts", opts)]);
    watch(&mut world, 1, PAGED, "vaults:leafed", &paged)?;
    watch(&mut world, 1, WHOLE, "vaults:racked", &caught)?;
    let files = alone(&mut world, &vault)?;
    eprintln!(
        "tampered: {:?}, alone {files:?}",
        [THROWN, CAUGHT, LATE, PAGED].map(|watch| shown(&world, watch))
    );
    let others = matches!(
        files.as_slice(),
        [Value::String(first), Value::Null, Value::String(last)] if first != last
    );
    let whole = exact(
        ITEM,
        "one refused file refuses the whole query that reads its URL, and no query of another file's alone",
        "wrong answers",
        u64::from(shown(&world, THROWN) != refusal("unsuited")) + u64::from(!others),
        0,
    );
    let online = exact(
        ITEM,
        "a watched list whose handler catches a file's refusal answers what the handler returned, one open before the file came, one opened after and a page of it",
        "lists left",
        left(&world, &files),
        0,
    );
    swap(&mut world, 1, &vault, 0)?;
    world.settle()?;
    world.network(1, false)?;
    let offline = exact(
        ITEM,
        "the same lists offline",
        "lists left",
        left(&world, &files),
        0,
    );
    let own = own(&mut world, &vault, &files)?;
    let rows = object(&[("vault", vault.hosted.clone())]);
    watch(&mut world, 0, ROWS, "vaults:attached", &rows)?;
    swap(&mut world, 0, &vault, 1)?;
    world.settle()?;
    let files = alone(&mut world, &vault)?;
    let lists = left(&world, &files);
    let thrown = shown(&world, THROWN) != Shown::Returned(Value::Array(files.clone()));
    world.socket.close();
    eprintln!("tampered: {refused} replaced, alone {files:?}");
    if files.contains(&Value::Null) {
        return Err("a file is refused once the altered one is replaced".to_owned());
    }
    let mended = exact(
        ITEM,
        "each of those lists, and the one that let the refusal out, answers every file once the refused one is replaced",
        "lists left",
        lists + u64::from(thrown),
        0,
    );
    Ok(whole & online & offline & own & mended)
}

/// Device `at` names the vault's first file in its row `to`, in order, in place of its own.
fn swap(world: &mut World, at: usize, vault: &Vault, to: usize) -> Result<(), String> {
    let rows = object(&[("vault", vault.hosted.clone())]);
    let Value::Array(rows) = world.call(at, CallKind::Query, "vaults:attached", &rows)? else {
        return Err("vaults:attached answered no rows".to_owned());
    };
    let of = |at: usize, key: &str| {
        rows.get(at)
            .and_then(|row| row.get(key))
            .cloned()
            .ok_or("the row lacks a field")
    };
    let args = object(&[
        ("vault", vault.hosted.clone()),
        ("id", of(to, "_id")?),
        ("file", of(0, "file")?),
    ]);
    world.call(at, CallKind::Mutation, "vaults:rename", &args)?;
    Ok(())
}

/// How many answers Bob's watches have published.
fn heard(world: &World) -> usize {
    let peer = world.peers.get(1);
    peer.and_then(|peer| peer.driven.published.as_ref())
        .map_or(0, Vec::len)
}

/// The failures Bob's `watches` published past the first `before` answers.
fn failures(world: &World, before: usize, watches: &[u32]) -> Vec<String> {
    let peer = world.peers.get(1);
    peer.and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flatten()
        .skip(before)
        .filter(|said| watches.iter().any(|watch| said.subscribers.contains(watch)))
        .filter_map(|said| match &said.answer {
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                Some(failure.message.clone())
            }
            _ => None,
        })
        .collect()
}

/// The URLs [`WHOLE`] shows, in order.
fn whole(world: &World) -> Vec<Option<Value>> {
    match shown(world, WHOLE) {
        Shown::Returned(Value::Array(items)) => {
            items.iter().map(|item| item.get("url").cloned()).collect()
        }
        _ => Vec::new(),
    }
}

/// Bob, offline, names the vault's first file in its last row, whose lists still catch the refusal
/// of the second, and reconnects. The three that return no row keep the answer they showed whole,
/// each file's own URL in it, until the deployment answers the write; the one that returns every row
/// it reads shows the write at once (docs/spec/queries/watches.yaml, Unreturned, Holds;
/// docs/spec/fields/sealed.yaml, Served).
fn own(world: &mut World, vault: &Vault, files: &[Value]) -> Result<bool, String> {
    let [first, refused, _] = files else {
        return Err(format!("the vault lists {} files", files.len()));
    };
    let files = [first.clone(), refused.clone(), first.clone()];
    let written: Vec<_> = files.iter().cloned().map(Some).collect();
    let lists = |world: &World| [CAUGHT, LATE, PAGED].map(|watch| shown(world, watch));
    let before = lists(world);
    swap(world, 1, vault, 2)?;
    let offline = lists(world);
    let own = whole(world);
    eprintln!("tampered: own write, before {before:?}, offline {offline:?}, by rows {own:?}");
    let moved = before.iter().zip(&offline).filter(|(was, now)| was != now);
    let kept = exact(
        ITEM,
        "the same lists, which return no row, keep their answer whole over the device's own offline write to a row of theirs, each file's own URL in it",
        "lists moved",
        moved.count() as u64,
        0,
    );
    let covered = exact(
        ITEM,
        "a list that returns each row beside its file's URL shows that write at once, the newly named file's own URL in it",
        "lists left",
        u64::from(own != written),
        0,
    );
    world.network(1, true)?;
    let mut late = left(world, &files);
    world.settle()?;
    late += left(world, &files) + u64::from(whole(world) != written);
    eprintln!(
        "tampered: own write landed, {late} left, {:?}",
        lists(world)
    );
    let landed = exact(
        ITEM,
        "each of those lists shows the write as the device reconnects and once it settles",
        "lists left",
        late,
        0,
    );
    let before = heard(world);
    filed(world, 1, vault, 4.0)?;
    world.settle()?;
    swap(world, 1, vault, 3)?;
    world.settle()?;
    let failed = failures(world, before, &[CAUGHT, LATE, PAGED]);
    let files = alone(world, vault)?;
    let lists = left(world, &files);
    eprintln!(
        "tampered: added, {lists} left, failed {failed:?}, {} files",
        files.len()
    );
    let added = exact(
        ITEM,
        "the same lists as the device adds a file and names another in its place, online: no answer is a failure, and the last holds what it named",
        "answers wrong",
        failed.len() as u64 + lists + u64::from(files.len() != 4),
        0,
    );
    Ok(kept & covered & landed & added)
}

/// Bob, offline, names the vault's first file in its last row: his list that catches the refusal
/// keeps the deployment's copy, its last file the old one, until the write lands
/// (docs/spec/queries/watches.yaml, Unreturned).
fn unpushed(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, vault, _) = world(pack, program, dir, Tamper::Suite)?;
    let files = alone(&mut world, &vault)?;
    let first = files.first().ok_or("the vault lists no file")?.clone();
    world.network(1, false)?;
    swap(&mut world, 1, &vault, 2)?;
    let kept = shown(&world, CAUGHT);
    world.network(1, true)?;
    world.settle()?;
    let landed = shown(&world, CAUGHT);
    world.socket.close();
    eprintln!("tampered: unpushed {kept:?}, landed {landed:?}");
    let copied = matches!(
        &kept,
        Shown::Returned(Value::Array(urls))
            if matches!(urls.as_slice(), [head, Value::Null, Value::String(_)] if *head == first)
                && urls.last() != Some(&first)
    );
    let copied = exact(
        ITEM,
        "a list that catches a refusal keeps the deployment's copy over the device's own offline write until the write lands",
        "lists showing the write",
        u64::from(!copied),
        0,
    );
    let answer = Shown::Returned(Value::Array(vec![first.clone(), Value::Null, first]));
    let landed = exact(
        ITEM,
        "the same list answers the write once it lands",
        "lists left",
        u64::from(landed != answer),
        0,
    );
    Ok(copied & landed)
}

/// Bob, offline, deletes the vault's first file row while his list of the rows catches the refusal of
/// another and throws: the deployment's copy stands offline as it was sent, and the row leaves once
/// the delete lands (docs/spec/queries/watches.yaml, Unreturned).
fn dropped(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, vault, _) = world(pack, program, dir, Tamper::Suite)?;
    let args = object(&[("vault", vault.hosted)]);
    watch(&mut world, 1, RACKED, "vaults:racked", &args)?;
    let rows = |world: &World| match shown(world, RACKED) {
        Shown::Returned(Value::Array(items)) => (items.iter())
            .map(|item| item.get("row").and_then(|row| row.get("_id")).cloned())
            .collect(),
        other => {
            eprintln!("tampered: dropped {other:?}");
            Vec::new()
        }
    };
    let before = rows(&world);
    let [Some(first), left @ ..] = before.as_slice() else {
        return Err("bob's list returns no row".to_owned());
    };
    world.network(1, false)?;
    let args = object(&[("id", first.clone())]);
    world.call(1, CallKind::Mutation, "vaults:unfile", &args)?;
    let offline = rows(&world);
    world.network(1, true)?;
    world.settle()?;
    let landed = rows(&world);
    world.socket.close();
    eprintln!("tampered: dropped {before:?}, offline {offline:?}, landed {landed:?}");
    Ok(exact(
        ITEM,
        "a list whose run catches a refusal and then throws keeps the deployment's copy offline over a row of it the device deleted, until the delete lands",
        "lists left",
        u64::from(offline != before) + u64::from(landed != left),
        0,
    ))
}

/// A row of the vault naming a forged file, which another query of Bob's returns, and his queries
/// that catch its refusal and then return the row, or throw it: the deployment's run, which refuses
/// no file, returns no row, so neither does his, the refused file's URL null in its answer.
fn swapped(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, vault, _) = world(pack, program, dir, Tamper::Plain)?;
    let files = alone(&mut world, &vault)?;
    let open = |world: &mut World, watches: [u32; 2]| {
        for (at, thrown) in watches.into_iter().zip([false, true]) {
            let args = object(&[
                ("vault", vault.hosted.clone()),
                ("thrown", Value::Boolean(thrown)),
            ]);
            watch(world, 1, at, "vaults:swapped", &args)?;
        }
        Ok::<(), String>(())
    };
    let wrong = |world: &World, watches: &[u32]| {
        let shown: Vec<_> = watches.iter().map(|at| shown(world, *at)).collect();
        eprintln!("tampered: swapped {shown:?}");
        shown
            .iter()
            .filter(|shown| {
                !matches!(
                    shown,
                    Shown::Returned(Value::Array(urls))
                        if matches!(urls.as_slice(), [first, Value::Null, Value::String(_)]
                            if files.first() == Some(first))
                )
            })
            .count() as u64
    };
    open(&mut world, SWAPPED)?;
    let online = wrong(&world, &SWAPPED);
    world.network(1, false)?;
    open(&mut world, REOPENED)?;
    let offline = wrong(&world, &[SWAPPED, REOPENED].concat());
    world.socket.close();
    let name = "a query that catches a forged file's refusal and then returns the file's row, or throws it, which the deployment's answer withholds, shows that answer, no URL in it for the file";
    let online = exact(ITEM, name, "watches showing another answer", online, 0);
    let offline = exact(
        ITEM,
        "the same offline, watched before and opened after",
        "watches showing another answer",
        offline,
        0,
    );
    Ok(online & offline)
}

/// No query of Bob's returned a row of the vault but the refused file's: the others came by the
/// vault's room, their files not. What his page of the list that catches the refusal answers, the
/// deployment's three files and not the ones his run finds.
fn partial(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    for n in [0.0, 1.0] {
        filed(&mut world, 0, &vault, n)?;
        world.settle()?;
    }
    let (id, mut row) = stored(&mut world, Tamper::Plain)?;
    row["file"] = serde_json::json!(id);
    row["n"] = serde_json::json!(-1.0);
    // the first row's tag of the vault's room, by which Bob's device would file the two as one
    if let Some(embedded) = row["embedded"].as_object_mut() {
        embedded.remove("room");
    }
    world.socket.insert("sealedFiles", &[row])?;
    let first = object(&[
        ("vault", vault.hosted.clone()),
        ("count", Value::Float64(1.0)),
    ]);
    watch(&mut world, 1, ROWS, "vaults:attached", &first)?;
    let opts = object(&[("numItems", Value::Float64(10.0)), ("cursor", Value::Null)]);
    let paged = object(&[("vault", vault.hosted), ("paginationOpts", opts)]);
    watch(&mut world, 1, PAGED, "vaults:leafed", &paged)?;
    let answer = shown(&world, PAGED);
    world.socket.close();
    eprintln!("tampered: partial {answer:?}");
    let page = match &answer {
        Shown::Returned(page) => page.get("page").and_then(Value::as_array),
        _ => None,
    };
    let whole = matches!(
        page,
        Some([Value::Null, Value::String(_), Value::String(_)])
    );
    Ok(exact(
        ITEM,
        "a page whose handler catches a refusal, on a device that holds the refused file and not the page's others, answers each of them as the deployment's does",
        "pages answering otherwise",
        u64::from(!whole),
        0,
    ))
}

/// Bob, offline, names the vault's first file in its last row, so his list keeps the deployment's
/// copy, and no run of his opens the last file it names, which his device holds: how many of its URLs
/// are the deployment's, of an envelope.
fn unopened(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, vault) = shelved(pack, program, dir)?;
    let list = object(&[
        ("vault", vault.hosted.clone()),
        ("caught", Value::Boolean(false)),
    ]);
    watch(&mut world, 1, THROWN, "vaults:linked", &list)?;
    filed(&mut world, 0, &vault, 2.0)?;
    world.settle()?;
    let before = Shown::Returned(Value::Array(alone(&mut world, &vault)?));
    if shown(&world, THROWN) != before {
        return Err("bob's list answers not every file".to_owned());
    }
    world.network(1, false)?;
    swap(&mut world, 1, &vault, 2)?;
    let after = shown(&world, THROWN);
    world.socket.close();
    eprintln!("tampered: unopened {after:?}");
    Ok(exact(
        ITEM,
        "a list that keeps the deployment's copy names the device's own URL for each sealed file the device holds, one its run no longer opens included",
        "lists naming an envelope's URL",
        u64::from(after != before),
        0,
    ))
}

/// Alice adds a file past the refused one while Bob watches a list that catches a refusal and lets
/// any other error out: every answer he hears until the file has landed.
fn awaited(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, vault, _) = world(pack, program, dir, Tamper::Plain)?;
    let list = object(&[("vault", vault.hosted.clone())]);
    watch(&mut world, 1, FORGIVEN, "vaults:forgiven", &list)?;
    let before = heard(&world);
    filed(&mut world, 0, &vault, 4.0)?;
    world.settle()?;
    let failed = failures(&world, before, &[FORGIVEN]);
    let files = Shown::Returned(Value::Array(alone(&mut world, &vault)?));
    let answer = shown(&world, FORGIVEN);
    world.socket.close();
    eprintln!("tampered: awaited {failed:?}, {answer:?}");
    Ok(exact(
        ITEM,
        "a query that catches one file's refusal and then reads another still downloading loads, no failure shown, and answers once it lands",
        "answers wrong",
        failed.len() as u64 + u64::from(answer != files),
        0,
    ))
}

/// The vault's secret stored again, its pay naming the generation the vault's next `Key` orders:
/// its id.
fn repaid(world: &mut World) -> Result<String, String> {
    let mut row = world
        .socket
        .rows("secrets")?
        .into_iter()
        .next()
        .ok_or("the deployment holds no secret")?;
    let pay = row["pay"]["$bytes"].as_str().ok_or("a pay is no bytes")?;
    let pay = Tamper::Unordered.alter(&unbase64(pay));
    let named = row.as_object_mut().ok_or("a row is no object")?;
    let before = named.remove("_id");
    named.remove("_creationTime");
    named.remove("embedded");
    row["pay"] = serde_json::json!({ "$bytes": base64(&pay) });
    row["n"] = serde_json::json!(7.0);
    world.socket.insert("secrets", &[row])?;
    world.settle()?;
    world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| Some(&row["_id"]) != before.as_ref() && row["n"] == 7.0)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or_else(|| "the altered secret is not stored".to_owned())
}

/// A file and a pay of the vault that name a generation no `Key` has ordered, which Bob watches,
/// the file offline first, until Alice's removal of Carol orders it: what each answers.
fn unordered(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut world = booted(pack, program, dir, &["bob", "carol"])?;
    let vault = opened(&mut world, 2, RUN)?;
    let carol = member(&mut world, &vault.local, "carol")?;
    filed(&mut world, 0, &vault, 0.0)?;
    world.settle()?;
    let rows = object(&[("vault", vault.hosted.clone())]);
    watch(&mut world, 1, ROWS, "vaults:attached", &rows)?;
    let file = planted(&mut world, Tamper::Unordered)?;
    let secret = repaid(&mut world)?;
    let link = object(&[("id", Value::String(file))]);
    let secret = object(&[("secret", Value::String(secret))]);
    let [linked, sealed] = UNORDERED;
    let both = |world: &World| UNORDERED.map(|at| shown(world, at));
    world.network(1, false)?;
    watch(&mut world, 1, linked, "vaults:link", &link)?;
    let offline = shown(&world, linked);
    let before = heard(&world);
    world.network(1, true)?;
    watch(&mut world, 1, sealed, "vaults:secret", &secret)?;
    let online = both(&world);
    let refused = failures(&world, before, &UNORDERED);
    world.network(1, false)?;
    let after = both(&world);
    world.network(1, true)?;
    world.settle()?;
    let before = heard(&world);
    world.call(
        0,
        CallKind::Mutation,
        "vaults:remove",
        &object(&[("vault", vault.local), ("user", Value::String(carol))]),
    )?;
    world.settle()?;
    let again = failures(&world, before, &UNORDERED)
        .iter()
        .filter(|failure| failure.contains("does not authenticate"))
        .count() as u64;
    let landed = both(&world);
    world.socket.close();
    eprintln!(
        "tampered: unordered offline {offline:?}, online {online:?} by {refused:?}, offline again {after:?}, landed {landed:?}"
    );
    let unheld = Shown::Refused("EMBEDDED_UNHELD".to_owned(), String::new());
    let [linked, sealed] = &landed;
    let delivered =
        matches!(sealed, Shown::Returned(row) if matches!(row.get("pay"), Some(Value::Bytes(_))));
    let forged = |shown: &[Shown; 2]| {
        shown
            .iter()
            .filter(|shown| **shown != refusal("forged"))
            .count() as u64
    };
    let mut pass = true;
    for (name, wrong) in [
        (
            "a sealed file naming a generation its keyring's log lacks is unheld to a device offline",
            u64::from(offline != unheld),
        ),
        (
            "online it and a sealed value naming one are each forged once a read of the log asked after it was met answers, no other failure shown",
            forged(&online) + (refused.len() as u64).abs_diff(2),
        ),
        (
            "each stays forged as the device goes offline again",
            forged(&after),
        ),
        (
            "the landing of the `Key` that orders the generation runs each again, neither forged nor its refusal shown again",
            u64::from(*linked != unheld) + u64::from(!delivered) + again,
        ),
    ] {
        pass &= exact(ITEM, name, "answers wrong", wrong, 0);
    }
    Ok(pass)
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

/// An envelope only a row's plain field names: what Bob's watch of its URL alone answers.
fn elsewhere(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, _, file) = world(pack, program, dir, Tamper::Elsewhere)?;
    let shown = linked(&mut world, &file)?;
    world.socket.close();
    eprintln!("tampered: elsewhere {shown:?}");
    Ok(exact(
        ITEM,
        "an envelope only a row's plain field names opens to a member of the vault the answer names",
        "files not opened",
        u64::from(!matches!(shown, Shown::Returned(Value::String(_)))),
        0,
    ))
}

/// The answer of Bob's watch of one file's URL.
fn linked(world: &mut World, file: &str) -> Result<Shown, String> {
    let link = object(&[("id", Value::String(file.to_owned()))]);
    watch(world, 1, ALONE, "vaults:link", &link)?;
    Ok(shown(world, ALONE))
}

/// The world where a row of the vault names an envelope no answer names the vault of, which refuses
/// Bob's watch of its URL: with the file's id.
fn unnamed(pack: &str, program: &str, dir: &Path) -> Result<(World, String), String> {
    let (mut world, _) = shelved(pack, program, dir)?;
    let file = planted(&mut world, Tamper::Unnamed)?;
    let before = linked(&mut world, &file)?;
    if before != Shown::Refused("EMBEDDED_UNHELD".to_owned(), String::new()) {
        return Err(format!("no answer names its vault, answered {before:?}"));
    }
    Ok((world, file))
}

/// Files the sender the envelope's header names for [`STRANGER`] too, as his append would, under
/// its own vault or `under` another.
fn name(world: &mut World, under: Option<&Vault>) -> Result<(), String> {
    let handle = world
        .socket
        .rows("uploads")?
        .into_iter()
        .find(|upload| upload["status"]["claim"]["user"] == STRANGER)
        .ok_or("the deployment holds no such upload")?["sealed"]
        .clone();
    let mut filing = world
        .socket
        .rows("filings")?
        .into_iter()
        .find(|filing| filing["handle"] == handle)
        .ok_or("the deployment holds no filing of the sender")?;
    let named = filing.as_object_mut().ok_or("a filing is no object")?;
    named.remove("_id");
    named.remove("_creationTime");
    filing["user"] = serde_json::json!(STRANGER);
    if let Some(Vault { local, .. }) = under {
        filing["row"] = serde_json::json!(local.as_str().ok_or("a vault has no id")?);
    }
    world.socket.insert("filings", &[filing])?;
    world.settle()
}

/// The envelope of [`unnamed`] once its uploader files its sender under the vault: what Bob's watch
/// of its URL, refused before, answers.
fn named(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, _) = unnamed(pack, program, dir)?;
    name(&mut world, None)?;
    let after = shown(&world, ALONE);
    world.socket.close();
    eprintln!("tampered: named {after:?}");
    Ok(exact(
        ITEM,
        "an envelope no answer names the vault of, refused unheld, opens to the watch already refused it once an answer names it",
        "files not opened",
        u64::from(!matches!(after, Shown::Returned(Value::String(_)))),
        0,
    ))
}

/// An envelope of the first vault Bob shares with Alice, sealed by device `by`, stored again by one
/// whose filing names the vault its sender stands in, or `crossed` the second they share: whether
/// Bob's watch of its URL opens it.
fn crossed(
    pack: &str,
    program: &str,
    dir: &Path,
    (by, crossed): (usize, bool),
) -> Result<bool, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    filed(&mut world, by, &vault, 0.0)?;
    world.settle()?;
    let other = opened(&mut world, 1, "crossed")?;
    let rows = object(&[("vault", vault.hosted.clone())]);
    watch(&mut world, 1, ROWS, "vaults:attached", &rows)?;
    let file = planted(&mut world, Tamper::Unnamed)?;
    name(&mut world, crossed.then_some(&other))?;
    let shown = linked(&mut world, &file)?;
    world.socket.close();
    eprintln!("tampered: sealed by device {by}, crossed {crossed}: {shown:?}");
    Ok(matches!(shown, Shown::Returned(Value::String(_))))
}

/// docs/spec/fields/sealed.yaml, Served: an envelope opens by the sender its header names, in the
/// vault the answer names and in no other its reader holds.
fn elsewhere_named(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut shut, mut let_through) = (0, 0);
    for by in [0, 1] {
        for other in [false, true] {
            let open = apart(dir, &format!("{by}{other}"), |dir| {
                crossed(pack, program, dir, (by, other))
            })?;
            shut += u64::from(!other && !open);
            let_through += u64::from(other && open);
        }
    }
    let honest = exact(
        ITEM,
        "an envelope its reader or another member sealed, stored again by a stranger, opens where the answer names the vault its header's sender stands in",
        "files not opened",
        shut,
        0,
    );
    let named = exact(
        ITEM,
        "the same envelope stays shut where the answer names another vault its reader sits in",
        "files opened",
        let_through,
        0,
    );
    Ok(honest & named)
}

/// Bob's device action that reads the URL of [`unnamed`]'s envelope, awaits a `fetch` its host
/// answers once an answer naming the vault has landed, and reads it again.
fn reread(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, file) = unnamed(pack, program, dir)?;
    world.peer_mut(1)?.driven.others = Some(Vec::new());
    let args = object(&[("id", Value::String(file))]);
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
    name(&mut world, None)?;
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
    eprintln!("tampered: reread {landed:?}");
    let [Value::Null, after] = landed.as_array().unwrap_or_default() else {
        return Err(format!("the action's first read answered {landed:?}"));
    };
    Ok(exact(
        ITEM,
        "a device action refused a file's URL reads it once an answer naming its vault lands while the action awaits",
        "files not opened",
        u64::from(!matches!(after, Value::String(_))),
        0,
    ))
}

/// The audiences and fields one call by Bob of `name` tried a file under, and what it answered.
fn read(world: &mut World, kind: CallKind, name: &str, args: &Value) -> (u64, Option<Value>) {
    let tried = kernel::OPENINGS.tried.load(Ordering::Relaxed);
    let answered = world.loaded(1, kind, name, args);
    let tried = kernel::OPENINGS.tried.load(Ordering::Relaxed) - tried;
    (tried, answered.ok().flatten())
}

/// How many items of the list `answer` hold `value` at `field`. Each list returns every row it reads,
/// so its device's own run answers it (docs/spec/queries/watches.yaml, Unreturned).
fn counted(answer: Option<&Value>, field: &str, value: &Value) -> usize {
    (answer.and_then(Value::as_array).unwrap_or_default().iter())
        .filter(|item| item.get(field) == Some(value))
        .count()
}

/// An altered envelope `rows` rows of the vault name: what one query that reads its URL costs, what
/// one that reads it for each of those rows does, and a device action that awaits after each.
fn shared(pack: &str, program: &str, dir: &Path, rows: u32) -> Result<[u64; 3], String> {
    let (mut world, vault) = shelved(pack, program, dir)?;
    let (file, mut row) = stored(&mut world, Tamper::Forged)?;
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
        return Err(format!("an altered envelope answered {url:?}"));
    }
    let every = object(&[("vault", vault.hosted)]);
    let (each, listed) = read(&mut world, CallKind::Query, "vaults:refused", &every);
    let refused = counted(listed.as_ref(), "refused", &Value::Boolean(true));
    let reads = Value::Float64(f64::from(rows));
    let polling = object(&[("id", Value::String(file)), ("reads", reads.clone())]);
    let (polled, polls) = read(
        &mut world,
        CallKind::Action,
        "local/files:filePolled",
        &polling,
    );
    if refused != rows as usize || polls != Some(reads) {
        return Err(format!(
            "{rows} rows' reads are refused {refused} and {polls:?} times"
        ));
    }
    world.socket.close();
    eprintln!("tampered: shared by {rows}: {once:?}, by a list {each:?}, by an action {polled:?}");
    Ok([once, each, polled])
}

/// The tries of one query that reads, for each of `rows` rows of the vault, the URL of the one
/// envelope they all name, from its first run through the read of the sender's record it names, which
/// takes more than the same query does once that record is read.
fn loading(pack: &str, program: &str, dir: &Path, rows: u32) -> Result<u64, String> {
    let (mut world, vault) = shelved(pack, program, dir)?;
    let (file, mut row) = stored(&mut world, Tamper::Unfiled)?;
    let named: Vec<serde_json::Value> = (0..rows)
        .map(|at| {
            row["file"] = serde_json::json!(file);
            row["n"] = serde_json::json!(10.0 + f64::from(at));
            row.clone()
        })
        .collect();
    world.socket.insert("sealedFiles", &named)?;
    let every = object(&[
        ("vault", vault.hosted),
        ("caught", Value::Boolean(true)),
        ("count", Value::Float64(f64::from(rows + 10))),
    ]);
    let (first, answer) = read(&mut world, CallKind::Query, "vaults:racked", &every);
    let (again, _) = read(&mut world, CallKind::Query, "vaults:racked", &every);
    world.socket.close();
    let refused = counted(answer.as_ref(), "url", &Value::Null);
    if refused != rows as usize || first <= again {
        return Err(format!(
            "{first} tries, then {again} once the record is read, {refused} of {rows} refused"
        ));
    }
    Ok(first)
}

fn grown(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let small = apart(dir, "small", |dir| shared(pack, program, dir, 100))?;
    let large = apart(dir, "large", |dir| shared(pack, program, dir, 1_000))?;
    let once = flat(
        ITEM,
        "a read of a file that does not open tries it once for each file field of its vault's table, however many rows name it",
        "tries",
        100,
        small[0],
        large[0],
    );
    let listed = flat(
        ITEM,
        "a list of the rows naming such a file, reading its URL for each, tries it as often as one read does",
        "tries",
        100,
        small[1],
        large[1],
    );
    let polled = linear(
        ITEM,
        "a device action that reads such a file's URL once for each of its rows, awaiting an effect after each, tries it once a read",
        "tries",
        100,
        small[2],
        large[2],
    );
    let waited = flat(
        ITEM,
        "the same list tries it as often, however many rows name it, while the file's sender record is still loading",
        "tries",
        100,
        apart(dir, "few", |dir| loading(pack, program, dir, 100))?,
        apart(dir, "many", |dir| loading(pack, program, dir, 1_000))?,
    );
    Ok(once & listed & polled & waited)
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
        apart(&dir, "unpushed", |dir| unpushed(pack, program, dir)),
        apart(&dir, "dropped", |dir| dropped(pack, program, dir)),
        apart(&dir, "swapped", |dir| swapped(pack, program, dir)),
        apart(&dir, "partial", |dir| partial(pack, program, dir)),
        apart(&dir, "unopened", |dir| unopened(pack, program, dir)),
        apart(&dir, "awaited", |dir| awaited(pack, program, dir)),
        apart(&dir, "unordered", |dir| unordered(pack, program, dir)),
        apart(&dir, "unsealed", |dir| unsealed(pack, program, dir)),
        apart(&dir, "elsewhere", |dir| elsewhere(pack, program, dir)),
        apart(&dir, "named", |dir| named(pack, program, dir)),
        apart(&dir, "crossed", |dir| elsewhere_named(pack, program, dir)),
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
