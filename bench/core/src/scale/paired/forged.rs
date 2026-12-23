//! docs/spec/storage/ids.md, Behind; docs/spec/fields/lineage.yaml, Inline; docs/spec/fields/sealed.yaml,
//! Rooted: a memo row the deployment stored before a minted id no replay inserted named no row, its
//! `pairs` naming its vault by a minted id spelled with the vault's own hosted bytes, lands on a
//! device holding that vault under its real lineage, and on one meeting both lineages in its first
//! page of the vault: neither names the vault by the forged id, asks or seals anything under it,
//! or loses the memo.

use std::path::Path;

use binding::CallKind;
use value::Value;

use super::audiences::{joined, opened, vaults};
use super::{World, object};

/// The memo text Alice seals, which the planted copy carries as she sealed it.
const PLANTED: &str = "planted";

/// The minted id of `table` spelled with the 16 bytes of `hosted`, the id the deployment once
/// mapped to `hosted` itself.
fn forged(table: &str, hosted: &str) -> Option<String> {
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
    Some(value::Minted { table, bits }.text())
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

/// What device `at` (`who`) got wrong of `vault`'s memos: the planted memo `planted` missing, its
/// vault shown other than the honest memo's `honest`, or its text other than Alice sealed.
fn shown(
    world: &mut World,
    (at, who): (usize, &str),
    vault: &str,
    (honest, planted): (&str, &str),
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
    let (Some(honest), Some(planted)) = (row(honest), row(planted)) else {
        wrong.push(format!(
            "{who} lists {} of the vault's memos, the planted one {}",
            rows.len(),
            if row(planted).is_some() {
                "among them"
            } else {
                "missing"
            }
        ));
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

/// Each check of the forged memo a device got wrong.
fn planted((pack, program, dir): (&str, &str, &Path)) -> Result<Vec<String>, String> {
    let (mut world, pay) = opened(pack, program, &dir.join("forged"))?;
    let mut bob = super::Peer::new(
        "bob",
        2,
        super::Driven::apart(pack, &dir.join("forged-bob"))?,
    );
    bob.token = super::token("bob");
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let vault = vaults(&mut world, &pay, (1, 1), "forged")?
        .first()
        .cloned()
        .ok_or("no vault")?;
    let forged = forged("vaults", &vault).ok_or("the vault's id spells no bytes")?;
    let honest = match world.loaded(
        0,
        CallKind::Mutation,
        "vaults:memo",
        &object(&[
            ("vault", Value::String(vault.clone())),
            ("n", Value::Float64(0.0)),
            ("text", Value::String(PLANTED.to_owned())),
        ]),
    )? {
        Some(Value::String(memo)) => memo,
        other => return Err(format!("vaults:memo answered {other:?}")),
    };
    world.settle()?;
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
        serde_json::json!({ vault.clone(): forged }),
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
    let mut wrong = Vec::new();
    shown(
        &mut world,
        (0, "alice"),
        &vault,
        (&honest, &planted),
        &mut wrong,
    )?;
    match world.loaded(
        0,
        CallKind::Mutation,
        "vaults:memo",
        &object(&[
            ("vault", Value::String(vault.clone())),
            ("n", Value::Float64(2.0)),
            ("text", Value::String("after".to_owned())),
        ]),
    )? {
        Some(Value::String(_)) => {}
        other => wrong.push(format!(
            "alice's memo sealed after the plant answered {other:?}"
        )),
    }
    world.settle()?;
    joined(&mut world, 1, (&vault, 1))?;
    shown(
        &mut world,
        (1, "bob"),
        &vault,
        (&honest, &planted),
        &mut wrong,
    )?;
    let heard = world.socket.heard.take().unwrap_or_default();
    for frame in named(&heard, &forged) {
        wrong.push(format!("a device named the forged id {forged}: {frame}"));
    }
    world.socket.close();
    Ok(wrong)
}

pub(super) const FORGED: &str = "a memo the deployment stored with its vault forged among its pairs, as a minted id spelled with the vault's hosted bytes, lands on the device holding the vault under its lineage and on a member meeting both in one page as the honest memo does: listed in the vault, its vault named as the honest memo's, its text opened, and no frame naming the forged id";

/// [`planted`], gated: each failed check one red.
pub(super) fn forgeries(at: (&str, &str, &Path)) -> bool {
    match planted(at) {
        Ok(wrong) => {
            for wrong in &wrong {
                eprintln!("forged: {wrong}");
            }
            bench_trace::exact(
                "",
                FORGED,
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
