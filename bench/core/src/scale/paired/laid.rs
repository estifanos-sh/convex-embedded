//! `laid <pack> <socket> [dir]`: a call of `vaults:repay`, whose sealed pay waits in Bob's outbox
//! for the deployment's admission of a provider whose token his host read, laid naming his account
//! before he relaunches, over the bench application's deployment in process as `paired.rs` plays
//! it (docs/spec/fields/sealed.yaml, Laid; docs/spec/runtime/kernel.yaml, Gated). An update of the
//! application is Bob's placed pack with `vaults:repay`'s sealed declaration rewritten, which his
//! device's next launch installs.
//! Eight runs:
//!
//! - **kept**: Bob's device holds his vault's key, relaunches and the call runs: it is pushed once
//!   and the deployment's sealed pay changes;
//! - **standin**: Bob's keychain refuses his device's slot reads, so it holds no key of his account
//!   and the pay is laid as a stand-in: once the call runs, still holding no key, it is refused
//!   `EMBEDDED_UNHELD` and never pushed, heard by its caller or, with none left, kept as a
//!   `rejected` revision of the call (docs/spec/mutations/revisions.yaml, Called);
//! - **renamed**: Bob is offline and the provider's host answers another account's token, so the
//!   call is laid again naming that account (docs/spec/storage/outbox.md, Parked);
//! - **resealed**: an update that seals nothing lays the pay Bob passed, a one-item array, as given,
//!   and the update that seals it again runs it: never pushed or applied as the item;
//! - **unsealed**: the pay is laid sealed and an update that seals nothing runs it: refused
//!   `EMBEDDED_UNHELD`, never pushed or applied;
//! - **unresolved**, **malformed**: an update whose sealed declaration of the pay names no sealed
//!   field of the schema, or names no audience, refuses the call as it is laid;
//! - **forged**: Bob's offline device is called with the pay spelled as a laid mark, a field named
//!   `$laid`, which it refuses `EMBEDDED_INVALID_ARGUMENT`, as Convex refuses a `$` field name.
//!
//! In each but resealed, the store Bob's device closes holds no plaintext of the pay.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::Value;

use super::parked::{booted, gated, pay, plaintext, pushes, text};
use super::{Keychain, World, object};

const ANY: &str = "vaults:repay";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    Kept,
    Standin,
    Renamed,
    Resealed,
    Unsealed,
    Unresolved,
    Malformed,
    Forged,
}

impl Run {
    const fn name(self) -> &'static str {
        match self {
            Self::Kept => "kept",
            Self::Standin => "standin",
            Self::Renamed => "renamed",
            Self::Resealed => "resealed",
            Self::Unsealed => "unsealed",
            Self::Unresolved => "unresolved",
            Self::Malformed => "malformed",
            Self::Forged => "forged",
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
    /// The codes of the call's `rejected` revisions Bob's device holds.
    rejected: Vec<String>,
    /// The code Bob's device answered the call with as it was laid or its account read or, forged,
    /// as it was called.
    refused: Option<String>,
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

/// The item `name` of a section's container, read as `pack::encode` writes it
/// (docs/spec/runtime/pack/dat.yaml, Container): every item, by its name within the section.
fn items(section: &str, bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let malformed = || format!("the {section} section is not a container");
    let word = |at: usize| {
        bytes
            .get(at..at + 4)
            .and_then(|word| word.try_into().ok())
            .map(|word| u32::from_le_bytes(word) as usize)
            .ok_or_else(malformed)
    };
    let table = usize::from(u16::from_le_bytes(
        bytes
            .get(..2)
            .and_then(|head| head.try_into().ok())
            .ok_or_else(malformed)?,
    ));
    let count = word(table)?;
    let mut items = Vec::with_capacity(count);
    for at in 0..count {
        let name = table + word(table + 4 + 8 * at)?;
        let start = table + word(table + 8 + 8 * at)?;
        let end = if at + 1 == count {
            bytes.len()
        } else {
            table + word(table + 8 + 8 * (at + 1))?
        };
        let name = bytes
            .get(name..)
            .and_then(|rest| rest.split(|&byte| byte == 0).next())
            .and_then(|name| std::str::from_utf8(name).ok())
            .and_then(|name| name.strip_prefix(section)?.strip_prefix('/'))
            .ok_or_else(malformed)?;
        let data = bytes.get(start..end).ok_or_else(malformed)?;
        items.push((name.to_owned(), data.to_vec()));
    }
    Ok(items)
}

/// Bob's placed pack, beside the store at `store`, as an update of the application places it:
/// `vaults:repay` declaring `sealed` its sealed arguments, or none, under a manifest no key signed,
/// which the bench's devices install as an application built without a key does.
fn updated(store: &Path, sealed: Option<Value>) -> Result<Vec<u8>, String> {
    let dir = store
        .parent()
        .ok_or("a store in no directory")?
        .join("pack");
    let root = dir.join("manifest");
    let read = std::fs::read(&root).map_err(|error| error.to_string())?;
    let manifest =
        pack::Manifest::decode(&read, &runtime::ENGINE).map_err(|error| error.to_string())?;
    let app = manifest
        .section("app")
        .ok_or("a pack with no app section")?;
    let bytes = std::fs::read(dir.join(app.file())).map_err(|error| error.to_string())?;
    let mut items = items("app", &bytes)?;
    let functions = items
        .iter_mut()
        .find(|(name, _)| name == "functions")
        .ok_or("a pack that records no functions")?;
    let Ok(Value::Array(mut described)) = Value::decode(&functions.1) else {
        return Err("a pack whose functions are no array".to_owned());
    };
    let repay = described
        .iter_mut()
        .find_map(|item| match item {
            Value::Object(item) if item.get("name").and_then(Value::as_str) == Some(ANY) => {
                Some(item)
            }
            _ => None,
        })
        .ok_or("a pack with no vaults:repay")?;
    repay.insert("sealed", sealed.unwrap_or(Value::Null));
    functions.1 = Value::Array(described).encode();
    let bytes = pack::encode("app", items).map_err(|error| error.to_string())?;
    let section = pack::Section::new("app", pack::Digest::of(&bytes), bytes.len() as u64)
        .ok_or("no app section")?;
    std::fs::write(dir.join(section.file()), &bytes).map_err(|error| error.to_string())?;
    let sections = manifest
        .sections()
        .iter()
        .map(|held| {
            if held.name() == "app" {
                section.clone()
            } else {
                held.clone()
            }
        })
        .collect();
    let rewritten = pack::Manifest::new(manifest.engine, manifest.graph, manifest.schema, sections)
        .map_err(|error| error.to_string())?;
    std::fs::write(&root, rewritten.encode()).map_err(|error| error.to_string())?;
    Ok(read)
}

/// Bob's device relaunched as `run` begins: under an update of the application, its keychain
/// refusing, or as it was; the manifest an update replaced kept in `original`.
fn relaunched(
    world: &mut World,
    run: Run,
    original: &std::cell::RefCell<Vec<u8>>,
) -> Result<(), String> {
    let update = move |sealed: Option<Value>| {
        move |path: &Path| {
            let read = updated(path, sealed.clone())?;
            original.borrow_mut().clone_from(&read);
            Ok(())
        }
    };
    match run {
        Run::Standin => {
            world.peers.get_mut(1).ok_or("no bob")?.keychain = Keychain::Refused;
            world.restart_between(1, true, &|_| Ok(()))?;
        }
        Run::Resealed => world.restart_between(1, true, &update(None))?,
        Run::Unresolved => world.restart_between(
            1,
            true,
            &update(Some(object(&[(
                "pay",
                object(&[
                    ("audience", text("vault")),
                    ("table", text("secrets")),
                    ("field", text("unsealed")),
                ]),
            )]))),
        )?,
        Run::Malformed => world.restart_between(
            1,
            true,
            &update(Some(object(&[(
                "pay",
                object(&[("table", text("secrets"))]),
            )]))),
        )?,
        Run::Kept | Run::Renamed | Run::Unsealed | Run::Forged => {}
    }
    Ok(())
}

/// Bob's device, offline, called with `args` as the application passed them, its sealed pay
/// spelled as a laid mark: the code it answered, and the pushes once it is back online.
fn forge(world: &mut World, args: &Value) -> Result<Laid, String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    peer.online = false;
    peer.driven
        .drive(vec![CoreInput::Network { online: false }])?;
    let call = peer.driven.next_call();
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: super::super::device::request(CallKind::Mutation, ANY, args),
    }])?;
    let refused = match peer.driven.settled(call) {
        Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => Some(format!(
            "{}: {}",
            failure.code.unwrap_or_default(),
            failure.message
        )),
        _ => None,
    };
    peer.online = true;
    peer.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    world.settle()?;
    Ok(Laid {
        pushed: pushes(world).1.len(),
        refused,
        ..Laid::default()
    })
}

/// The code Bob's device refused `call` with, if it settled.
fn answered(world: &mut World, call: u32) -> Option<String> {
    match world.peers.get_mut(1)?.driven.settled(call)? {
        CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure } => {
            Some(failure.code.unwrap_or_default())
        }
        _ => None,
    }
}

/// Bob's host answers the token reads his core asked with his token, and nothing else of his
/// turn runs: the call is laid naming his account while its provider still waits for the
/// deployment's admission, which the relaunch keeps (docs/spec/runtime/kernel.yaml, Gated).
fn read(world: &mut World) -> Result<(), String> {
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let heard = peer
        .driven
        .heard
        .as_mut()
        .map_or_else(Vec::new, std::mem::take);
    let mut answers = Vec::new();
    for effect in heard {
        match effect {
            CoreEffect::Auth { op, provider, .. } => answers.push(peer.answer(op, provider, None)),
            effect => peer.driven.heard.get_or_insert_default().push(effect),
        }
    }
    peer.driven.drive(answers)
}

fn measured(pack: &str, program: &str, dir: &Path, run: Run) -> Result<Laid, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Laid, String> {
        let (vault, secret) = vault(&mut world)?;
        let original = std::cell::RefCell::new(Vec::new());
        relaunched(&mut world, run, &original)?;
        world.settle()?;
        let before = sealed(&mut world, &secret)?;
        world.socket.heard = Some(Vec::new());
        let given = match run {
            Run::Resealed => Value::Array(vec![pay()]),
            Run::Forged => object(&[("$laid", Value::Array(vec![pay()]))]),
            _ => pay(),
        };
        let args = object(&[
            ("secret", secret.clone()),
            ("vault", vault),
            ("run", text("laid")),
            ("pay", given),
        ]);
        if run == Run::Forged {
            return forge(&mut world, &args);
        }
        let tab = if run == Run::Renamed {
            super::parked::Tab::Signed("carol")
        } else {
            super::parked::Tab::Host
        };
        if run == Run::Renamed {
            let peer = world.peers.get_mut(1).ok_or("no bob")?;
            peer.online = false;
            peer.driven
                .drive(vec![CoreInput::Network { online: false }])?;
        }
        let call = gated(&mut world, (1, tab), ANY, &args)?;
        let mut refused = answered(&mut world, call);
        if run == Run::Renamed {
            world.settle()?;
        } else {
            read(&mut world)?;
            refused = refused.or_else(|| answered(&mut world, call));
        }
        let standing = world.peers.get(1).ok_or("no bob")?.driven.core.standing();
        let held = std::cell::Cell::new(0);
        world.peers.get_mut(1).ok_or("no bob")?.online = true;
        world.restart_between(1, true, &|path| {
            held.set(plaintext(path, &standing)?);
            match run {
                Run::Resealed => std::fs::write(
                    path.parent()
                        .ok_or("no directory")?
                        .join("pack")
                        .join("manifest"),
                    &*original.borrow(),
                )
                .map_err(|error| error.to_string()),
                Run::Unsealed => updated(path, None).map(|_| ()),
                _ => Ok(()),
            }
        })?;
        world.settle()?;
        let pushed = pushes(&mut world).1.len();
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
            refused,
        })
    })();
    world.socket.close();
    ran
}

/// Each gate of the row: its name, its count and its bound.
fn passes(
    [
        forged,
        kept,
        standin,
        renamed,
        resealed,
        unsealed,
        unresolved,
        malformed,
    ]: [&Laid; 8],
) -> [(&'static str, u64, u64); 8] {
    let unheld = |laid: &Laid| {
        laid.rejected
            .iter()
            .filter(|code| *code == "EMBEDDED_UNHELD")
            .count() as u64
    };
    let ran = |laid: &Laid| laid.pushed as u64 + u64::from(laid.paid);
    [
        (
            "closed stores holding a laid call's sealed argument as plaintext",
            [kept, standin, renamed, unsealed, unresolved, malformed]
                .iter()
                .map(|laid| laid.plain as u64)
                .sum(),
            0,
        ),
        (
            "kept laid calls pushed once and applied",
            u64::from(kept.pushed == 1 && kept.paid && kept.rejected.is_empty()),
            1,
        ),
        (
            "stand-ins refused EMBEDDED_UNHELD, to their caller or as a rejected revision",
            unheld(standin) + u64::from(standin.refused.as_deref() == Some("EMBEDDED_UNHELD")),
            1,
        ),
        ("stand-ins pushed or paid", ran(standin), 0),
        (
            "laid calls pushed or paid under an update that changed their sealing",
            ran(resealed) + ran(unsealed),
            0,
        ),
        (
            "laid sealed arguments an update stopped sealing refused EMBEDDED_UNHELD",
            if unsealed.refused.is_none() {
                unheld(unsealed)
            } else {
                0
            },
            1,
        ),
        (
            "calls refused as laid whose sealed declaration does not resolve",
            [unresolved, malformed]
                .iter()
                .filter(|laid| laid.refused.is_some())
                .count() as u64,
            2,
        ),
        (
            "calls naming a field that starts with '$' refused EMBEDDED_INVALID_ARGUMENT, unpushed",
            u64::from(
                forged.refused.as_deref().is_some_and(|refused| {
                    refused.starts_with(
                        "EMBEDDED_INVALID_ARGUMENT: Field name $laid starts with a '$'",
                    )
                }) && forged.pushed == 0,
            ),
            1,
        ),
    ]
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
    let [
        kept,
        standin,
        renamed,
        resealed,
        unsealed,
        unresolved,
        malformed,
        forged,
    ] = [
        Run::Kept,
        Run::Standin,
        Run::Renamed,
        Run::Resealed,
        Run::Unsealed,
        Run::Unresolved,
        Run::Malformed,
        Run::Forged,
    ]
    .map(|run| {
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
    let shown = |laid: &Laid| serde_json::json!({ "plain": laid.plain, "pushed": laid.pushed, "paid": laid.paid, "rejected": laid.rejected, "refused": laid.refused });
    println!(
        "laid {}",
        serde_json::json!({
            "kept": shown(&kept),
            "standin": shown(&standin),
            "renamed": shown(&renamed),
            "resealed": shown(&resealed),
            "unsealed": shown(&unsealed),
            "unresolved": shown(&unresolved),
            "malformed": shown(&malformed),
            "forged": shown(&forged),
        })
    );
    let passes = passes([
        &forged,
        &kept,
        &standin,
        &renamed,
        &resealed,
        &unsealed,
        &unresolved,
        &malformed,
    ])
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
