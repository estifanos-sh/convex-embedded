//! `tampered <bench pack> <socket> [dir]`: a list of sealed files beside one whose stored bytes were
//! replaced, over the bench application's deployment in process as `paired.rs` plays it
//! (docs/spec/fields/sealed.yaml, Served). Alice names two sealed files in the vault she shares with
//! Bob, and the deployment then holds a third row naming a copy of the first, altered and stated
//! sealed under its own sha256. Bob watches one query that reads every file's URL, as the notes
//! demo's `files:list` does: the run whose opening was refused answers that refusal, so the list
//! shows no file, though each other file's URL answers in a query of its own. A list whose handler
//! catches the refusal answers what the handler returned, the other files, and a file whose bytes are no envelope is refused
//! `forged`, never served as it is stored.

#![expect(clippy::use_debug, reason = "a red row says what each list answered")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::exact;
use binding::{CallKind, CoreAnswer};
use value::Value;

use super::ordered::{Vault, apart, booted, filed, opened, watch};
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

/// What stands in the altered file's place.
#[derive(Clone, Copy)]
enum Tamper {
    /// The envelope under a suite no version reads.
    Suite,
    /// Plain words behind the newest suite's number and a header no layout reads.
    Plain,
}

impl Tamper {
    fn alter(self, sealed: &[u8]) -> Vec<u8> {
        let (suite, rest) = sealed.split_at(sealed.len().min(1));
        match self {
            Self::Suite => [&[0x4d], rest].concat(),
            Self::Plain => [suite, &[0xff; 10], b"words no member sealed"].concat(),
        }
    }
}

/// Stores the vault's first file again as `tamper` alters it, a row of the vault naming it: its id.
fn planted(world: &mut World, tamper: Tamper) -> Result<String, String> {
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
    row["file"] = serde_json::json!(id);
    row["n"] = serde_json::json!(0.5);
    if let Some(embedded) = row["embedded"].as_object_mut() {
        embedded.remove("lineage");
    }
    world.socket.insert("uploads", &[upload])?;
    world.socket.insert("sealedFiles", &[row])?;
    world.settle()?;
    Ok(id)
}

/// The world where Bob, a member, watches the vault's files, the first of them stored again as
/// `tamper` alters it.
fn world(pack: &str, program: &str, dir: &Path, tamper: Tamper) -> Result<(World, Vault), String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    filed(&mut world, 0, &vault, 0.0)?;
    world.settle()?;
    filed(&mut world, 0, &vault, 1.0)?;
    world.settle()?;
    let listing = |caught: bool| {
        object(&[
            ("vault", vault.hosted.clone()),
            ("caught", Value::Boolean(caught)),
        ])
    };
    let rows = object(&[("vault", vault.hosted.clone())]);
    watch(&mut world, 1, ROWS, "vaults:attached", &rows)?;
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
    planted(&mut world, tamper)?;
    Ok((world, vault))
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
    let (mut world, vault) = world(pack, program, dir, Tamper::Suite)?;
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

fn unsealed(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let (mut world, _) = world(pack, program, dir, Tamper::Plain)?;
    let file = world
        .socket
        .rows("sealedFiles")?
        .iter()
        .find(|row| row["n"] == 0.5)
        .and_then(|row| row["file"].as_str().map(str::to_owned))
        .ok_or("the planted row is not stored")?;
    watch(
        &mut world,
        1,
        ALONE,
        "vaults:link",
        &object(&[("id", Value::String(file))]),
    )?;
    let alone = shown(&world, ALONE);
    world.socket.close();
    eprintln!("tampered: no envelope {alone:?}");
    Ok(exact(
        ITEM,
        "a file stated sealed whose stored bytes are no envelope is refused forged, never served as it is stored",
        "files not refused",
        u64::from(alone != refusal("forged")),
        0,
    ))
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
