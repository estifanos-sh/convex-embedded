//! docs/spec/storage/ids.md, Behind; docs/spec/fields/lineage.yaml, Inline; docs/spec/fields/sealed.yaml,
//! Rooted: a memo row the deployment stored before a minted id no replay inserted named no row, its
//! `pairs` naming its vault by a minted id spelled with the vault's own hosted bytes, lands on a
//! device holding that vault under its real lineage, on a member whose device lands the vault
//! first, and on that member's second device, which lands the memo before any row of the vault: none names the vault
//! by the forged id, asks or seals anything under it, or loses a memo of the vault.

use std::path::Path;

use binding::{CallKind, CoreAnswer};
use value::Value;

use super::audiences::{joined, opened, vaults};
use super::{World, object};

/// The memo text Alice seals, which the planted copy carries as she sealed it.
const PLANTED: &str = "planted";

/// The minted id of `table` spelled with the 16 bytes of `hosted`, the id the deployment once
/// mapped to `hosted` itself, and the pairs that name `hosted` by it.
fn forged(table: &str, hosted: &str) -> Option<(String, Vec<u8>)> {
    let bits = spelled(hosted)?;
    Some((
        value::Minted { table, bits }.text(),
        packed(table, hosted, bits)?,
    ))
}

/// The 16 bytes `hosted`, a hosted id, spells after its table number.
fn spelled(hosted: &str) -> Option<[u8; 16]> {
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
    bytes.get(table_bytes..table_bytes + 16)?.try_into().ok()
}

/// The packed pairs naming `hosted`, of `table`, by the minted lineage of `bits`
/// (docs/spec/fields/lineage.yaml, Packed).
pub(super) fn packed(table: &str, hosted: &str, bits: [u8; 16]) -> Option<Vec<u8>> {
    let mut pairs = value::Writer::new();
    pairs.count(1);
    pairs.str(table);
    pairs.u32(value::Hosted::decode(hosted)?.table);
    pairs.count(1);
    pairs.raw(&spelled(hosted)?);
    pairs.raw(&bits);
    Some(pairs.finish())
}

/// The minted lineage a stored row's packed pairs give `id`, of `table`.
fn paired(row: &serde_json::Value, table: &str, id: &str) -> Option<String> {
    let bytes = row["embedded"]["pairs"]["$bytes"].as_str()?;
    storage::Packed::decode(&bench_driver::scale::driver::unbase64(bytes))
        .ok()?
        .lineage(&[table.to_owned()], id)
        .map(|(_, lineage)| lineage)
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

/// Whether a reply the deployment sent device sessions since `heard` was reset names `needle`.
fn replied(heard: &[String], needle: &str) -> bool {
    heard.iter().any(|frame| {
        frame.contains(needle)
            && serde_json::from_str::<serde_json::Value>(frame)
                .is_ok_and(|frame| frame["type"] == "MutationResponse")
    })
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
pub(super) fn sealed(
    world: &mut World,
    vault: &str,
    (n, text): (f64, &str),
) -> Result<String, String> {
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
    let refused = (world.socket.refused()?.iter()).any(|forward| {
        forward["args"]["how"] == how
            && (forward["logged"].as_array().into_iter().flatten())
                .filter_map(serde_json::Value::as_str)
                .any(|logged| logged.contains(REFUSED))
    });
    let mut kept = Vec::new();
    match (&answered, how) {
        (Ok(_), "unset") => {}
        (Err(error), "unset") => kept.push(format!("{how} failed: {error}")),
        (Err(error), _) if refused && error.contains(REDACTED) => {}
        (Err(error), _) => kept.push(format!(
            "{how} failed otherwise: {error}, the deployment's log naming the field {refused}"
        )),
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

/// What the caller of a forwarded call hears of an error its run threw that is no `ConvexError`, the
/// words left in the deployment's log (docs/spec/errors/redaction.yaml, Redacted, Always).
const REDACTED: &str = "Server Error";

pub(super) const SPREAD: &str = "a client's object naming `embedded`, spread into a replicated row by insert, patch, replace or a nested call's patch, is refused as Convex refuses a field the schema does not declare, its caller hearing Convex's redacted error and the deployment's log naming the field, and stores nothing, the row it named unchanged at its hosted id; a patch unsetting `embedded` is answered and changes nothing; and a row replaced as its handler read it is written";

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
) -> Result<(Vec<String>, Vec<String>, bool), String> {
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
    let pairs = value::Minted::decode(&forged)
        .and_then(|minted| packed("vaults", seven, minted.bits))
        .ok_or("vault 8's lineage is no minted id")?;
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
        "direct" => world
            .socket
            .write(
                "raw:spread",
                &serde_json::json!({
                    "memo": hosted,
                    "row": { "embedded": { "lineage": memo, "pairs": { "$bytes": super::base64(&pairs) } } },
                }),
            )
            .map(|_| Value::Null),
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
    if how == "direct" {
        answered?;
        booted(&mut world, (pack, &dir), ("bob", 4))?;
        let mut unended = false;
        let reach = reached(&mut world, (seven, eight, &forged), &mut unended)?;
        world.socket.close();
        return Ok((Vec::new(), reach, unended));
    }
    match (how, &answered) {
        ("plain", Err(error)) if error.contains(UNPACKED) => {}
        (_, Err(error)) if how != "plain" && error.contains(REFUSED) => {}
        (_, Err(error)) => wrong.push(format!("{how}: failed otherwise: {error}")),
        (_, Ok(_)) => wrong.push(format!("{how}: was not refused")),
    }
    let stored = world.socket.rows("memos")?;
    for row in &stored {
        if paired(row, "vaults", seven).as_deref() == Some(forged.as_str()) {
            wrong.push(format!(
                "{how}: memo {} stored vault 8's lineage for vault 7",
                row["n"]
            ));
        }
    }
    booted(&mut world, (pack, &dir), ("bob", 4))?;
    wrong.extend(misled(&mut world, how, (seven, eight, &forged))?);
    world.socket.close();
    Ok((wrong, Vec::new(), false))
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

/// What a pair written directly on the deployment, naming vault 7 by vault 8's lineage, did
/// otherwise than its limit states (docs/spec/fields/lineage.yaml, Planted): each device holding
/// vault 8 and no row of vault 7 (Bob's third device, which holds no key, and Dave, online and
/// offline) names memo 0's vault as vault 8; Bob's edit there, its audience argument naming that
/// lineage, which his device files no row by, is refused on the device and sent nowhere; Dave's
/// edits, of vault 8 alone, are each kept on his device as a `rejected` revision the deployment's
/// `NOT_A_MEMBER` refusal leaves, the deployment's memo 0 as it was; no device but its author opens
/// those edits; and Dave's edit once he is a member of vault 7 too lands sealed to vault 8, which
/// he opens and Alice and Bob's first device, reading memo 0 in vault 7, do not. Bob's rewrite by a
/// `ctx.open` sets `unended` while it loads once the world settled, nothing sent.
fn reached(
    world: &mut World,
    (seven, eight, forged): (&str, &str, &str),
    unended: &mut bool,
) -> Result<Vec<String>, String> {
    let scan = object(&[("n", Value::Float64(0.0))]);
    let edit = Value::String("for seven, from a device misled".to_owned());
    let eight_named = Value::String(forged.to_owned());
    let mut wrong = Vec::new();
    let mut edits = 0;
    memos(world, 3, eight)?.ok_or("bob's third device never listed vault 8")?;
    world
        .loaded(
            3,
            CallKind::Query,
            "vaults:members",
            &object(&[("vault", Value::String(eight.to_owned()))]),
        )?
        .ok_or("bob's third device never listed vault 8's members")?;
    let stored = memo_text(world)?;
    let [dave, ..] = memo_read(world, 2, ("vaults:memoAt", &scan))?;
    let by_id = object(&[("memo", dave)]);
    let reads = [
        (3, "vaults:memoAt", &scan, true),
        (2, "vaults:memoAt", &scan, true),
        (2, "vaults:memoGet", &by_id, true),
        (2, "vaults:memoGet", &by_id, false),
    ];
    for (at, query, args, online) in reads {
        world.network(at, online)?;
        let [id, _, vault] = memo_read(world, at, (query, args))?;
        if vault != eight_named {
            wrong.push(format!(
                "device {at} (online {online}) did not name memo 0's vault as vault 8 by {query}"
            ));
        }
        let fields = [
            ("memo", id.clone()),
            ("vault", vault),
            ("text", edit.clone()),
        ];
        world.socket.heard = Some(Vec::new());
        let answered = world.call(at, CallKind::Mutation, "vaults:edit", &object(&fields));
        if at == 3 {
            wrong.extend(unaudienced(world, (&id, &edit, eight), &answered, unended)?);
        } else {
            edits += 1;
            wrong.extend(kept(world, (at, online), &id, (&answered, edits))?);
        }
        world.network(at, true)?;
        if memo_text(world)? != stored {
            wrong.push(format!(
                "device {at}'s edit (online {online}) changed the deployment's memo 0"
            ));
        }
        let [_, opened, _] = memo_read(world, 1, ("vaults:memoAt", &scan))?;
        let mut readers = vec![("bob's first device", opened)];
        if at != 2 {
            let [_, read, _] = memo_read(world, 2, ("vaults:memoAt", &scan))?;
            readers.push(("dave", read));
        }
        for (who, text) in readers {
            if text == edit {
                wrong.push(format!("{who} opens device {at}'s edit of memo 0"));
            }
        }
    }
    wrong.extend(seated(world, (seven, eight), &stored)?);
    Ok(wrong)
}

/// Memo 0's stored text as the deployment holds it, empty while it holds no memo 0.
fn memo_text(world: &mut World) -> Result<String, String> {
    Ok(world
        .socket
        .rows("memos")?
        .into_iter()
        .find(|row| row["n"] == 0.0)
        .map_or_else(String::new, |row| row["memo"].to_string()))
}

/// What Bob's third device got wrong of his edit of memo 0 `id`, `answered`, its audience argument
/// naming the pair's lineage, which the device files no row by: answered otherwise than
/// [`UNAUDIENCED`], or sent; and of his rewrite of it by a `ctx.open` over memo 0's envelope:
/// `unended` set whenever it still loads once the world settles, whatever follows, and wrong unless
/// it is refused [`UNHELD`] then, forwarded before then, refused [`FORWARD_REFUSED`] by the deployment
/// and its caller told that error [`REDACTED`], or, still loading, its rerun by his read of vault 8's
/// row is forwarded, refused [`FORWARD_REFUSED`] by the deployment and its caller told [`UNHELD`].
fn unaudienced(
    world: &mut World,
    (id, edit, eight): (&Value, &Value, &str),
    answered: &Result<Value, String>,
    unended: &mut bool,
) -> Result<Vec<String>, String> {
    let mut wrong = Vec::new();
    if !answered
        .as_ref()
        .is_err_and(|error| error.contains(UNAUDIENCED))
    {
        wrong.push(format!(
            "bob's edit of memo 0 on a device misled was not refused {UNAUDIENCED}: {answered:?}"
        ));
    }
    let rewrite = object(&[("memo", id.clone()), ("text", edit.clone())]);
    let call = world
        .peers
        .get_mut(3)
        .ok_or("no bob's third device")?
        .driven
        .next_call()
        + 1;
    let waiting = world.loaded(3, CallKind::Mutation, "vaults:rewrite", &rewrite);
    world
        .loaded(
            3,
            CallKind::Query,
            "vaults:named",
            &object(&[("vault", Value::String(eight.to_owned()))]),
        )?
        .ok_or("bob's third device never read vault 8's row")?;
    world.settle()?;
    let heard = world.socket.heard.take().unwrap_or_default();
    let sent = named(&heard, "vaults:edit");
    if !sent.is_empty() {
        wrong.push(format!(
            "bob's device misled sent its refused edit: {sent:?}"
        ));
    }
    let refused = replied(&heard, FORWARD_REFUSED);
    let peer = world.peers.get_mut(3).ok_or("no bob's third device")?;
    let rewritten = peer.driven.settled(call);
    let heard_unheld = matches!(
        &rewritten,
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure })
            if failure.code.as_deref() == Some(UNHELD)
                || failure.data.as_ref().and_then(|data| data.get("code"))
                    == Some(&Value::String(UNHELD.to_owned()))
    );
    *unended = matches!(waiting, Ok(None));
    let ended = match &waiting {
        Ok(None) => refused && heard_unheld,
        Err(error) => error.contains(UNHELD) || refused && error.contains(REDACTED),
        Ok(Some(_)) => false,
    };
    if !ended {
        wrong.push(format!(
            "bob's rewrite of memo 0 by ctx.open answered {waiting:?} once the world settled and, after his read of vault 8's row, {rewritten:?}, its forward refused {FORWARD_REFUSED} {refused}"
        ));
    }
    Ok(wrong)
}

/// What Dave's device `at` got wrong of his `edits`th edit of memo 0 `id`, `answered`: answered
/// otherwise than by its local run's success, no frame of it sent, no [`NOT_MEMBER`] reply heard
/// from the deployment, or other than one [`KEPT`] revision of memo 0 kept for each of his edits.
fn kept(
    world: &mut World,
    (at, online): (usize, bool),
    id: &Value,
    (answered, edits): (&Result<Value, String>, usize),
) -> Result<Vec<String>, String> {
    let mut wrong = Vec::new();
    if answered.is_err() {
        wrong.push(format!(
            "dave's edit (online {online}) was not answered by its local run: {answered:?}"
        ));
    }
    world.network(at, true)?;
    world.settle()?;
    let heard = world.socket.heard.take().unwrap_or_default();
    if named(&heard, "vaults:edit").is_empty() {
        wrong.push(format!(
            "dave's edit (online {online}) sent no frame naming it, so bob's unsent edit proves nothing"
        ));
    }
    if !replied(&heard, NOT_MEMBER) {
        wrong.push(format!(
            "the deployment's reply to dave's edit (online {online}) named no {NOT_MEMBER}"
        ));
    }
    let revisions = world.call(
        at,
        CallKind::Query,
        "vaults:memoRevisions",
        &object(&[("memo", id.clone())]),
    )?;
    let kept = match &revisions {
        Value::Array(items) => items
            .iter()
            .filter(|item| **item == Value::String(KEPT.to_owned()))
            .count(),
        _ => 0,
    };
    if kept != edits {
        wrong.push(format!(
            "dave's device keeps {kept} {KEPT} revisions of memo 0 after {edits} edits: {revisions:?}"
        ));
    }
    Ok(wrong)
}

/// What went otherwise than the limit states once Dave, whose device holds vault 8 and no row of
/// vault 7, is seated in vault 7 on the deployment alone: his edit of memo 0 not landing on the
/// deployment's `stored` memo, or landing other than sealed to vault 8, which he opens and Alice and
/// Bob's first device, reading memo 0 in vault 7, do not.
fn seated(
    world: &mut World,
    (seven, eight): (&str, &str),
    stored: &str,
) -> Result<Vec<String>, String> {
    let scan = object(&[("n", Value::Float64(0.0))]);
    let members = world.socket.rows("vaultMembers")?;
    let sevens: Vec<&serde_json::Value> = members
        .iter()
        .filter(|row| row["vault"] == seven)
        .map(|row| &row["user"])
        .collect();
    let mut seat = members
        .iter()
        .find(|row| row["vault"] == eight && !sevens.contains(&&row["user"]))
        .cloned()
        .ok_or("dave holds no membership row of vault 8 alone")?;
    let doc = seat
        .as_object_mut()
        .ok_or("a membership row is no object")?;
    doc.remove("_id");
    doc.remove("_creationTime");
    doc.insert("vault".to_owned(), serde_json::json!(seven));
    if let Some(embedded) = doc
        .get_mut("embedded")
        .and_then(serde_json::Value::as_object_mut)
    {
        embedded.remove("lineage");
    }
    world.socket.insert("vaultMembers", &[seat])?;
    world.settle()?;
    let [id, _, vault] = memo_read(world, 2, ("vaults:memoAt", &scan))?;
    let edit = Value::String("for seven, from a member misled".to_owned());
    let fields = [("memo", id), ("vault", vault), ("text", edit.clone())];
    let answered = world.call(2, CallKind::Mutation, "vaults:edit", &object(&fields));
    world.settle()?;
    let landed = memo_text(world)? != stored;
    let opened = [0, 1, 2]
        .map(|at| memo_read(world, at, ("vaults:memoAt", &scan)).map(|[_, text, _]| text == edit));
    let [alice, bob, dave] = opened;
    let (alice, bob, dave) = (alice?, bob?, dave?);
    let mut wrong = Vec::new();
    if answered.is_err() || !landed {
        wrong.push(format!(
            "dave's edit as a member of both vaults did not land: {answered:?}, landed {landed}"
        ));
    }
    if !dave || alice || bob {
        wrong.push(format!(
            "dave's landed edit is not sealed to vault 8: dave opens it {dave}, alice {alice}, bob's first device {bob}"
        ));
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

/// The device's refusal of a sealed argument naming an audience row it does not file
/// (docs/spec/fields/sealed.yaml, Call).
const UNAUDIENCED: &str = "EMBEDDED_INVALID_ARGUMENT sealed argument text names no audience, and its run wrote no sealed value to a row of one";

/// The deployment's refusal of a forwarded `ctx.open` over sealed values, which no device sealed
/// (docs/spec/fields/sealed.yaml, Opened).
const UNHELD: &str = "EMBEDDED_UNHELD";

/// The deployment's reply to that forward.
const FORWARD_REFUSED: &str = "ctx.open computes over sealed values on a member's device";

/// `vaults:edit`'s refusal of a caller who is no member of the memo's own vault.
const NOT_MEMBER: &str = "NOT_A_MEMBER";

/// That refusal as the deployment answers a pushed edit and the device keeps it, a `rejected`
/// revision of the row the edit wrote (docs/spec/mutations/revisions.yaml, Origin).
const KEPT: &str = "rejected:EMBEDDED_REJECTED";

/// Convex's refusal of a document whose `embedded.pairs` is no byte string
/// (docs/spec/fields/lineage.yaml, Packed).
const UNPACKED: &str = "Path: .embedded.pairs";

pub(super) const CROSSED: &str = "a client's object naming `embedded`, its pairs naming vault 7 by vault 8's lineage, reaching memo 0 through Embedded is refused, by the schema's packed pairs for a plain Convex mutation's patch and as a reserved field for a replicated mutation's patch, replace or insert, stores no minted lineage in any pair, and leaves Bob's second device naming vault 7 as itself, his memo for vault 7 in vault 7, and Dave, of vault 8 alone, unable to open it";

/// [`crossed`] by each way through Embedded, gated as [`CROSSED`], and the direct write, gated as
/// [`REACHED`]: each of what went wrong one red.
fn crossings(at: (&str, &str, &Path)) -> bool {
    let mut wrong = Vec::new();
    let mut reach = Vec::new();
    let mut unended = false;
    for how in ["plain", "patch", "replace", "insert", "direct"] {
        match crossed(at, how) {
            Ok((each, reached, waits)) => {
                wrong.extend(each);
                reach.extend(reached);
                unended |= waits;
            }
            Err(error) if how == "direct" => reach.push(format!("{how}: {error}")),
            Err(error) => wrong.push(format!("{how}: {error}")),
        }
    }
    for wrong in wrong.iter().chain(&reach) {
        eprintln!("forged: {wrong}");
    }
    let count = |wrong: &[String]| u64::try_from(wrong.len()).unwrap_or(u64::MAX);
    bench_trace::exact("", CROSSED, "checks", count(&wrong), 0)
        & bench_trace::exact("", REACHED, "checks", count(&reach), 0)
        & bench_trace::exact("", UNENDED, "calls", u64::from(unended), 0)
}

pub(super) const UNENDED: &str = "a member of both vaults rewriting memo 0 by a `ctx.open` over its envelope on a device that files no row of the vault its pair names has the call answered on its own events, never left loading with nothing sent until another call of the device reruns it";

pub(super) const REACHED: &str = "a pair written directly on the deployment, naming vault 7 by vault 8's lineage, places memo 0 in vault 8 on every device holding vault 8 and no row of vault 7, online and offline, as its limit states: an edit there whose audience argument names that lineage, which the device files no row by, is refused on the device and sent nowhere; an edit by a member of vault 8 alone is kept on the device as the rejected revision the deployment's refusal leaves, its memo 0 as it was and opened by no other device; and an edit by a member of both vaults lands sealed to vault 8, opened by its author and not by the devices reading memo 0 in vault 7";
