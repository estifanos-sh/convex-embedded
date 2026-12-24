//! `linked <pack> <socket> [dir]`: a file whose URL a query answers, no row naming it returned, over
//! the bench application's deployment in process as `paired.rs` plays it. Alice stores an image, and
//! she and Bob each watch a query that answers its URL alone; each then opens the query again
//! offline, from a fresh core, which shows the image from the device's own store
//! (docs/spec/files/hosted.yaml, Rows; docs/spec/fields/sealed.yaml, Served). Then Bob writes the
//! file's URL into a row of his own as text and lists it, which plain Convex answers as the text it
//! is, no function having asked for the file. Then the row naming a file Bob is answered the URL of
//! is removed, the file still stored, and his device lets its bytes go. Then a query asks for the
//! file a row it hides names and returns nothing of it: plain Convex answers that alike over a
//! file, a deleted one and none. Where it returns the deleted file's id, the answer's file list
//! says the file is gone, which plain Convex tells no client (docs/spec/files/hosted.yaml, Gone).
//! The callers of one query that answers a sealed file's URL are each told its vault as their seat
//! in it allows (docs/spec/fields/sealed.yaml, Named). Beside them, a member lists a row a
//! co-member's device told theirs by their link, and asks for the URL of the file it names
//! (docs/spec/storage/ids.md, Files, Reached).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer};
use value::Value;

use super::ordered::{booted, filed, opened, watch};
use super::{World, object};
use crate::scale::scratch;
use crate::scale::withheld::answered;

const RUN: &str = "linked";
/// The watch of the query that answers the file's URL.
const LINK: u32 = 9_301;
/// What a query that answers no URL is shown as.
const NULL: &str = "null";
/// The bytes of a plain file.
const FILE: usize = 64;

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// The row `n` of `run` that names a file Alice stores, by the file's hosted id.
fn stored(world: &mut World, run: &str) -> Result<String, String> {
    let args = object(&[
        ("run", text(run)),
        ("n", Value::Float64(0.0)),
        ("bytes", Value::Bytes(vec![7; FILE])),
        ("type", text("text/plain")),
    ]);
    world.call(0, CallKind::Mutation, "attachments:store", &args)?;
    world.settle()?;
    (world.socket.rows("attachments")?.iter())
        .find(|row| row["run"] == run)
        .and_then(|row| row["file"].as_str().map(str::to_owned))
        .ok_or_else(|| format!("the deployment holds no file of {run}"))
}

/// What each publication of the query on device `at` answers, in order: its URL, alone or as its
/// one item, or [`NULL`]; none where it loads or is refused.
fn shown(world: &World, at: usize) -> Vec<Option<String>> {
    let published = world.peers.get(at).map(|peer| &peer.driven.published);
    (published.into_iter().flatten().flatten())
        .filter(|publication| publication.subscribers.contains(&LINK))
        .map(|publication| {
            let CoreAnswer::Returned { value } = publication.answer.as_ref()? else {
                return None;
            };
            let answer = Value::decode(value).ok()?;
            let url = match &answer {
                Value::Array(urls) => urls.first()?,
                url => url,
            };
            Some(url.as_str().unwrap_or(NULL).to_owned())
        })
        .collect()
}

/// The devices whose watch of an image's URL ends on none of their own, or on the way shows another
/// (docs/spec/files/hosted.yaml, Install): `online`, and once each opens the query again offline.
#[derive(Default)]
struct Imaged {
    online: Vec<String>,
    offline: Vec<String>,
}

fn imaged(pack: &str, program: &str, dir: &Path, sealed: bool) -> Result<Imaged, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let (query, args) = if sealed {
        let vault = opened(&mut world, 1, RUN)?;
        filed(&mut world, 0, &vault, 0.0)?;
        world.settle()?;
        let args = object(&[("vault", vault.hosted), ("caught", Value::Boolean(false))]);
        ("vaults:linked", args)
    } else {
        let file = stored(&mut world, RUN)?;
        ("attachments:link", object(&[("id", text(&file))]))
    };
    let mut imaged = Imaged::default();
    let kind = if sealed { "sealed" } else { "plain" };
    for (at, user) in ["alice", "bob"].into_iter().enumerate() {
        let apart = |world: &World, apart: &mut Vec<String>| {
            let urls = shown(world, at);
            let own = |url: &String| url != NULL && !url.contains("/files/");
            if !urls.last().is_some_and(Option::is_some) || !urls.iter().flatten().all(own) {
                apart.push(format!("{user} {kind} {urls:?}"));
            }
        };
        world.peers.get_mut(at).ok_or("no device")?.driven.published = Some(Vec::new());
        watch(&mut world, at, LINK, query, &args)?;
        world.settle()?;
        apart(&world, &mut imaged.online);
        world.network(at, false)?;
        world.restart_between(at, false, &|_| Ok(()))?;
        world.peers.get_mut(at).ok_or("no device")?.driven.published = Some(Vec::new());
        watch(&mut world, at, LINK, query, &args)?;
        apart(&world, &mut imaged.offline);
        world.network(at, true)?;
    }
    world.socket.close();
    Ok(imaged)
}

/// The bytes Bob's device reads of a file whose URL he pasted into a row of his own.
fn pasted(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let file = stored(&mut world, RUN)?;
    let (open, link) = (
        serde_json::json!({ "kind": "open" }),
        serde_json::json!({ "id": file }),
    );
    let answer = answered(
        &mut world.socket,
        Some(&super::token("alice")),
        0,
        "attachments:link",
        (&open, &link),
    )?;
    let url = (answer.split(['"', '\\']))
        .find(|part| part.contains("/files/"))
        .ok_or_else(|| format!("the deployment answers no URL: {answer}"))?;
    let seed = object(&[
        ("run", text(RUN)),
        ("from", Value::Float64(0.0)),
        ("count", Value::Float64(1.0)),
        ("body", text(url)),
    ]);
    world.call(1, CallKind::Mutation, "nests:seed", &seed)?;
    world.settle()?;
    let run = object(&[("run", text(RUN))]);
    let listed = world.call(1, CallKind::Query, "nests:list", &run)?;
    world.settle()?;
    let Value::Array(rows) = &listed else {
        return Err(format!("bob lists {listed:?}"));
    };
    if !matches!(rows.as_slice(), [row] if row.get("body").and_then(Value::as_str) == Some(url)) {
        return Err(format!("bob's row holds no URL: {listed:?}"));
    }
    let bytes = read(&mut world, 1, &file);
    world.socket.close();
    bytes
}

/// The bytes device `at` reads of `file`, none where it is refused as not held.
fn read(world: &mut World, at: usize, file: &str) -> Result<u64, String> {
    let read = object(&[("id", text(file)), ("reads", Value::Float64(1.0))]);
    match world.call(at, CallKind::Action, "local/files:fileGet", &read) {
        Ok(Value::Array(sizes)) => match sizes.as_slice() {
            [Value::Float64(size)] => size
                .to_string()
                .parse()
                .map_err(|error| format!("a file read answers {size} bytes: {error}")),
            sizes => Err(format!("a file read answers {sizes:?}")),
        },
        Ok(answer) => Err(format!("a file read answers {answer:?}")),
        Err(refused) if refused.contains("EMBEDDED_UNHELD") => Ok(0),
        Err(error) => Err(error),
    }
}

/// The bytes Bob's device still reads of a file once the one query that answered him its URL no
/// longer does, the row naming it removed and the file still stored.
fn left(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let file = stored(&mut world, RUN)?;
    let run = object(&[("run", text(RUN))]);
    watch(&mut world, 1, LINK, "attachments:urls", &run)?;
    let before = read(&mut world, 1, &file)?;
    let rows = world.socket.rows("attachments")?;
    let id = &rows.first().ok_or("the deployment holds no row")?["_id"];
    (world.socket).write("raw:remove", &serde_json::json!({ "id": id }))?;
    world.settle()?;
    let (after, maker) = (read(&mut world, 1, &file)?, read(&mut world, 0, &file)?);
    world.socket.close();
    if [before, maker] != [FILE as u64; 2] {
        return Err(format!(
            "bob read {before} bytes of the file he was answered, and its maker {maker} once its row left"
        ));
    }
    Ok(after)
}

/// What the deployment answers a query that hides the row it reads a file by.
struct Peeked {
    /// The answers over a present file and a deleted one that differ from the answer over no file.
    apart: u64,
    /// Whether the query that returns a deleted file's id is told the file is gone.
    told: bool,
}

fn peeked(pack: &str, program: &str, dir: &Path) -> Result<Peeked, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let bare = object(&[("run", text("none")), ("n", Value::Float64(0.0))]);
    world.call(0, CallKind::Mutation, "attachments:attach", &bare)?;
    stored(&mut world, "held")?;
    let gone = stored(&mut world, "gone")?;
    let unlink = object(&[("id", text(&gone))]);
    world.call(0, CallKind::Mutation, "vaults:unlink", &unlink)?;
    world.settle()?;
    let bob = super::token("bob");
    let open = serde_json::json!({ "kind": "open" });
    let mut query = 0;
    let mut answer = |run: &str, named: bool| {
        let args = serde_json::json!({ "run": run, "named": named });
        let answer = answered(
            &mut world.socket,
            Some(&bob),
            query,
            "attachments:peeked",
            (&open, &args),
        );
        query += 1;
        answer
    };
    let none = answer("none", false)?;
    if none == "failed" || none.contains(&gone) {
        return Err(format!("the query over no file answers {none}"));
    }
    let (held, deleted) = (answer("held", false)?, answer("gone", false)?);
    let named = answer("gone", true)?;
    world.socket.close();
    Ok(Peeked {
        apart: u64::from(held != none) + u64::from(deleted != none),
        told: page(&named)?["files"] == serde_json::json!([{ "storageId": gone, "file": null }]),
    })
}

/// Whether device `at` reads the URL of the file that row `n` of `vault` names, by the id its own
/// list shows, as no file: refused as no id of one, or answered none. A read that loads, or is
/// refused as not held, is right for a member's file out of reach.
fn strayed(world: &mut World, at: usize, vault: &str, n: f64) -> Result<bool, String> {
    let file = named(world, at, vault, n)?;
    let link = object(&[("id", file.clone())]);
    let read = world.loaded(at, CallKind::Query, "vaults:link", &link);
    let (shown, astray) = match read {
        Ok(None) => ("loads".to_owned(), false),
        Ok(Some(url)) => (url.to_string(), url == Value::Null),
        Err(refused) => {
            let unheld = refused.contains("EMBEDDED_UNHELD");
            (refused, !unheld)
        }
    };
    println!("linked told: device {at} reads row {n}'s file {file}: {shown}");
    Ok(astray)
}

/// Whether the deployment holds the file row `n`.
fn landed(world: &mut World, n: f64) -> Result<bool, String> {
    Ok((world.socket.rows("sealedFiles")?.iter()).any(|row| row["n"] == n))
}

/// The id of the file that row `n` of `vault` names, as device `at` lists it.
fn named(world: &mut World, at: usize, vault: &str, n: f64) -> Result<Value, String> {
    let args = object(&[("vault", text(vault))]);
    let rows = world.loaded(at, CallKind::Query, "vaults:attached", &args)?;
    let Some(Value::Array(rows)) = &rows else {
        return Err(format!("device {at} lists {rows:?}"));
    };
    (rows.iter())
        .find(|row| row.get("n") == Some(&Value::Float64(n)))
        .and_then(|row| row.get("file").cloned())
        .ok_or_else(|| format!("device {at} lists no file row {n}"))
}

/// What a file's id told by a co-member's link costs the devices that list it.
struct Strays {
    /// Bob's reads as no file, in reach of the deployment, of one Alice names beside him.
    online: usize,
    /// Bob's out of its reach, and again once the deployment holds the file.
    away: usize,
    /// Bob's of the same row once he returns.
    returned: usize,
    /// Alice's, out of its reach, of her own file in a row Bob names it in.
    back: usize,
    /// Bob's row naming the listed file, written out of reach, refused at the call or never landing once he returns.
    lost: usize,
}

impl Strays {
    fn gates(&self) -> [(&'static str, &'static str, u64); 5] {
        [
            (
                "reads of the URL of a sealed file a member's own list shows, told by a co-member's link and the deployment in reach, refused or answered as no file",
                "reads",
                self.online as u64,
            ),
            (
                "and with the deployment out of the member's reach, before and after it holds the file",
                "reads",
                self.away as u64,
            ),
            ("and once the member returns", "reads", self.returned as u64),
            (
                "and by the device that stored the file, of a row a co-member names it in, out of the deployment's reach",
                "reads",
                self.back as u64,
            ),
            (
                "rows a member writes naming such a file, out of the deployment's reach, refused at the call or never landing once the member returns",
                "rows",
                self.lost as u64,
            ),
        ]
    }
}

fn told(pack: &str, program: &str, dir: &Path) -> Result<Strays, String> {
    const ALICE: usize = 0;
    const BOB: usize = 1;
    let (mut world, [vault, _], _) = super::moved::apart((pack, program), dir)?;
    let held = super::ordered::Vault {
        local: text(&vault),
        hosted: text(&vault),
        secret: Value::Null,
    };
    let row = |n: f64, file: Value| {
        object(&[
            ("vault", text(&vault)),
            ("n", Value::Float64(n)),
            ("file", file),
        ])
    };
    filed(&mut world, ALICE, &held, 0.0)?;
    world.settle()?;
    if strayed(&mut world, BOB, &vault, 0.0)? {
        return Err("bob reads no file the deployment told him".to_owned());
    }
    filed(&mut world, ALICE, &held, 1.0)?;
    world.settle()?;
    let online = usize::from(strayed(&mut world, BOB, &vault, 1.0)?);

    world.refuse(BOB, true)?;
    filed(&mut world, ALICE, &held, 2.0)?;
    let mut away = usize::from(strayed(&mut world, BOB, &vault, 2.0)?);
    world.settle()?;
    if !landed(&mut world, 2.0)? {
        return Err("the deployment holds no file row 2".to_owned());
    }
    away += usize::from(strayed(&mut world, BOB, &vault, 2.0)?);
    let file = named(&mut world, BOB, &vault, 2.0)?;
    match world.loaded(BOB, CallKind::Mutation, "vaults:file", &row(3.0, file)) {
        Ok(answer) => println!("linked told: bob names it: answered {}", answer.is_some()),
        Err(refused) => println!("linked told: bob names it: {refused}"),
    }
    world.refuse(BOB, false)?;
    world.settle()?;
    let returned = usize::from(strayed(&mut world, BOB, &vault, 2.0)?);
    let lost = usize::from(!landed(&mut world, 3.0)?);

    let file = named(&mut world, BOB, &vault, 0.0)?;
    named(&mut world, ALICE, &vault, 0.0)?;
    world.refuse(ALICE, true)?;
    if strayed(&mut world, ALICE, &vault, 0.0)? {
        return Err("alice reads no file she stored".to_owned());
    }
    world.call(BOB, CallKind::Mutation, "vaults:file", &row(4.0, file))?;
    world.settle()?;
    let back = usize::from(strayed(&mut world, ALICE, &vault, 4.0)?);
    world.socket.close();
    Ok(Strays {
        online,
        away,
        returned,
        back,
        lost,
    })
}

/// The writes that carry a file's hosted id to a member who may not read the file, in a call the
/// deployment has not decided.
struct Carried {
    /// The writes of the id whole, in a plain field or in a list's entry, that a frame spells.
    plain: u64,
    /// The sealed text that is the id, which the member's own device opens.
    sealed: u64,
}

impl Carried {
    fn gates(&self) -> [(&'static str, &'static str, u64); 2] {
        [
            (
                "undecided writes of a file's hosted id, in a plain field and in a list's entry, that spell it to a member who may not read the file (docs/spec/sync/peers.yaml, Projected)",
                "writes",
                self.plain,
            ),
            (
                "undecided sealed texts that are such an id which that member's device opens",
                "texts",
                self.sealed,
            ),
        ]
    }
}

/// Alice's file stands in vault A, where Carol has no seat. Out of the deployment's reach, Alice
/// writes its hosted id in rows of vault B, which Carol holds.
fn carried(pack: &str, program: &str, dir: &Path) -> Result<Carried, String> {
    const ALICE: usize = 0;
    const CAROL: usize = 2;
    let (mut world, [a, b], [_, memo]) = super::moved::apart((pack, program), dir)?;
    let held = super::ordered::Vault {
        local: text(&a),
        hosted: text(&a),
        secret: Value::Null,
    };
    filed(&mut world, ALICE, &held, 0.0)?;
    world.settle()?;
    let file = (world.socket.rows("sealedFiles")?.iter())
        .find_map(|row| row["file"].as_str().map(str::to_owned))
        .ok_or("the deployment holds no file")?;
    world.refuse(ALICE, true)?;
    let label = object(&[("memo", text(&memo)), ("label", text(&file))]);
    let line = object(&[
        ("memo", text(&memo)),
        ("line", text(&file)),
        ("run", text("carried")),
    ]);
    let mut plain = 0;
    for (path, args) in [("vaults:relabel", label), ("vaults:addLine", line)] {
        world.streamed = Some(Vec::new());
        world.call(ALICE, CallKind::Mutation, path, &args)?;
        world.settle()?;
        let told = world.streamed.take().unwrap_or_default();
        let to_carol = || told.iter().filter(|(_, to, _)| *to == CAROL);
        let holds = |part: &str| {
            to_carol().any(|(_, _, bytes)| {
                bytes
                    .windows(part.len())
                    .any(|held| held == part.as_bytes())
            })
        };
        if !holds(&memo) {
            return Err(format!("carol heard nothing of {path}"));
        }
        println!("linked carried: {path} spells the file {}", holds(&file));
        plain += u64::from(holds(&file));
    }
    // Out of its reach she reads what the link told her, not the deployment's answer.
    world.refuse(CAROL, true)?;
    let inserted = object(&[
        ("vault", text(&b)),
        ("n", Value::Float64(2.0)),
        ("text", text(&file)),
    ]);
    let made = world.call(ALICE, CallKind::Mutation, "vaults:memo", &inserted)?;
    world.settle()?;
    let row = world
        .loaded(
            CAROL,
            CallKind::Query,
            "vaults:memoGet",
            &object(&[("memo", made)]),
        )?
        .filter(|row| row.get("n") == Some(&Value::Float64(2.0)))
        .ok_or("carol does not hold the memo alice told her")?;
    let opened = row.get("memo") == Some(&text(&file));
    println!("linked carried: carol reads the sealed text as the file's id {opened}");
    world.socket.close();
    Ok(Carried {
        plain,
        sealed: u64::from(opened),
    })
}

/// The page an answer of one chunk spells.
fn page(answer: &str) -> Result<serde_json::Value, String> {
    let read = |text: &str| {
        serde_json::from_str::<serde_json::Value>(text)
            .map_err(|error| format!("{error} in {answer}"))
    };
    let text = read(answer)?["text"].clone();
    read(
        text.as_str()
            .ok_or_else(|| format!("no page in {answer}"))?,
    )
}

/// The callers of a query that answers a sealed file's URL who are told its vault otherwise than
/// their seat in it allows, or whose answers' digests do not follow what they are told: Alice and
/// Bob are seated in it, Carol is signed in and is not, and the last caller is signed out.
fn seated(pack: &str, program: &str, dir: &Path) -> Result<u64, String> {
    let mut world = booted(pack, program, dir, &["bob"])?;
    let vault = opened(&mut world, 1, RUN)?;
    filed(&mut world, 0, &vault, 0.0)?;
    world.settle()?;
    let hosted = vault.hosted.as_str().ok_or("the vault has no hosted id")?;
    let args = serde_json::json!({ "vault": hosted, "caught": false });
    let open = serde_json::json!({ "kind": "open" });
    let mut pages = Vec::new();
    for (query, user) in [Some("alice"), Some("bob"), Some("carol"), None]
        .into_iter()
        .enumerate()
    {
        let token = user.map(super::token);
        let query = u32::try_from(query).map_err(|error| error.to_string())?;
        let answer = answered(
            &mut world.socket,
            token.as_deref(),
            query,
            "vaults:linked",
            (&open, &args),
        )?;
        pages.push(page(&answer)?);
    }
    world.socket.close();
    let seal = |page: &serde_json::Value| page["files"][0]["file"]["served"]["seal"].clone();
    let [alice, bob, carol, none] = pages.as_slice() else {
        return Err("a caller read nothing".to_owned());
    };
    if pages.iter().any(|page| page["result"] != alice["result"]) {
        return Err(format!("the callers are answered other URLs: {pages:?}"));
    }
    let named = |page: &serde_json::Value| seal(page)["table"] == "vaults";
    println!(
        "seated {}",
        serde_json::json!(pages.iter().map(seal).collect::<Vec<_>>())
    );
    Ok([
        !named(alice),
        !named(bob) || seal(bob) != seal(alice),
        seal(carol) != "sealed",
        seal(none) != "sealed",
    ]
    .into_iter()
    .map(u64::from)
    .sum())
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale linked <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "linked");
    let measured = (|| {
        let at = |name: &str| {
            let at = dir.join(name);
            std::fs::create_dir_all(&at)
                .map_err(|error| format!("{}: {error}", at.display()))
                .map(|()| at)
        };
        let plain = imaged(pack, program, &at("plain")?, false)?;
        let sealed = imaged(pack, program, &at("sealed")?, true)?;
        let bytes = pasted(pack, program, &at("pasted")?)?;
        let left = left(pack, program, &at("left")?)?;
        let peeked = peeked(pack, program, &at("peeked")?)?;
        let callers = seated(pack, program, &at("seated")?)?;
        let told = told(pack, program, &at("told")?)?;
        let carried = carried(pack, program, &at("carried")?)?;
        Ok::<_, String>((plain, sealed, [bytes, left], peeked, callers, told, carried))
    })();
    let (plain, sealed, [bytes, left], peeked, callers, told, carried) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("linked: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "linked {}",
        serde_json::json!({
            "plain": [plain.online, plain.offline],
            "sealed": [sealed.online, sealed.offline],
        })
    );
    let green = [
        (
            "devices of two that a query answered a plain image's URL alone, their own copy's not among what it shows",
            "devices",
            plain.online.len() as u64,
        ),
        (
            "devices of two that open that query again offline and are shown no copy of their own",
            "devices",
            plain.offline.len() as u64,
        ),
        (
            "devices of two that a query answered a sealed image's URL alone, their own opened copy's not among what it shows",
            "devices",
            sealed.online.len() as u64,
        ),
        (
            "devices of two that open that query again offline and are shown no opened copy of their own",
            "devices",
            sealed.offline.len() as u64,
        ),
        (
            "bytes of a file whose URL a member pasted into a row of his own as text that his device reads",
            "bytes",
            bytes,
        ),
        (
            "bytes of a file a member was answered the URL of that his device still reads once no query answers it (docs/spec/files/hosted.yaml, Leaves)",
            "bytes",
            left,
        ),
        (
            "answers of a query that asks a hidden row's file and returns nothing, over a file and a deleted one, that differ from its answer over none",
            "answers",
            peeked.apart,
        ),
        (
            "answers naming a deleted file its run asked for that do not say it is gone",
            "answers",
            u64::from(!peeked.told),
        ),
        (
            "callers of four, two seated in its vault, that a query answering a sealed file's URL tells more or less of the vault than their seat, or by a digest that hides it",
            "callers",
            callers,
        ),
    ]
    .into_iter()
    .chain(told.gates())
    .chain(carried.gates())
    .fold(true, |passed, (gate, unit, count)| {
        bench_trace::exact("", gate, unit, count, 0) && passed
    });
    if green {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
