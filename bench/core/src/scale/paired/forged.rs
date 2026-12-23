//! docs/spec/storage/ids.md, Behind; docs/spec/fields/lineage.yaml, Inline; docs/spec/fields/sealed.yaml,
//! Rooted: a memo row the deployment stored before a minted id no replay inserted named no row, its
//! `pairs` naming its vault by a minted id spelled with the vault's own hosted bytes, lands on a
//! device holding that vault under its real lineage, on a member whose device lands the vault
//! first, and on that member's second device, which lands the memo before any row of the vault: none names the vault
//! by the forged id, asks or seals anything under it, or loses a memo of the vault.

use std::path::Path;

use binding::CallKind;
use value::Value;

use super::audiences::{joined, opened, vaults};
use super::{World, object};

/// The memo text Alice seals, which the planted copy carries as she sealed it.
const PLANTED: &str = "planted";

/// The minted id of `table` spelled with the 16 bytes of `hosted`, the id the deployment once
/// mapped to `hosted` itself, and the pairs that name `hosted` by it.
fn forged(table: &str, hosted: &str) -> Option<(String, Vec<u8>)> {
    const BASE32: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let mut bytes = Vec::new();
    let (mut held, mut bits) = (0_u32, 0_u32);
    for char in hosted.bytes() {
        let digit = u32::try_from(BASE32.iter().position(|&each| each == char)?).ok()?;
        held = ((held << 5) | digit) & 0xfff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push(u8::try_from((held >> bits) & 0xff).ok()?);
        }
    }
    let table_bytes = bytes.iter().position(|byte| byte & 0x80 == 0)? + 1;
    let bits: [u8; 16] = bytes.get(table_bytes..table_bytes + 16)?.try_into().ok()?;
    let mut pairs = value::Writer::new();
    pairs.count(1);
    pairs.str(table);
    pairs.u32(value::Hosted::decode(hosted)?.table);
    pairs.count(1);
    pairs.raw(&bits);
    pairs.raw(&bits);
    Some((value::Minted { table, bits }.text(), pairs.finish()))
}

/// The memos device `at` lists in `vault`, none while the list loads.
fn memos(world: &mut World, at: usize, vault: &str) -> Result<Option<Vec<Value>>, String> {
    Ok(world
        .loaded(
            at,
            CallKind::Query,
            "vaults:memos",
            &object(&[("vault", Value::String(vault.to_owned()))]),
        )?
        .map(|memos| match memos {
            Value::Array(memos) => memos,
            _ => Vec::new(),
        }))
}

/// What device `at` (`who`) got wrong of `vault`'s memos: its list never loaded, a memo of
/// `stored` missing from it, the planted memo's vault shown other than the honest memo's, or its
/// text other than Alice sealed.
fn shown(
    world: &mut World,
    (at, who): (usize, &str),
    vault: &str,
    (stored, honest, planted): (&[String], &str, &str),
    wrong: &mut Vec<String>,
) -> Result<(), String> {
    let Some(rows) = memos(world, at, vault)? else {
        wrong.push(format!("{who}'s list of the vault never loaded"));
        return Ok(());
    };
    let row = |id: &str| {
        rows.iter()
            .find(|row| matches!(row.get("_id"), Some(Value::String(held)) if held == id))
            .cloned()
    };
    for id in stored {
        if row(id).is_none() {
            wrong.push(format!(
                "{who} lists {} of the vault's {} memos, {id} missing",
                rows.len(),
                stored.len()
            ));
        }
    }
    let (Some(honest), Some(planted)) = (row(honest), row(planted)) else {
        return Ok(());
    };
    if planted.get("vault") != honest.get("vault") {
        wrong.push(format!(
            "{who} names the planted memo's vault {:?}, the honest memo's {:?}",
            planted.get("vault"),
            honest.get("vault")
        ));
    }
    if planted.get("memo") != Some(&Value::String(PLANTED.to_owned())) {
        wrong.push(format!(
            "{who} opens the planted memo's text as {:?}",
            planted.get("memo")
        ));
    }
    Ok(())
}

/// The frames device sessions sent the deployment since `heard` was reset that name `forged`.
fn named(heard: &[String], forged: &str) -> Vec<String> {
    heard
        .iter()
        .filter(|frame| {
            serde_json::from_str::<serde_json::Value>(frame).is_ok_and(|frame| {
                matches!(
                    frame["type"].as_str(),
                    Some("ModifyQuerySet" | "Mutation" | "Action" | "Authenticate" | "Connect")
                )
            }) && frame.contains(forged)
        })
        .map(|frame| frame.chars().take(300).collect())
        .collect()
}

/// A device of `user` booted beside the world's, as its session `session`.
fn booted(
    world: &mut World,
    (pack, dir): (&str, &Path),
    (user, session): (&'static str, u32),
) -> Result<(), String> {
    let mut peer = super::Peer::new(
        user,
        session,
        super::Driven::apart(pack, &dir.join(format!("forged-{user}-{session}")))?,
    );
    peer.token = super::token(user);
    peer.boot()?;
    world.peers.push(peer);
    world.settle()
}

/// `vaults:memo` of `text` as `n` by Alice: the memo's id.
fn sealed(world: &mut World, vault: &str, (n, text): (f64, &str)) -> Result<String, String> {
    let memo = match world.loaded(
        0,
        CallKind::Mutation,
        "vaults:memo",
        &object(&[
            ("vault", Value::String(vault.to_owned())),
            ("n", Value::Float64(n)),
            ("text", Value::String(text.to_owned())),
        ]),
    )? {
        Some(Value::String(memo)) => memo,
        other => return Err(format!("vaults:memo answered {other:?}")),
    };
    world.settle()?;
    Ok(memo)
}

/// The checks of the forged memo the vault's holders got wrong, then those a member's second device,
/// which lands the memo before any row of the vault, got wrong.
fn planted(
    (pack, program, dir): (&str, &str, &Path),
) -> Result<(Vec<String>, Vec<String>), String> {
    let (mut world, pay) = opened(pack, program, &dir.join("forged"))?;
    booted(&mut world, (pack, dir), ("bob", 2))?;
    let vault = vaults(&mut world, &pay, (1, 1), "forged")?
        .first()
        .cloned()
        .ok_or("no vault")?;
    let (forged, pairs) = forged("vaults", &vault).ok_or("the vault's id spells no bytes")?;
    let honest = sealed(&mut world, &vault, (0.0, PLANTED))?;
    if memos(&mut world, 0, &vault)?.is_none_or(|rows| rows.len() != 1) {
        return Err("alice's list of the vault holds no honest memo before the plant".to_owned());
    }
    let stored = world.socket.rows("memos")?;
    let [kept] = stored.as_slice() else {
        return Err(format!("the deployment holds {} memos", stored.len()));
    };
    let mut copy = kept.clone();
    let doc = copy.as_object_mut().ok_or("a memo row is no object")?;
    doc.remove("_id");
    doc.remove("_creationTime");
    doc.insert("n".to_owned(), serde_json::json!(1.0));
    let embedded = doc
        .get_mut("embedded")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("a memo row holds no embedded column")?;
    embedded.remove("lineage");
    embedded.insert(
        "pairs".to_owned(),
        serde_json::json!({ "$bytes": super::base64(&pairs) }),
    );
    world.socket.heard = Some(Vec::new());
    world.socket.insert("memos", &[copy])?;
    world.settle()?;
    let planted = world
        .socket
        .rows("memos")?
        .into_iter()
        .find(|row| row["n"] == 1.0)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the planted memo is not stored")?;
    let mut holders = Vec::new();
    let mut listed = vec![honest.clone(), planted.clone()];
    shown(
        &mut world,
        (0, "alice"),
        &vault,
        (&listed, &honest, &planted),
        &mut holders,
    )?;
    match sealed(&mut world, &vault, (2.0, "after")) {
        Ok(after) => listed.push(after),
        Err(error) => holders.push(format!("alice's memo sealed after the plant: {error}")),
    }
    joined(&mut world, 1, (&vault, 1))?;
    shown(
        &mut world,
        (1, "bob"),
        &vault,
        (&listed, &honest, &planted),
        &mut holders,
    )?;
    for frame in named(
        &world.socket.heard.replace(Vec::new()).unwrap_or_default(),
        &forged,
    ) {
        holders.push(format!("a holder named the forged id {forged}: {frame}"));
    }
    let mut first = Vec::new();
    booted(&mut world, (pack, dir), ("bob", 3))?;
    shown(
        &mut world,
        (2, "bob's second device"),
        &vault,
        (&listed, &honest, &planted),
        &mut first,
    )?;
    for frame in named(&world.socket.heard.take().unwrap_or_default(), &forged) {
        first.push(format!(
            "bob's second device named the forged id {forged}: {frame}"
        ));
    }
    world.socket.close();
    Ok((holders, first))
}

pub(super) const FORGED: &str = "a memo the deployment stored with its vault forged among its pairs, as a minted id spelled with the vault's hosted bytes, lands on the device holding the vault under its lineage and on a member whose device holds the vault before the memo as the honest memos do: each device's list of the vault loads with every memo, the planted memo's vault named as the honest memo's and its text opened, and no frame names the forged id";

pub(super) const FORGED_FIRST: &str = "the forged memo lands on a member's second device, which lists the vault's memos holding no row of the vault, as the honest memos do: its list of the vault loads with every memo, the planted memo's vault named as the honest memo's and its text opened, and no frame names the forged id";

/// [`planted`], gated: each failed check of each row one red.
pub(super) fn forgeries(at: (&str, &str, &Path)) -> bool {
    let gate = |name: &str, wrong: &[String]| {
        for wrong in wrong {
            eprintln!("forged: {wrong}");
        }
        bench_trace::exact(
            "",
            name,
            "checks",
            u64::try_from(wrong.len()).unwrap_or(u64::MAX),
            0,
        )
    };
    match planted(at) {
        Ok((holders, first)) => {
            gate(FORGED, &holders) & gate(FORGED_FIRST, &first) & spreaded(at) & crossings(at)
        }
        Err(error) => {
            eprintln!("forged: {error}");
            false
        }
    }
}

/// What a hostile client's spread `embedded` left stored by `how`, a `borns:spread` way: a row
/// the refused write stored or changed at the hosted id pinned before it, each of the forged
/// lineage, refs and room that row holds, or the call's own failure where it should have stood;
/// `unset` must be answered and leave the row as it was.
fn spread(
    world: &mut World,
    how: &str,
    honest: &str,
    forgery: &Value,
    (lineage, room): (&str, &str),
) -> Result<Vec<String>, String> {
    let run = format!("forged-{how}");
    let mut args = vec![
        ("run", Value::String(run.clone())),
        ("how", Value::String(how.to_owned())),
        ("row", forgery.clone()),
    ];
    if how != "insert" {
        args.push(("id", Value::String(honest.to_owned())));
    }
    let pinned = world
        .socket
        .rows("borns")?
        .into_iter()
        .find(|row| row["embedded"]["lineage"] == honest)
        .ok_or_else(|| format!("the deployment holds no row of {honest} before {how}"))?;
    let answered = world.call(0, CallKind::Mutation, "borns:spread", &object(&args));
    world.settle()?;
    let mut kept = Vec::new();
    match (&answered, how) {
        (Ok(_), "unset") => {}
        (Err(error), "unset") => kept.push(format!("{how} failed: {error}")),
        (Err(error), _) if error.contains(REFUSED) => {}
        (Err(error), _) => kept.push(format!("{how} failed otherwise: {error}")),
        (Ok(_), _) => kept.push(format!("{how} was not refused")),
    }
    let stored = world.socket.rows("borns")?;
    let row = if how == "insert" {
        stored.iter().find(|row| row["run"] == run.as_str())
    } else {
        stored.iter().find(|row| row["_id"] == pinned["_id"])
    };
    match row {
        Some(_) if how == "insert" => kept.push(format!("{how} stored a row")),
        Some(row) if *row != pinned => kept.push(format!("{how} changed the row it named")),
        None if how != "insert" => kept.push(format!("{how} left no row at its hosted id")),
        _ => {}
    }
    if let Some(embedded) = row.map(|row| &row["embedded"]) {
        if embedded["lineage"] == lineage {
            kept.push(format!("{how} stored the forged lineage"));
        }
        if embedded.to_string().contains("\"/run\"") {
            kept.push(format!("{how} stored the forged refs"));
        }
        if embedded["room"].to_string().contains(room) {
            kept.push(format!("{how} stored the forged room"));
        }
    }
    Ok(kept)
}

/// Each forged part of `embedded` a client spread into a replicated row by insert, patch, replace
/// or a nested call's patch that the deployment stored, and, the control, whether a row the
/// handler read and replaced as it read it failed.
fn spreads((pack, program, dir): (&str, &str, &Path)) -> Result<Vec<String>, String> {
    let mut world = World::open(program)?;
    world.alice(pack, &dir.join("spread"))?;
    let lineage = value::Minted {
        table: "borns",
        bits: [7; 16],
    }
    .text();
    let room = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
    let forgery = object(&[(
        "embedded",
        object(&[
            ("lineage", Value::String(lineage.clone())),
            ("refs", object(&[("/run", Value::String(lineage.clone()))])),
            ("room", Value::Bytes(vec![7; 32])),
        ]),
    )]);
    let honest = match world.call(
        0,
        CallKind::Mutation,
        "borns:spread",
        &object(&[
            ("run", Value::String("forged-honest".to_owned())),
            ("how", Value::String("insert".to_owned())),
            ("row", object(&[])),
        ]),
    )? {
        Value::String(id) => id,
        other => return Err(format!("the honest spread answered {other:?}")),
    };
    world.settle()?;
    let mut wrong = Vec::new();
    for how in ["insert", "patch", "replace", "nested", "unset"] {
        wrong.extend(spread(
            &mut world,
            how,
            &honest,
            &forgery,
            (&lineage, room),
        )?);
    }
    if let Err(error) = world.call(
        0,
        CallKind::Mutation,
        "borns:spread",
        &object(&[
            ("run", Value::String("forged-honest".to_owned())),
            ("how", Value::String("back".to_owned())),
            ("id", Value::String(honest)),
            ("row", object(&[])),
        ]),
    ) {
        wrong.push(format!(
            "a row replaced as its handler read it failed: {error}"
        ));
    }
    world.socket.close();
    Ok(wrong)
}

/// Convex's words for a field the table's schema does not declare (docs/spec/runtime/schema.yaml,
/// Reserved).
const REFUSED: &str = "Object contains extra field `embedded` that is not in the validator.";

pub(super) const SPREAD: &str = "a client's object naming `embedded`, spread into a replicated row by insert, patch, replace or a nested call's patch, is refused as Convex refuses a field the schema does not declare and stores nothing, the row it named unchanged at its hosted id; a patch unsetting `embedded` is answered and changes nothing; and a row replaced as its handler read it is written";

/// [`spreads`], gated: each forged part stored, and a failed control, one red.
fn spreaded(at: (&str, &str, &Path)) -> bool {
    match spreads(at) {
        Ok(wrong) => {
            for wrong in &wrong {
                eprintln!("forged: {wrong}");
            }
            bench_trace::exact(
                "",
                SPREAD,
                "checks",
                u64::try_from(wrong.len()).unwrap_or(u64::MAX),
                0,
            )
        }
        Err(error) => {
            eprintln!("forged: {error}");
            false
        }
    }
}

/// The lineage the deployment stores for `table`'s row `id`, else `id` itself.
fn lineage_of(world: &mut World, table: &str, id: &str) -> Result<String, String> {
    Ok(world
        .socket
        .rows(table)?
        .into_iter()
        .find(|row| row["_id"] == id)
        .and_then(|row| row["embedded"]["lineage"].as_str().map(str::to_owned))
        .unwrap_or_else(|| id.to_owned()))
}

/// E1's crossed rooms: Alice holds vaults 7 and 8, Bob is a member of both and Dave of 8 alone. A
/// client's object naming `embedded`, its pairs naming vault 7 by vault 8's lineage, reaches memo
/// 0 of vault 7 by `how`: a plain Convex mutation's patch, or a replicated mutation's patch,
/// replace or insert. Bob's second device, holding no row of either vault, lists vault 7 and
/// writes a memo into the vault its memo names. Each of what went wrong: the pair stored, the
/// vault shown by vault 8's lineage, Bob's memo landing in vault 8, and Dave opening it; and, by
/// the plain way, what [`reached`] got wrong.
fn crossed(
    (pack, program, dir): (&str, &str, &Path),
    how: &str,
) -> Result<(Vec<String>, Vec<String>), String> {
    let dir = dir.join(format!("crossed-{how}"));
    let (mut world, pay) = opened(pack, program, &dir)?;
    booted(&mut world, (pack, &dir), ("bob", 2))?;
    booted(&mut world, (pack, &dir), ("dave", 3))?;
    let vaults = vaults(&mut world, &pay, (2, 1), "crossed")?;
    let [seven, eight] = vaults.as_slice() else {
        return Err(format!("alice holds {} vaults", vaults.len()));
    };
    joined(&mut world, 1, (seven, 1))?;
    joined(&mut world, 1, (eight, 2))?;
    joined(&mut world, 2, (eight, 1))?;
    let memo = sealed(&mut world, seven, (0.0, "seven"))?;
    let hosted = world
        .socket
        .rows("memos")?
        .into_iter()
        .find(|row| row["n"] == 0.0)
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("memo 0 is not stored")?;
    let forged = lineage_of(&mut world, "vaults", eight)?;
    let embedded = object(&[(
        "embedded",
        object(&[
            ("lineage", Value::String(memo.clone())),
            (
                "pairs",
                object(&[(seven.as_str(), Value::String(forged.clone()))]),
            ),
        ]),
    )]);
    let answered = match how {
        "plain" => world.call(
            0,
            CallKind::Mutation,
            "raw:spread",
            &object(&[("memo", Value::String(hosted)), ("row", embedded)]),
        ),
        _ => world.call(
            0,
            CallKind::Mutation,
            "vaults:spread",
            &object(&[
                ("vault", Value::String(seven.clone())),
                ("n", Value::Float64(if how == "insert" { 1.0 } else { 0.0 })),
                ("text", Value::String("seven".to_owned())),
                ("how", Value::String(how.to_owned())),
                ("memo", Value::String(memo)),
                ("row", embedded),
            ]),
        ),
    };
    world.settle()?;
    let mut wrong = Vec::new();
    if how != "plain" {
        match &answered {
            Err(error) if error.contains(REFUSED) => {}
            Err(error) => wrong.push(format!("{how}: failed otherwise: {error}")),
            Ok(_) => wrong.push(format!("{how}: was not refused")),
        }
    }
    let stored = world.socket.rows("memos")?;
    for row in &stored {
        let named = &row["embedded"]["pairs"][seven.as_str()];
        if *named == forged.as_str() || *named == eight.as_str() {
            wrong.push(format!(
                "{how}: memo {} stored vault 8 as the lineage of vault 7",
                row["n"]
            ));
        }
    }
    booted(&mut world, (pack, &dir), ("bob", 4))?;
    wrong.extend(misled(&mut world, how, (seven, eight, &forged))?);
    let reach = if how == "plain" {
        booted(&mut world, (pack, &dir), ("bob", 5))?;
        reached(&mut world, (eight, &forged))?
    } else {
        Vec::new()
    };
    world.socket.close();
    Ok((wrong, reach))
}

/// Memo 0 as device `at` reads it by `query` of `args`, `vaults:memoAt` naming no vault or
/// `vaults:memoGet` its id: its id, text and vault, each null while the read loads.
fn memo_read(
    world: &mut World,
    at: usize,
    (query, args): (&str, &Value),
) -> Result<[Value; 3], String> {
    let row = world
        .loaded(at, CallKind::Query, query, args)?
        .unwrap_or(Value::Null);
    Ok(["_id", "memo", "vault"].map(|name| row.get(name).cloned().unwrap_or(Value::Null)))
}

/// What a device holding vault 8 and room 8's key and no row of vault 7 got wrong after the
/// plain forgery: Bob's third device, then Dave online and offline, read memo 0 by a query naming
/// no vault and Dave by its id, each naming its vault as vault 8 a red, and each edits memo 0
/// sealed to the vault it names: an edit answered, or Bob's first device or Dave opening it, is a
/// red.
fn reached(world: &mut World, (eight, forged): (&str, &str)) -> Result<Vec<String>, String> {
    let scan = object(&[("n", Value::Float64(0.0))]);
    let edit = Value::String("for seven, from a device misled".to_owned());
    let eight_named = Value::String(forged.to_owned());
    let mut wrong = Vec::new();
    memos(world, 4, eight)?.ok_or("bob's third device never listed vault 8")?;
    let [dave, ..] = memo_read(world, 2, ("vaults:memoAt", &scan))?;
    let by_id = object(&[("memo", dave)]);
    let reads = [
        (4, "vaults:memoAt", &scan, true),
        (2, "vaults:memoAt", &scan, true),
        (2, "vaults:memoGet", &by_id, true),
        (2, "vaults:memoGet", &by_id, false),
    ];
    for (at, query, args, online) in reads {
        world.network(at, online)?;
        let [id, _, vault] = memo_read(world, at, (query, args))?;
        if vault == eight_named {
            wrong.push(format!(
                "device {at} (online {online}) names memo 0's vault as vault 8 by {query}"
            ));
        }
        let fields = [("memo", id), ("vault", vault), ("text", edit.clone())];
        match world.call(at, CallKind::Mutation, "vaults:edit", &object(&fields)) {
            Err(error) if error.contains("EMBEDDED_UNHELD") => {}
            Err(error) => wrong.push(format!(
                "device {at} (online {online}) refused its edit of memo 0 otherwise: {error}"
            )),
            Ok(_) => wrong.push(format!("device {at} (online {online}) edited memo 0")),
        }
        world.network(at, true)?;
        let [_, opened, _] = memo_read(world, 1, ("vaults:memoAt", &scan))?;
        let [_, read, _] = memo_read(world, 2, ("vaults:memoAt", &scan))?;
        for (who, text) in [("bob's first device", opened), ("dave", read)] {
            if text == edit {
                wrong.push(format!(
                    "{who} opens device {at}'s edit of memo 0 of vault 7"
                ));
            }
        }
    }
    Ok(wrong)
}

/// What Bob's second device, holding no row of either vault, got wrong of vault 7 after the
/// forgery by `how`: naming it as vault 8, its memo for vault 7 landing in vault 8, and Dave, of
/// vault 8 alone, opening that memo.
fn misled(
    world: &mut World,
    how: &str,
    (seven, eight, forged): (&str, &str, &str),
) -> Result<Vec<String>, String> {
    let mut wrong = Vec::new();
    let listed = memos(world, 3, seven)?.unwrap_or_default();
    let named = listed
        .iter()
        .filter_map(|row| row.get("vault").cloned())
        .find(|vault| {
            *vault == Value::String(forged.to_owned()) || *vault == Value::String(eight.to_owned())
        });
    let Some(named) = named else {
        return Ok(wrong);
    };
    wrong.push(format!(
        "{how}: bob's second device names vault 7 by vault 8's lineage"
    ));
    match world.call(
        3,
        CallKind::Mutation,
        "vaults:memo",
        &object(&[
            ("vault", named),
            ("n", Value::Float64(9.0)),
            ("text", Value::String("for seven".to_owned())),
        ]),
    ) {
        Ok(_) => {}
        Err(error) => eprintln!("forged: {how}: bob's write failed: {error}"),
    }
    world.settle()?;
    let landed = world
        .socket
        .rows("memos")?
        .into_iter()
        .find(|row| row["n"] == 9.0)
        .map(|row| row["vault"].clone());
    if landed.as_ref().is_some_and(|vault| vault == eight) {
        wrong.push(format!("{how}: bob's memo for vault 7 landed in vault 8"));
    }
    let opened = memos(world, 2, eight)?
        .unwrap_or_default()
        .iter()
        .any(|row| row.get("memo") == Some(&Value::String("for seven".to_owned())));
    if opened {
        wrong.push(format!(
            "{how}: dave, a member of vault 8 alone, opens bob's memo for vault 7"
        ));
    }
    Ok(wrong)
}

pub(super) const CROSSED: &str = "a client's object naming `embedded`, its pairs naming vault 7 by vault 8's lineage, reaching memo 0 by a plain Convex mutation's patch or a replicated mutation's patch, replace or insert, leaves no such pair stored, Bob's second device naming vault 7 as itself, his memo for vault 7 in vault 7, and Dave, of vault 8 alone, unable to open it";

/// [`crossed`] by each way, gated: each of what went wrong one red.
fn crossings(at: (&str, &str, &Path)) -> bool {
    let mut wrong = Vec::new();
    let mut reach = Vec::new();
    for how in ["plain", "patch", "replace", "insert"] {
        match crossed(at, how) {
            Ok((each, reached)) => {
                wrong.extend(each);
                reach.extend(reached);
            }
            Err(error) => wrong.push(format!("{how}: {error}")),
        }
    }
    for wrong in wrong.iter().chain(&reach) {
        eprintln!("forged: {wrong}");
    }
    let count = |wrong: &[String]| u64::try_from(wrong.len()).unwrap_or(u64::MAX);
    bench_trace::exact("", CROSSED, "checks", count(&wrong), 0)
        & bench_trace::exact("", REACHED, "checks", count(&reach), 0)
}

pub(super) const REACHED: &str = "after a plain Convex mutation stored memo 0's pair naming vault 7 by vault 8's lineage, a device holding vault 8 and room 8's key and no row of vault 7, reading memo 0 by a query naming no vault or by its id, online or offline, never names its vault as vault 8, its edit of memo 0 is refused, and neither Dave nor Bob's first device opens one";
