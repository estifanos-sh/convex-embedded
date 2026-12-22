//! `laid <pack> <socket> [dir]`: a call of `vaults:repay`, whose sealed pay waits in Bob's outbox
//! for the admission of a provider whose sign-in his host has not answered, over the bench
//! application's deployment in process as `paired.rs` plays it (docs/spec/fields/sealed.yaml,
//! Laid; docs/spec/runtime/kernel.yaml, Gated). Three runs:
//!
//! - **kept**: Bob's device holds his vault's key, relaunches and the call runs: it is pushed once
//!   and the deployment's sealed pay changes;
//! - **standin**: Bob's keychain refuses his device's slot reads, so it holds no key of his account
//!   and the pay is laid as a stand-in: once his device relaunches, still holding no key, and the
//!   call runs, it is refused `EMBEDDED_UNHELD`, never pushed, and kept as a `rejected` revision of
//!   the call (docs/spec/mutations/revisions.yaml, Called);
//! - **renamed**: Bob is offline and the provider's host answers another account's token, so the
//!   call is laid again naming that account (docs/spec/storage/outbox.md, Parked).
//!
//! In each, the store Bob's device closes holds no plaintext of the pay.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreInput};
use value::Value;

use super::parked::{booted, gated, pay, plaintext, pushes, text};
use super::{Keychain, World, object};

const ANY: &str = "vaults:repay";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    Kept,
    Standin,
    Renamed,
}

impl Run {
    const fn name(self) -> &'static str {
        match self {
            Self::Kept => "kept",
            Self::Standin => "standin",
            Self::Renamed => "renamed",
        }
    }
}

/// What one run's device and deployment showed once the world was quiet.
#[derive(Default)]
struct Laid {
    /// The calls Bob's closed store held the pay's salary in as plaintext.
    plain: usize,
    /// The records of `secrets:default` Bob's pushes carried.
    pushed: usize,
    /// Whether the deployment's sealed pay of the secret changed once the call ran.
    paid: bool,
    /// The codes of the secret's `rejected` revisions Bob's device holds.
    rejected: Vec<String>,
}

/// Bob's sealed vault and its secret.
fn vault(world: &mut World) -> Result<(Value, Value), String> {
    let created = world.call(
        1,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", text("laid")),
            (
                "pay",
                object(&[("owner", text("bob")), ("salary", Value::Float64(1.0))]),
            ),
        ]),
    )?;
    let field = |name: &str| {
        created
            .get(name)
            .cloned()
            .ok_or_else(|| format!("vaults:create answered no {name}"))
    };
    Ok((field("vault")?, field("secret")?))
}

/// The deployment's envelope of the secret's pay, as Bob's device reads it.
fn sealed(world: &mut World, secret: &Value) -> Result<Value, String> {
    world.call(
        1,
        CallKind::Query,
        "vaults:paid",
        &object(&[("secret", secret.clone())]),
    )
}

fn measured(pack: &str, program: &str, dir: &Path, run: Run) -> Result<Laid, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Laid, String> {
        let (vault, secret) = vault(&mut world)?;
        world.settle()?;
        if run == Run::Standin {
            world.peers.get_mut(1).ok_or("no bob")?.keychain = Keychain::Refused;
            world.restart_between(1, true, &|_| Ok(()))?;
            world.settle()?;
        }
        let before = sealed(&mut world, &secret)?;
        world.socket.heard = Some(Vec::new());
        let args = object(&[
            ("secret", secret.clone()),
            ("vault", vault),
            ("run", text("laid")),
            ("pay", pay()),
        ]);
        let tab = (run == Run::Renamed).then_some("carol");
        if run == Run::Renamed {
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            peer.online = false;
            peer.driven
                .drive(vec![CoreInput::Network { online: false }])?;
        }
        gated(&mut world, tab, ANY, &args)?;
        if run == Run::Renamed {
            world.settle()?;
        }
        let standing = world.peers.get(1).ok_or("no bob")?.driven.core.standing();
        let held = std::cell::Cell::new(0);
        world.peers.get_mut(1).ok_or("no bob")?.online = true;
        world.restart_between(1, true, &|path| {
            held.set(plaintext(path, &standing)?);
            Ok(())
        })?;
        world.settle()?;
        let (order, _) = pushes(&mut world);
        let pushed = order.iter().filter(|function| *function == ANY).count();
        let called = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
        let rejected = called
            .get("page")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |page| {
                page.iter().filter_map(super::oracle::rejected).collect()
            });
        let paid = sealed(&mut world, &secret)? != before;
        Ok(Laid {
            plain: held.get(),
            pushed,
            paid,
            rejected,
        })
    })();
    world.socket.close();
    ran
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale laid <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("laid"),
        PathBuf::from,
    );
    let [kept, standin, renamed] = [Run::Kept, Run::Standin, Run::Renamed].map(|run| {
        let at = dir.join(run.name());
        let measured = measured(pack, program, &at, run);
        std::fs::remove_dir_all(&at).ok();
        measured.unwrap_or_else(|error| {
            eprintln!("laid {}: {error}", run.name());
            Laid {
                plain: usize::MAX,
                ..Laid::default()
            }
        })
    });
    let shown = |laid: &Laid| serde_json::json!({ "plain": laid.plain, "pushed": laid.pushed, "paid": laid.paid, "rejected": laid.rejected });
    println!(
        "laid {}",
        serde_json::json!({ "kept": shown(&kept), "standin": shown(&standin), "renamed": shown(&renamed) })
    );
    let unheld = standin
        .rejected
        .iter()
        .filter(|code| *code == "EMBEDDED_UNHELD")
        .count();
    let passes = [
        (
            "closed stores holding a laid call's sealed argument as plaintext",
            (kept.plain + standin.plain + renamed.plain) as u64,
            0,
        ),
        (
            "kept laid calls pushed once and applied",
            u64::from(kept.pushed == 1 && kept.paid && kept.rejected.is_empty()),
            1,
        ),
        (
            "stand-ins refused EMBEDDED_UNHELD and kept as a rejected revision",
            unheld as u64,
            1,
        ),
        (
            "stand-ins pushed or paid",
            standin.pushed as u64 + u64::from(standin.paid),
            0,
        ),
    ]
    .map(|(name, count, bound)| {
        let pass = count == bound;
        println!(
            "{}",
            gate(
                "core laid arguments",
                name,
                "calls",
                (1, 1),
                (count, count),
                &format!("= {bound}"),
                pass
            )
        );
        pass
    });
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
