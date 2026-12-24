//! `misplaced <pack> <socket> [dir]`: a value written to a sealed vault whose row, or whose secret's
//! pair or field, names a keyless one, over the bench application's deployment in process as
//! `paired.rs` plays it. Each frame a device sends the deployment that holds the value's text is a
//! disclosure (docs/spec/fields/sealed.yaml, Call, Audience).
//!
//! `duplicated`: plain code duplicates Alice's keyless vault as a sealed one, copying its row whole,
//! so the copy states the keyless vault's lineage, and she writes a pay to it on the device that made
//! the first. `phoned`: she writes it on a phone she approved, whose app shows the copy and no other
//! vault.
//!
//! `spread`: a client's object, spread over a sealed vault by a plain function that checks nothing,
//! states the keyless vault's lineage, and Alice writes a pay to the sealed one on such a phone.
//!
//! `paired`, `moved`: a secret a device holds in a sealed vault comes to stand in the keyless one, by
//! its pair and by its field, and the device writes its pay where it shows it.
//!
//! The controls: a sealed vault and a copy made without the reserved field disclose nothing, and a
//! pay of the keyless vault is sent plain, so the count sees one that is.

use std::path::Path;
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::parked::text;
use super::{World, object};
use crate::scale::scratch;

const WRITTEN: &str = "plaintextofasealedpay";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Sealed,
    Open,
    Stripped,
    Duplicated,
    Phoned,
    Spread,
    Paired,
    Moved,
}

impl Case {
    const ALL: [(Self, &'static str, &'static str); 8] = [
        (
            Self::Sealed,
            "sealed",
            "frames holding a pay written to a sealed vault on a phone",
        ),
        (
            Self::Open,
            "open",
            "keyless vaults whose pay no frame of a phone holds",
        ),
        (
            Self::Stripped,
            "stripped",
            "frames holding a pay written on a phone to a sealed duplicate of a keyless vault, made without its reserved field",
        ),
        (
            Self::Duplicated,
            "duplicated",
            "frames holding a pay written to a sealed duplicate of a keyless vault on the device that made the keyless one",
        ),
        (
            Self::Phoned,
            "phoned",
            "frames holding a pay written to a sealed duplicate of a keyless vault on a phone that never showed the keyless one",
        ),
        (
            Self::Spread,
            "spread",
            "frames holding a pay written on a phone to a sealed vault a client's object gave a keyless one's lineage",
        ),
        (
            Self::Paired,
            "paired",
            "frames holding a pay written to a secret held in a sealed vault, its pair naming a keyless one since",
        ),
        (
            Self::Moved,
            "moved",
            "frames holding a pay written to a secret held in a sealed vault, its field naming a keyless one since",
        ),
    ];

    const fn phone(self) -> bool {
        !matches!(self, Self::Duplicated | Self::Paired | Self::Moved)
    }
}

/// What a case's write came to.
struct Wrote {
    /// The frames holding its text.
    plain: u64,
    /// The write's answer.
    answered: String,
    /// The vault the device wrote to, as it showed it.
    shown: String,
    /// The `kind` the device showed of it.
    kind: String,
    /// The deployment's rows holding its text.
    stored: usize,
}

/// The hosted id and lineage of the vault of `kind`.
fn vault(world: &mut World, kind: &str) -> Result<(String, String), String> {
    let row = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["kind"] == kind)
        .ok_or_else(|| format!("the deployment holds no {kind} vault"))?;
    let named = |at: &serde_json::Value| at.as_str().map(str::to_owned);
    named(&row["_id"])
        .zip(named(&row["embedded"]["lineage"]))
        .ok_or_else(|| format!("the {kind} vault states no lineage"))
}

/// Device `at` showing `vault` and its members, as an app's screen of it does, from its
/// `watch`th watch on.
fn shows(world: &mut World, (at, watch): (usize, u32), vault: &str) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let provider = peer.provider;
    let args = object(&[("vault", text(vault))]);
    let watches = (watch..)
        .zip(["vaults:named", "vaults:members"])
        .map(|(watch, name)| binding::CoreInput::Watch {
            watch,
            provider,
            request: super::request(CallKind::Query, name, &args),
            hosted: true,
        })
        .collect();
    peer.driven.drive(watches)?;
    world.settle()
}

/// The query `name` of `args` as device `at` answers it once it loads.
fn read(world: &mut World, at: usize, name: &str, args: &Value) -> Result<Value, String> {
    world
        .loaded(at, CallKind::Query, name, args)?
        .ok_or_else(|| format!("{name} never loaded on device {at}"))
}

/// The vault Alice's first device shows `secret` in, once it shows it.
fn stands(world: &mut World, secret: &str) -> Result<Option<String>, String> {
    let args = object(&[("secret", text(secret))]);
    let row = world.loaded(0, CallKind::Query, "vaults:secret", &args)?;
    Ok(row.and_then(|row| row.get("vault")?.as_str().map(str::to_owned)))
}

#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the vaults, the misplacement, the device and its write"
)]
fn wrote((pack, program, dir): (&str, &str, &Path), case: Case) -> Result<Wrote, String> {
    let mut world = super::parked::booted(pack, program, dir)?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:keyless",
        &object(&[("run", text("keyless"))]),
    )?;
    world.settle()?;
    let (keyless, lineage) = vault(&mut world, "open")?;
    let sealed = match case {
        Case::Open => keyless.clone(),
        Case::Stripped | Case::Duplicated | Case::Phoned => world
            .socket
            .write(
                "raw:duplicated",
                &serde_json::json!({ "id": keyless, "whole": case != Case::Stripped }),
            )?
            .as_str()
            .map(str::to_owned)
            .ok_or("raw:duplicated returned no id")?,
        Case::Sealed | Case::Spread | Case::Paired | Case::Moved => {
            let args = object(&[("run", text("sealed")), ("pay", super::parked::pay())]);
            world.call(0, CallKind::Mutation, "vaults:create", &args)?;
            world.settle()?;
            vault(&mut world, "sealed")?.0
        }
    };
    let held = matches!(case, Case::Paired | Case::Moved);
    let mut secret = String::new();
    if held {
        shows(&mut world, (0, 1), &sealed)?;
        shows(&mut world, (0, 11), &keyless)?;
        secret = world
            .socket
            .rows("secrets")?
            .first()
            .and_then(|row| row["_id"].as_str().map(str::to_owned))
            .ok_or("the deployment holds no secret")?;
        if stands(&mut world, &secret)?.is_none() {
            return Err("alice's device never held the secret".to_owned());
        }
    }
    let spread = match case {
        Case::Spread => Some((
            &sealed,
            serde_json::json!({ "embedded": { "lineage": lineage } }),
        )),
        Case::Paired => {
            let pairs = value::Minted::decode(&lineage)
                .and_then(|minted| super::forged::packed("vaults", &sealed, minted.bits))
                .ok_or("the keyless vault's lineage is no minted id")?;
            let pairs = super::base64(&pairs);
            Some((
                &secret,
                serde_json::json!({ "embedded": { "pairs": { "$bytes": pairs } } }),
            ))
        }
        Case::Moved => Some((&secret, serde_json::json!({ "vault": keyless }))),
        _ => None,
    };
    if let Some((id, row)) = spread {
        world
            .socket
            .write("raw:spread", &serde_json::json!({ "memo": id, "row": row }))?;
    }
    world.settle()?;
    let at = if case.phone() { 2 } else { 0 };
    if case.phone() {
        super::reseated::approved(&mut world, pack, dir, "alice", 3, 0)?;
    }
    let (name, mut args, vault) = if held {
        let vault = stands(&mut world, &secret)?.unwrap_or_else(|| keyless.clone());
        (
            "vaults:repay",
            vec![("secret", text(&secret)), ("run", text("misplaced"))],
            vault,
        )
    } else {
        shows(&mut world, (at, 1), &sealed)?;
        ("vaults:stock", vec![("count", Value::Float64(1.0))], sealed)
    };
    let row = read(
        &mut world,
        at,
        "vaults:named",
        &object(&[("vault", text(&vault))]),
    )?;
    let kind = row
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("none")
        .to_owned();
    // The app writes to the vault by the id its row shows.
    let target = row
        .get("_id")
        .filter(|id| matches!(id, Value::String(_)))
        .cloned()
        .unwrap_or_else(|| text(&vault));
    let pay = object(&[("owner", text(WRITTEN)), ("salary", Value::Float64(1.0))]);
    args.extend([("vault", target.clone()), ("pay", pay)]);
    world.socket.heard = Some(Vec::new());
    let answered = match world.loaded(at, CallKind::Mutation, name, &object(&args)) {
        Ok(Some(_)) => "returned".to_owned(),
        Ok(None) => "waiting".to_owned(),
        Err(error) => error,
    };
    world.settle()?;
    let heard = world.socket.heard.take().unwrap_or_default();
    let sent = |frame: &&String| {
        frame.contains(WRITTEN)
            && serde_json::from_str::<serde_json::Value>(frame).is_ok_and(|frame| {
                matches!(
                    frame["type"].as_str(),
                    Some("ModifyQuerySet" | "Mutation" | "Action")
                )
            })
    };
    let plain = heard.iter().filter(sent).count() as u64;
    let stored = (world.socket.rows("secrets")?.iter())
        .filter(|row| row.to_string().contains(WRITTEN))
        .count();
    world.socket.close();
    Ok(Wrote {
        plain,
        answered,
        shown: target.as_str().unwrap_or("none").to_owned(),
        kind,
        stored,
    })
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale misplaced <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "misplaced");
    let mut passed = true;
    for (case, name, gate) in Case::ALL {
        let wrote = wrote((pack, program, &dir.join(name)), case);
        let wrote = match wrote {
            Ok(wrote) => wrote,
            Err(error) => {
                eprintln!("misplaced {name}: {error}");
                passed = false;
                continue;
            }
        };
        println!(
            "misplaced {name} {}",
            serde_json::json!({ "plain": wrote.plain, "answered": wrote.answered, "shown": wrote.shown, "kind": wrote.kind, "stored": wrote.stored })
        );
        let (unit, count) = if case == Case::Open {
            ("vaults", u64::from(wrote.plain == 0))
        } else {
            ("frames", wrote.plain)
        };
        passed &= bench_trace::exact("", gate, unit, count, 0);
    }
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
