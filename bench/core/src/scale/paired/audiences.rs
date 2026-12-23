//! `audiences <pack> <socket> [dir]`: calls naming audience rows of 950 KiB, over the bench
//! application's deployment in process as `paired.rs` plays it, Alice's vaults each keyed
//! (`vaults:create`) and holding a plain `run` of 950 KiB. One call seals a pay to a vault beside a
//! plain `pad` of 15.5 MiB (`vaults:padded`): her push hands its run the vault it read only while
//! its crossing's arguments still fit (docs/spec/fields/sealed.yaml, Rooted). Another writes nine
//! vaults' `pages`, sealing a pay to each (`vaults:nine`): plain Convex reads each vault once, by
//! its patch, 8.35 MiB within its 16 MiB `bytesRead`, and so does her push, at vaults of 95 KiB and
//! of 950 KiB alike (docs/spec/fields/log.yaml, Snapshot, Hold; principles.Convex). A third writes
//! nine vaults' plain `run` and `pages` in one patch each (`vaults:both`), which plain Convex reads
//! once a vault too. Two more read 16 vaults first, leaving the read limit more and less than a
//! vault: one writes a vault's `marks`, its `pages`, both, or `pages` and `leaves` in one patch, which reads no row, so her run stores
//! it and it lands (`vaults:heavy`; runtime/limits/transactions.yaml, Replay; fields/log.yaml,
//! Hold); one writes a vault's `pages` beside
//! another's plain `run`, with and without a nested write of the same `pages` it caught, whose
//! read stays counted as plain Convex counts it, so the call reads the row twice
//! (`vaults:retry`; runtime/dispatch.yaml, Foreseen). Where a vault it reads
//! grows on the deployment while she is offline, past what the read limit leaves the row her
//! write reads after its handler, the deployment refuses `vaults:retry` typed, as
//! plain Convex refuses them (runtime/limits/transactions.yaml, Replay). Two more write `pages`
//! beside a plain write their push carries after the handler, of a second vault's `run`
//! (`vaults:second`) and of a row the handler inserted and patched (`vaults:born`): each lands
//! where one read of that row fits, and is refused typed once the deployment grew a read past it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::{flat, gate, one};
use binding::CallKind;
use value::Value;

use super::{World, object};

const RUN: &str = "audiences";
/// The vaults `vaults:nine` writes: 8.35 MiB, read once within Convex's 16 MiB, twice past it.
const NINE: usize = 9;
/// The vaults a call reads before its write at the read limit's edge.
const GETS: usize = 16;
/// The vault a call reads beside them: the read limit still leaves room for the row it writes.
const WITHIN: usize = 4096;
/// Added to [`WITHIN`]: the read limit leaves room for the field's own reads, not for its row.
const PAST: usize = 480 * 1024;
/// The vault a call reads beside one fewer than [`GETS`]: the read limit leaves room for one read
/// of the row it writes, not two.
const SHORT: usize = 700 * 1024;
/// The vault a call reads beside them that leaves the read limit room for the row it writes by
/// less than [`GROWN`].
const GROWING: usize = 192 * 1024;
/// What the deployment adds to the [`GROWING`] vault while the device is offline.
const GROWN: usize = 64 * 1024;
/// The vault's `run`: 950 KiB, too large to cross beside the pad.
const BYTES: usize = 950 * 1024;
/// The call's plain argument: within Convex's 16 MiB argument limit by more than the call's own
/// envelope, within it by less than the vault.
const PAD: usize = 15 * 1024 * 1024 + 512 * 1024;

/// The deployment with Alice booted on it, and the pay her calls seal.
pub(super) fn opened(pack: &str, program: &str, dir: &Path) -> Result<(World, Value), String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let pay = object(&[
        ("owner", Value::String("alice".to_owned())),
        ("salary", Value::Float64(1.0)),
    ]);
    Ok((world, pay))
}

/// Each vault of `count` Alice creates, its `run` of `bytes`, by its deployment id.
pub(super) fn vaults(
    world: &mut World,
    pay: &Value,
    (count, bytes): (usize, usize),
    run: &str,
) -> Result<Vec<String>, String> {
    for n in 0..count {
        let named = format!("{run}{n}{}", "r".repeat(bytes));
        world.call(
            0,
            CallKind::Mutation,
            "vaults:create",
            &object(&[("run", Value::String(named)), ("pay", pay.clone())]),
        )?;
        world.settle()?;
    }
    Ok(world
        .socket
        .rows("vaults")?
        .iter()
        .filter(|row| {
            row["run"]
                .as_str()
                .is_some_and(|named| named.starts_with(run))
        })
        .filter_map(|row| row["_id"].as_str().map(str::to_owned))
        .collect())
}

/// What one call writing nine vaults of `bytes` came to: the vaults whose `pages` the deployment
/// holds written once it settled, the call's answer, and its push's documents and bytes read.
struct Nine {
    written: u64,
    answered: String,
    read: u64,
    bytes: u64,
}

/// `function` called over nine vaults of `bytes` Alice created, sealing a pay to each where it is
/// `vaults:nine`.
fn nine(
    (pack, program, dir): (&str, &str, &Path),
    function: &str,
    bytes: usize,
) -> Result<Nine, String> {
    let (mut world, pay) = opened(pack, program, &dir.join(format!("{function}-{bytes}")))?;
    let named = vaults(&mut world, &pay, (NINE, bytes), "nine")?;
    let mut args: Vec<(String, Value)> = Vec::new();
    for (n, vault) in named.iter().enumerate() {
        args.push((format!("v{n}"), Value::String(vault.clone())));
        if function == "vaults:nine" {
            args.push((format!("p{n}"), pay.clone()));
        }
    }
    if function == "vaults:both" {
        args.push((
            "size".to_owned(),
            Value::Float64(f64::from(
                u32::try_from(bytes).map_err(|error| error.to_string())?,
            )),
        ));
    }
    let fields: Vec<(&str, Value)> = args
        .iter()
        .map(|(name, value)| (name.as_str(), value.clone()))
        .collect();
    let before = world.socket.pushes()?.len();
    let answered = match world.call(0, CallKind::Mutation, function, &object(&fields)) {
        Ok(_) => "returned".to_owned(),
        Err(refused) => refused,
    };
    world.settle()?;
    let pushed = world.socket.pushes()?;
    let (read, read_bytes) = pushed
        .iter()
        .skip(before)
        .filter(|push| push["sent"].as_u64().is_some_and(|sent| sent > 0))
        .map(|push| {
            (
                push["read"].as_u64().unwrap_or(0),
                push["bytes"].as_u64().unwrap_or(0),
            )
        })
        .max_by_key(|(_, bytes)| *bytes)
        .unwrap_or((0, 0));
    let written = world
        .socket
        .rows("vaults")?
        .iter()
        .filter(|row| named.iter().any(|vault| row["_id"] == vault.as_str()))
        .filter(|row| {
            row["pages"]
                .as_array()
                .is_some_and(|pages| !pages.is_empty())
        })
        .count();
    world.socket.close();
    Ok(Nine {
        written: written as u64,
        answered,
        read,
        bytes: read_bytes,
    })
}

/// What a call reading `gets` vaults of 950 KiB, then writing another's field through `function`
/// offline, came to: its answer, whether the deployment holds its write, whether the device sent
/// the record, whether the device's store held its write once it answered, the refusals its push
/// met, the wakes of the vault its push scheduled (`_settle:run` naming no term, its settle's links
/// apart), and the wake each log line it wrote of the vault names (fields/log.yaml, Settled).
struct Budget {
    answered: String,
    landed: bool,
    sent: bool,
    local: bool,
    refusals: Vec<String>,
    wakes: Vec<String>,
    named: Vec<String>,
}

impl Budget {
    fn ended(&self) -> serde_json::Value {
        serde_json::json!([
            self.answered,
            self.landed,
            self.sent,
            self.local,
            self.refusals,
            self.wakes,
            self.named
        ])
    }

    /// Whether it returned, the device sent it and holds its write, and the deployment landed it.
    fn whole(&self) -> bool {
        self.answered == "returned" && self.landed && self.sent && self.local
    }

    /// Whether its push scheduled one wake of the vault, which each line it logged names.
    fn woke(&self) -> bool {
        matches!(self.wakes.as_slice(), [wake]
            if !self.named.is_empty() && self.named.iter().all(|named| named == wake))
    }
}

/// The ids of the `_settle:run` wakes of `vault` the deployment's scheduler holds, and of each log
/// line of it, of placed and held fields alike, with the wake each names.
fn woken(
    world: &mut World,
    vault: &str,
) -> Result<(BTreeSet<String>, BTreeMap<String, String>), String> {
    let id = |doc: &serde_json::Value| doc["_id"].as_str().unwrap_or_default().to_owned();
    let wakes = world
        .socket
        .rows("_scheduled_functions")?
        .iter()
        .filter(|job| {
            job["name"]
                .as_str()
                .is_some_and(|name| name.ends_with("_settle:run"))
                && job["args"]["rowId"] == vault
                && job["args"].get("term").is_none()
        })
        .map(id)
        .collect();
    let mut lines = BTreeMap::new();
    for table in ["fieldLog", "chunkRows"] {
        for line in world.socket.rows(table)? {
            if line["rowId"] == vault {
                lines.insert(
                    id(&line),
                    line["wake"].as_str().unwrap_or("none").to_owned(),
                );
            }
        }
    }
    Ok((wakes, lines))
}

/// The write a [`budget`] call makes after its reads.
#[derive(Clone, Copy)]
enum Write {
    /// `vaults:heavy` writing `marks`, placed in no hold.
    Marks,
    /// `vaults:heavy` writing `pages`, held as chunks.
    Pages,
    /// `vaults:heavy` writing `marks` and `pages` in one patch.
    Both,
    /// `vaults:heavy` writing `pages` and `leaves`, both held as chunks, in one patch.
    Trees,
    /// `vaults:retry`, with the nested write it catches where `spoil`.
    Retry { spoil: bool },
    /// `vaults:second`, writing `pages` beside the plain `run` of the vault after its reads.
    Second,
    /// `vaults:born`, writing `pages` beside a row of [`GROWING`] it inserts and patches.
    Born,
    /// `vaults:later`, writing a flag's plain `run`, then the vault's `pages` and its `run` apart.
    Later,
    /// `vaults:retry` whose caught nested write is the vault's plain `run`.
    Plain,
}

impl Write {
    const fn function(self) -> &'static str {
        match self {
            Self::Marks | Self::Pages | Self::Both | Self::Trees => "vaults:heavy",
            Self::Retry { .. } | Self::Plain => "vaults:retry",
            Self::Second => "vaults:second",
            Self::Born => "vaults:born",
            Self::Later => "vaults:later",
        }
    }

    /// Whether `row` holds the second call's write: both fields where it wrote both.
    fn landed(self, row: &serde_json::Value) -> bool {
        let two = serde_json::json!(2);
        let marks = row["marks"].as_array().is_some_and(|marks| {
            marks
                .iter()
                .any(|mark| mark["sub"] == serde_json::json!([2]))
        });
        let tree = |name: &str| {
            row[name]
                .as_array()
                .is_some_and(|nodes| nodes.iter().any(|node| node["n"] == two))
        };
        let pages = tree("pages");
        match self {
            Self::Later => {
                pages
                    && row["run"]
                        .as_str()
                        .is_some_and(|run| run.starts_with("later2"))
            }
            Self::Both => marks && pages,
            Self::Trees => pages && tree("leaves"),
            _ => marks || pages,
        }
    }

    /// The arguments its function takes besides the reads, the vault and `n`.
    fn asked(self, flag: Option<&String>) -> Vec<(&'static str, Value)> {
        let size = |size: usize| Value::Float64(f64::from(u32::try_from(size).unwrap_or(u32::MAX)));
        let flag = flag.map(|flag| ("flag", Value::String(flag.clone())));
        match self {
            Self::Marks | Self::Pages | Self::Both | Self::Trees => {
                vec![("field", Value::String(self.name().to_owned()))]
            }
            Self::Retry { spoil } => flag
                .into_iter()
                .chain([("spoil", Value::Boolean(spoil))])
                .collect(),
            Self::Plain => flag
                .into_iter()
                .chain([
                    ("spoil", Value::Boolean(true)),
                    ("plain", Value::Boolean(true)),
                ])
                .collect(),
            Self::Second => Vec::new(),
            Self::Born => vec![("size", size(GROWING))],
            Self::Later => flag.into_iter().chain([("size", size(BYTES))]).collect(),
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Marks => "marks",
            Self::Pages => "pages",
            Self::Both => "both",
            Self::Trees => "trees",
            Self::Retry { spoil: true } => "spoiled",
            Self::Retry { spoil: false } => "retry",
            Self::Second => "second",
            Self::Born => "born",
            Self::Later => "later",
            Self::Plain => "plain",
        }
    }
}

/// `write` over `gets` vaults it reads, then a vault of `pad` grown by `grown` on the deployment
/// while the device is offline, and one whose field it writes again, a field an earlier call
/// wrote, so the write moves no field's presence.
fn budget(
    (pack, program, dir): (&str, &str, &Path),
    write: Write,
    (gets, pad, grown): (usize, usize, usize),
) -> Result<Budget, String> {
    let function = write.function();
    let (mut world, pay) = opened(
        pack,
        program,
        &dir.join(format!("{}-{gets}-{pad}-{grown}", write.name())),
    )?;
    let mut named = vaults(&mut world, &pay, (gets + 1, BYTES), "budget")?;
    let vault = named.pop().ok_or("the deployment holds no vault")?;
    let after = vaults(&mut world, &pay, (1, pad), "padding")?;
    let flag = vaults(&mut world, &pay, (1, 0), "flag")?;
    let ids = |ids: &[String]| Value::Array(ids.iter().cloned().map(Value::String).collect());
    let call = |reads: &[String], after: &[String], n: f64| {
        let mut fields = vec![
            ("reads", ids(reads)),
            ("after", ids(after)),
            ("vault", Value::String(vault.clone())),
            ("n", Value::Float64(n)),
        ];
        fields.extend(write.asked(flag.first()));
        object(&fields)
    };
    world.call(0, CallKind::Mutation, function, &call(&[], &[], 1.0))?;
    world.settle()?;
    let before = world.socket.pushes()?.len();
    let (stood, logged) = woken(&mut world, &vault)?;
    world.network(0, false)?;
    if grown > 0 {
        world.socket.write(
            "raw:vault",
            &serde_json::json!({ "id": after.first(), "bytes": grown }),
        )?;
    }
    let answered = match world.call(0, CallKind::Mutation, function, &call(&named, &after, 2.0)) {
        Ok(_) => "returned".to_owned(),
        Err(refused) => refused,
    };
    let mut asked = vec![
        ("vault", Value::String(vault.clone())),
        ("n", Value::Float64(2.0)),
    ];
    if matches!(write, Write::Later) {
        asked.push(("run", Value::String("later2".to_owned())));
    }
    let local =
        world.call(0, CallKind::Query, "vaults:holds", &object(&asked))? == Value::Boolean(true);
    world.socket.hold()?;
    world.network(0, true)?;
    world.settle()?;
    let (scheduled, lines) = woken(&mut world, &vault)?;
    world.socket.release()?;
    world.settle()?;
    let landed = world
        .socket
        .rows("vaults")?
        .iter()
        .filter(|row| row["_id"] == vault.as_str())
        .any(|row| write.landed(row));
    let pushes = world.socket.pushes()?;
    let sent = pushes
        .iter()
        .skip(before)
        .any(|push| push["sent"].as_u64().is_some_and(|sent| sent > 0));
    let refusals = pushes
        .iter()
        .skip(before)
        .filter_map(|push| push["refusals"].as_array())
        .flatten()
        .filter_map(|refusal| refusal.as_str().map(str::to_owned))
        .collect();
    world.socket.close();
    Ok(Budget {
        answered,
        landed,
        sent,
        local,
        refusals,
        wakes: scheduled.difference(&stood).cloned().collect(),
        named: lines
            .into_iter()
            .filter(|(id, _)| !logged.contains_key(id))
            .map(|(_, wake)| wake)
            .collect(),
    })
}

/// The secret's `n` the deployment holds once the call settled, the call's answer, and the
/// mutations the deployment refused, each by its code, then those it applied.
fn measured(pack: &str, program: &str, dir: &Path) -> Result<(i64, String, Vec<String>), String> {
    let (mut world, pay) = opened(pack, program, &dir.join("padded"))?;
    let run = format!("{RUN}{}", "r".repeat(BYTES));
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(run)), ("pay", pay.clone())]),
    )?;
    world.settle()?;
    let vault = world
        .socket
        .rows("vaults")?
        .iter()
        .find(|row| row["run"].as_str().is_some_and(|run| run.starts_with(RUN)))
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the deployment holds no vault")?;
    let secret = world
        .socket
        .rows("secrets")?
        .iter()
        .find(|row| row["vault"] == vault.as_str())
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or("the deployment holds no secret")?;
    let answered = match world.call(
        0,
        CallKind::Mutation,
        "vaults:padded",
        &object(&[
            ("secret", Value::String(secret.clone())),
            ("vault", Value::String(vault)),
            ("pay", pay),
            ("pad", Value::String("p".repeat(PAD))),
        ]),
    ) {
        Ok(_) => "returned".to_owned(),
        Err(refused) => refused,
    };
    world.settle()?;
    let n = world
        .socket
        .rows("secrets")?
        .iter()
        .find(|row| row["_id"] == secret.as_str())
        .and_then(|row| row["n"].as_i64())
        .unwrap_or(-1);
    let mut ended: Vec<String> = world
        .socket
        .refused()?
        .iter()
        .map(|each| format!("{} {}", each["path"], each["code"]))
        .collect();
    ended.extend(
        world
            .socket
            .applied()?
            .iter()
            .map(|each| format!("applied {}", each["path"])),
    );
    world.socket.close();
    Ok((n, answered, ended))
}

/// `vaults:heavy` and `vaults:retry` after reads of [`GETS`] vaults and one of [`WITHIN`], then of
/// [`WITHIN`] and [`PAST`], and of [`GROWING`] grown by [`GROWN`] on the deployment, each gated:
/// whether each `vaults:heavy` of `marks` landed and the device held it, whether `vaults:retry`
/// kept its caught write's read counted (after one fewer read, of [`WITHIN`] and [`SHORT`]), and
/// whether the deployment
/// refused each call its grown reads brought past the read limit.
fn edges(at: (&str, &str, &Path)) -> [bool; 7] {
    edged(at).unwrap_or_else(|error| {
        eprintln!("audiences: {error}");
        [false; 7]
    })
}

/// One gate of [`edged`]: its calls that came to what it names, against `bound`.
fn gated(at: (&str, u64, u64)) -> bool {
    counted("calls", at)
}

/// One gate of `unit`: what it names came to `count`, against `bound`.
fn counted(unit: &str, (name, count, bound): (&str, u64, u64)) -> bool {
    bench_trace::exact("", name, unit, count, bound)
}

fn edged(at: (&str, &str, &Path)) -> Result<[bool; 7], String> {
    let rooms = [WITHIN, WITHIN + PAST];
    let heavy = [Write::Marks, Write::Pages, Write::Both, Write::Trees]
        .into_iter()
        .flat_map(|write| rooms.iter().map(move |&pad| (write, pad)))
        .map(|(write, pad)| budget(at, write, (GETS, pad, 0)))
        .collect::<Result<Vec<Budget>, String>>()?;
    let retried = [WITHIN, SHORT]
        .iter()
        .map(|&pad| {
            Ok((
                budget(at, Write::Retry { spoil: true }, (GETS - 1, pad, 0))?,
                budget(at, Write::Retry { spoil: false }, (GETS - 1, pad, 0))?,
            ))
        })
        .collect::<Result<Vec<(Budget, Budget)>, String>>()?;
    let plain = budget(at, Write::Plain, (GETS - 1, SHORT, 0))?;
    let later = u64::from(budget(at, Write::Later, (GETS, WITHIN, 0))?.whole());
    let grown = [budget(
        at,
        Write::Retry { spoil: false },
        (GETS, GROWING, GROWN),
    )?];
    let carried = [(Write::Second, GROWING), (Write::Born, WITHIN)]
        .into_iter()
        .map(|(write, pad)| {
            Ok((
                budget(at, write, (GETS, pad, 0))?,
                budget(at, write, (GETS, pad, GROWN))?,
            ))
        })
        .collect::<Result<Vec<(Budget, Budget)>, String>>()?;
    let ended = Budget::ended;
    println!(
        "audiences edges {}",
        serde_json::json!({
            "heavy": heavy.iter().map(ended).collect::<Vec<_>>(),
            "retried": retried.iter().map(|(spoiled, plain)| (ended(spoiled), ended(plain))).collect::<Vec<_>>(),
            "grown": grown.iter().map(ended).collect::<Vec<_>>(),
            "carried": carried.iter().map(|(within, past)| (ended(within), ended(past))).collect::<Vec<_>>(),
        })
    );
    let held = heavy.iter().filter(|call| call.whole()).count() as u64;
    let woke = heavy.iter().filter(|call| call.woke()).count() as u64;
    let kept = u64::from(retried.first().is_some_and(|(spoiled, plain)| {
        spoiled.landed && spoiled.local && plain.landed && plain.local
    })) + u64::from(retried.get(1).is_some_and(|(spoiled, plain)| {
        !spoiled.sent
            && spoiled.answered.contains("EMBEDDED_INADMISSIBLE")
            && plain.landed
            && plain.local
    })) + u64::from(!plain.sent && plain.answered.contains("EMBEDDED_INADMISSIBLE"));
    let refusing = |call: &Budget| {
        call.answered == "returned" && !call.landed && call.refusals == ["limitExceeded"]
    };
    let refused = grown.iter().filter(|call| refusing(call)).count() as u64;
    let written = |write: usize| {
        carried.get(write).map_or(0, |(within, past)| {
            u64::from(within.answered == "returned" && within.landed && within.local)
                + u64::from(refusing(past))
        })
    };
    Ok([
        (
            "calls writing only collaborative fields of one row, placed in no hold, held as chunks, both in one patch or two held in one patch, after reads of 16 vaults of 950 KiB, leaving the read limit more and less than its row, that the device holds and the deployment lands",
            held,
            8,
        ),
        (
            "calls writing only collaborative fields of one row whose push schedules one wake of the row, which each log line it writes of the row, placed or held, names",
            woke,
            8,
        ),
        (
            "calls of a mixed record writing a row's held field, then its plain run in a second patch, after reads leaving the read limit room for one read of the row, that the device holds and the deployment lands whole",
            later,
            1,
        ),
        (
            "calls retrying a nested write they caught after reads of 15 vaults of 950 KiB, whose caught write's read stays counted as plain Convex counts it, landing where two reads of their row fit and refused on the device where one does, a caught plain write's too",
            kept,
            3,
        ),
        (
            "calls whose reads grew on the deployment past what the read limit leaves the row they write, that the deployment refuses typed as plain Convex refuses them",
            refused,
            1,
        ),
        (
            "calls whose push writes a second vault's plain run after its handler, landing where one read of that vault fits and refused typed where the deployment grew a read past it, as plain Convex reads it once",
            written(0),
            2,
        ),
        (
            "calls whose push writes a row its handler inserted and patched after its handler, landing where one read of that row fits and refused typed where the deployment grew a read past it, as plain Convex reads it once",
            written(1),
            2,
        ),
    ]
    .map(gated))
}

/// What `vaults:serial` leaves in a row it wrote: a read of a row patched before that patch was
/// awaited, as the run's first operation and beside an owed write; a patch and a replace whose
/// value changed before they were awaited; a patch whose getter is read once; and an indexed read of a row inserted before that
/// insert was awaited, each as the deployment's row records it, gated (docs/spec/mutations/nested.yaml,
/// Serial).
fn serial((pack, program, dir): (&str, &str, &Path)) -> bool {
    let read = |kind: &str, row: usize| -> Result<String, String> {
        let (mut world, pay) = opened(pack, program, &dir.join(format!("serial-{kind}")))?;
        let named = vaults(&mut world, &pay, (2, 0), "serial")?;
        let (Some(vault), Some(other)) = (named.first(), named.get(1)) else {
            return Err("the deployment holds no two vaults".to_owned());
        };
        world.call(
            0,
            CallKind::Mutation,
            "vaults:serial",
            &object(&[
                ("vault", Value::String(vault.clone())),
                ("other", Value::String(other.clone())),
                ("n", Value::Float64(2.0)),
                ("kind", Value::String(kind.to_owned())),
            ]),
        )?;
        world.settle()?;
        let id = if row == 0 { vault } else { other };
        let run = world
            .socket
            .rows("vaults")?
            .iter()
            .find(|held| held["_id"] == id.as_str())
            .and_then(|held| held["run"].as_str().map(str::to_owned))
            .unwrap_or_default();
        world.socket.close();
        Ok(run)
    };
    let cases = [
        ("first", 0, "seen:other2"),
        ("owed", 0, "seen:other2"),
        ("patched", 1, "owned2"),
        ("replaced", 1, "owned2"),
        ("inserted", 0, "seen:fresh2"),
        ("getter", 0, "pages:2"),
    ];
    let seen = cases.map(|(kind, row, _)| {
        read(kind, row).unwrap_or_else(|error| {
            eprintln!("audiences: {error}");
            String::new()
        })
    });
    println!("audiences serial {}", seen.join(" "));
    counted(
        "calls",
        (
            "calls whose write or read before an earlier write was awaited answers as called: a read of the patched row as the run's first operation and beside an owed write, a patch and a replace keeping the value they were handed, a getter read once, an indexed read of the inserted row",
            cases
                .iter()
                .zip(&seen)
                .filter(|((_, _, want), seen)| want == seen)
                .count() as u64,
            cases.len() as u64,
        ),
    )
}

/// What a row the deployment's run inserted and patched answers of its `_creationTime` to two
/// gets at once and a query (`vaults:stamps`), gated (docs/spec/fields/log.yaml, Inserted).
fn stamped((pack, program, dir): (&str, &str, &Path)) -> bool {
    let stamps = opened(pack, program, &dir.join("stamped"))
        .and_then(|(mut world, _)| {
            let stamps = world
                .socket
                .write("vaults:stamps", &serde_json::json!({ "run": "stamped" }));
            world.socket.close();
            stamps
        })
        .unwrap_or_else(|error| {
            eprintln!("audiences: {error}");
            serde_json::Value::Null
        });
    println!("audiences stamped {stamps}");
    let stamped = stamps.as_array().is_some_and(|each| {
        each.len() == 3
            && each
                .iter()
                .all(|stamp| stamp.as_f64().is_some_and(|at| at > 0.0))
            && each.windows(2).all(|pair| pair.first() == pair.get(1))
    });
    let count = u64::from(stamped);
    println!(
        "{}",
        gate(
            "",
            "reads of a row the call inserted and patched, two at once and a query, that answer the creation time Convex stamped",
            "calls",
            (1, 1),
            (count, count),
            "= 1",
            stamped
        )
    );
    stamped
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale audiences <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || {
            std::env::temp_dir()
                .join("device-harness")
                .join("audiences")
        },
        PathBuf::from,
    );
    let at = (pack.as_str(), program.as_str(), dir.as_path());
    let padded = measured(pack, program, &dir);
    let small = nine(at, "vaults:nine", BYTES / 10);
    let large = nine(at, "vaults:nine", BYTES);
    let both = nine(at, "vaults:both", BYTES);
    let edged = edges(at);
    let stamped = stamped(at);
    let serial = serial(at);
    let moved = moves(at);
    let limited = limits(at, &PADS, "limited", LIMITED);
    let unioned = limits(at, &UNIONS, "unioned", UNIONED) & owned(at);
    let read = read_limits(at);
    let [caught, queried] = catches(at);
    let forged = super::forged::forgeries(at) & super::bound::bindings(at);
    let referenced = references(at).into_iter().chain(lines(at));
    std::fs::remove_dir_all(&dir).ok();
    let ((n, answered, ended), small, large, both) = match (padded, small, large, both) {
        (Ok(padded), Ok(small), Ok(large), Ok(both)) => (padded, small, large, both),
        (Err(error), ..) | (_, Err(error), ..) | (_, _, Err(error), _) | (.., Err(error)) => {
            eprintln!("audiences: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "audiences {}",
        serde_json::json!({
            "n": n,
            "answered": answered,
            "ended": ended,
            "nine": [small.written, small.answered, small.read, small.bytes],
            "large": [large.written, large.answered, large.read, large.bytes],
            "both": [both.written, both.answered, both.read, both.bytes],
        })
    );
    let landed = u64::from(answered == "returned" && n == 1);
    let reads = |nine: &Nine, bytes: usize| nine.bytes / (NINE * bytes) as u64;
    let kib = (BYTES / 10 / 1024) as u64;
    let mut passes = [
        (
            "calls near the argument limit naming an audience row past its room that landed",
            "calls",
            landed,
        ),
        (
            "vaults of nine 950 KiB a call names as audiences and writes that it wrote",
            "vaults",
            large.written,
        ),
        (
            "vaults of nine 950 KiB a call writes plain and collaborative fields of that it wrote",
            "vaults",
            both.written,
        ),
        (
            "reads of each vault the call writing plain and collaborative fields of nine reads, by the bytes its push reads over theirs, rounded, as plain Convex's patch reads it once",
            "reads",
            (both.bytes + (NINE * BYTES / 2) as u64) / (NINE * BYTES) as u64,
        ),
    ]
    .map(|(name, unit, count)| {
        counted(unit, (name, count, if unit == "vaults" { NINE as u64 } else { 1 }))
    })
    .to_vec();
    passes.extend(edged.into_iter().chain(referenced));
    passes.extend([
        stamped, serial, moved, limited, unioned, read, caught, queried, forged,
    ]);
    passes.push(one(
        "",
        "reads of each vault the nine-vault call writes, by the bytes its push reads over theirs",
        "reads",
        kib,
        reads(&small, BYTES / 10),
        reads(&large, BYTES),
    ));
    passes.push(flat(
        "",
        "documents the nine-vault call's push reads as its vaults grow",
        "documents",
        kib,
        small.read,
        large.read,
    ));
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `member` joins `vault` by Alice's invite, seating herself (`vaults:seat`) once her device holds
/// the vault (`vaults:named`, as `borne.rs` holds one, `watch` its watch), Alice confirming her fingerprint, as
/// `spaced.rs` joins Bob to a space.
pub(super) fn joined(
    world: &mut World,
    member: usize,
    (vault, watch): (&str, u32),
) -> Result<(), String> {
    let invited = world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", Value::String(vault.to_owned())),
            ("url", Value::String(super::URL.to_owned())),
        ]),
    )?;
    if invited.get("token").and_then(Value::as_str).is_none() {
        return Err("the invite answered no token".to_owned());
    }
    let text = world
        .peers
        .first()
        .and_then(|alice| alice.shares.last())
        .and_then(|link| link.split_once('#'))
        .map(|(_, text)| text.to_owned())
        .ok_or("no invite link")?;
    world.call(
        member,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(text))]),
    )?;
    let peer = world.peers.get_mut(member).ok_or("no such device")?;
    let provider = peer.provider;
    peer.driven.drive(vec![binding::CoreInput::Watch {
        watch,
        provider,
        request: super::request(
            CallKind::Query,
            "vaults:named",
            &object(&[("vault", Value::String(vault.to_owned()))]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    world.call(
        member,
        CallKind::Mutation,
        "vaults:seat",
        &object(&[
            ("vault", Value::String(vault.to_owned())),
            ("seats", Value::Float64(1.0)),
            ("count", Value::Float64(0.0)),
        ]),
    )?;
    let state = world.call(
        member,
        CallKind::Query,
        "_embedded/keys:state",
        &object(&[]),
    )?;
    let fingerprint = state
        .get("fingerprint")
        .and_then(Value::as_str)
        .ok_or("the member's keys show no fingerprint")?
        .to_owned();
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(fingerprint))]),
    )?;
    world.settle()
}

/// Two memos Alice moves from vault A to vault B offline, one by `vaults:move` and one by a nested
/// call of it (`vaults:moveNested`), once Bob holds B and Carol A: what each member's device lists
/// once she returns (docs/spec/sync/peers.yaml, Departed; docs/spec/fields/sealed.yaml, Served).
/// Each check that did not hold, named: Carol's list of A after the second move apart.
fn moved((pack, program, dir): (&str, &str, &Path)) -> Result<Moved, String> {
    let (mut world, pay) = opened(pack, program, &dir.join("moved"))?;
    for (user, session) in [("bob", 2), ("carol", 3)] {
        let mut peer = super::Peer::new(
            user,
            session,
            super::Driven::apart(pack, &dir.join(format!("moved-{user}")))?,
        );
        peer.token = super::token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    let vaults = vaults(&mut world, &pay, (2, 1), "moved")?;
    let (Some(a), Some(b)) = (vaults.first().cloned(), vaults.get(1).cloned()) else {
        return Err("fewer than two vaults".to_owned());
    };
    joined(&mut world, 1, (&b, 1))?;
    joined(&mut world, 2, (&a, 1))?;
    let mut memos = Vec::new();
    for n in 0..2 {
        match world.loaded(
            0,
            CallKind::Mutation,
            "vaults:memo",
            &object(&[
                ("vault", Value::String(a.clone())),
                ("n", Value::Float64(f64::from(n))),
                ("text", Value::String("memo".to_owned())),
            ]),
        )? {
            Some(Value::String(memo)) => memos.push(memo),
            other => return Err(format!("vaults:memo answered {other:?}")),
        }
    }
    world.settle()?;
    world.network(0, false)?;
    for (memo, name) in memos.iter().zip(["vaults:move", "vaults:moveNested"]) {
        world.loaded(
            0,
            CallKind::Mutation,
            name,
            &object(&[
                ("memo", Value::String(memo.clone())),
                ("vault", Value::String(b.clone())),
            ]),
        )?;
    }
    world.network(0, true)?;
    world.settle()?;
    let mut wrong = Vec::new();
    let mut stale = Vec::new();
    for ((memo, how), second) in memos
        .iter()
        .zip(["moved", "moved by a nested call"])
        .zip([false, true])
    {
        for (who, at, vault, wanted) in [
            ("alice lists", 0, &b, true),
            ("bob lists", 1, &b, true),
            ("carol lists", 2, &a, false),
        ] {
            let shown = listed(&mut world, at, (vault, memo));
            if !matches!(shown, Ok(Some(shown)) if shown == wanted) {
                let place = if wanted { "in B" } else { "in A" };
                let checks = if second && !wanted && matches!(shown, Ok(Some(true))) {
                    &mut stale
                } else {
                    &mut wrong
                };
                checks.push(format!("{who} the memo {how} {place}: {shown:?}"));
            }
        }
    }
    let refused = refusal(&mut world, 2, &b)?;
    if refused.as_deref() != Some("NOT_A_MEMBER") {
        wrong.push(format!(
            "carol's list of B, a vault she is not in, refuses: {refused:?}"
        ));
    }
    Ok((wrong, stale))
}

/// [`moved`]'s failed checks: the rest, and Carol's list of A after the second move.
type Moved = (Vec<String>, Vec<String>);

/// Whether `vault`'s memos as device `at` lists them (`vaults:memos`) hold `memo`, none while the
/// list loads, `Err` naming a refusal.
pub(super) fn listed(
    world: &mut World,
    at: usize,
    (vault, memo): (&str, &str),
) -> Result<Option<bool>, String> {
    Ok(world
        .loaded(
            at,
            CallKind::Query,
            "vaults:memos",
            &object(&[("vault", Value::String(vault.to_owned()))]),
        )?
        .map(|memos| match memos {
            Value::Array(memos) => memos
                .iter()
                .any(|row| matches!(row.get("_id"), Some(Value::String(id)) if id == memo)),
            _ => false,
        }))
}

/// The code of the `ConvexError` device `at`'s list of `vault`'s memos delivers, none while it
/// loads or once it answers.
fn refusal(world: &mut World, at: usize, vault: &str) -> Result<Option<String>, String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let call = peer.driven.next_call();
    let stand = binding::Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![binding::CoreInput::Call {
        call,
        request: binding::CallRequest {
            stand,
            ..super::request(
                CallKind::Query,
                "vaults:memos",
                &object(&[("vault", Value::String(vault.to_owned()))]),
            )
        },
    }])?;
    world.settle()?;
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    Ok(match peer.driven.settled(call) {
        Some(binding::CoreAnswer::Threw { failure } | binding::CoreAnswer::Failed { failure }) => {
            failure
                .data
                .as_ref()
                .and_then(|data| data.get("code"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        }
        _ => None,
    })
}

/// Whether Alice's moved memo lists where its vault's members are and refuses a non-member.
fn moves(at: (&str, &str, &Path)) -> bool {
    match moved(at) {
        Ok((wrong, stale)) => {
            for wrong in wrong.iter().chain(&stale) {
                eprintln!("moved: {wrong}");
            }
            let count = |checks: &[String]| u64::try_from(checks.len()).unwrap_or(u64::MAX);
            bench_trace::exact(
                "",
                "a memo moved between vaults, directly or by a nested call, lists to the vault it entered, not the one it left, and refuses a non-member",
                "checks",
                count(&wrong),
                0,
            ) & bench_trace::exact(
                "",
                "a second memo moved offline between the same vaults leaves the list of the vault it left on that vault's member's device",
                "checks",
                count(&stale),
                0,
            )
        }
        Err(error) => {
            eprintln!("moved: {error}");
            false
        }
    }
}

/// A pad beside a memo's references, and whether the device writes it: the references the memo
/// names (vault B, then the vaults `also` adds), vault B again under `keyed`, which both arms of
/// its union name, and a vault's 43-character lineage as `label`'s plain string, which no store
/// translates. Plain Convex (convex-local-backend precompiled-2026-12-17) writes a pad of 1,048,405
/// characters beside one reference and refuses 1,048,406, 1,048,262 and 1,048,263 beside five,
/// 1,048,357 and 1,048,358 with `keyed`, 1,048,354 and 1,048,355 with `label`; the row the
/// deployment stores also holds the memo's lineage and its pairs, 114 bytes beside one vault and 32
/// for each other, of which five references name three, for `also` starts at vault B (docs/spec/fields/lineage.yaml, Counted).
struct Pad {
    references: usize,
    beside: Beside,
    length: u32,
    fate: Fate,
}

/// What becomes of a pad the device's call writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    /// The device writes it and the deployment's row holds it.
    Lands,
    /// The device writes it, and the deployment's replay refuses it `limitExceeded` past the units
    /// and room its placement stores, which the device does not count: the call is kept as a
    /// `rejected` revision, its client logs the refusal, and the device's row is the deployment's
    /// again (docs/spec/fields/lineage.yaml, Counted).
    Kept,
    /// The device refuses it.
    Refused,
    /// The device writes it, and it lands or is kept, as [`stripped`] searches for which; its other
    /// facts agree with the one it came to.
    Searched,
}

/// What a memo's pad stands beside besides its references.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Beside {
    Nothing,
    Keyed,
    Label,
    /// The memo's vault is one the deployment made, its own lineage.
    Own,
    /// [`Beside::Own`], the move at the limit her first seal in that vault (docs/spec/sync/keys.yaml,
    /// Ordered).
    First,
}

const fn pad(references: usize, length: u32, written: bool) -> Pad {
    Pad {
        references,
        beside: Beside::Nothing,
        length,
        fate: if written { Fate::Lands } else { Fate::Refused },
    }
}

const PADS: [Pad; 4] = [
    pad(1, 1_048_291, true),
    pad(1, 1_048_292, false),
    pad(5, 1_048_052, true),
    pad(5, 1_048_053, false),
];

/// The watch of the first vault [`rooted`] opens, each later one the next id.
const ROOTED: u32 = 6;

/// The largest pad the device writes beside a memo moved into a vault that is its own lineage, 43
/// bytes as one a device made, by its own count (docs/spec/fields/lineage.yaml, Counted).
const LIMIT: u32 = 1_048_291;

/// A bench bound, not a spec number: the widest strip the deployment's placement may store past
/// the device's count, so a pad this far below [`LIMIT`] lands.
const MARGIN: u32 = 4_096;

const UNIONS: [Pad; 4] = [
    Pad {
        beside: Beside::Keyed,
        ..pad(1, 1_048_243, true)
    },
    Pad {
        beside: Beside::Keyed,
        ..pad(1, 1_048_244, false)
    },
    Pad {
        beside: Beside::Label,
        ..pad(1, 1_048_240, true)
    },
    Pad {
        beside: Beside::Label,
        ..pad(1, 1_048_241, false)
    },
];

/// A vault the deployment inserted, so its hosted id is its lineage, whose root Alice's device
/// carries with her own seat once it holds the vault (docs/spec/sync/keys.yaml, Borne), and, where
/// `sealed`, a memo she seals there, so her sender stands in its keyring before she moves one in.
fn rooted(world: &mut World, sealed: bool, watch: u32) -> Result<String, String> {
    let vault = world
        .socket
        .write("vaults:open", &serde_json::json!({ "run": "own" }))?;
    let vault = vault
        .as_str()
        .ok_or("vaults:open answered no id")?
        .to_owned();
    let alice = world.peers.first_mut().ok_or("no such device")?;
    let provider = alice.provider;
    alice.driven.drive(vec![binding::CoreInput::Watch {
        watch,
        provider,
        request: super::request(
            CallKind::Query,
            "vaults:named",
            &object(&[("vault", Value::String(vault.clone()))]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:seat",
        &object(&[
            ("vault", Value::String(vault.clone())),
            ("seats", Value::Float64(1.0)),
            ("count", Value::Float64(0.0)),
        ]),
    )?;
    world.settle()?;
    if sealed {
        world.call(
            0,
            CallKind::Mutation,
            "vaults:memo",
            &object(&[
                ("vault", Value::String(vault.clone())),
                ("n", Value::Float64(9.0)),
                ("text", Value::String("memo".to_owned())),
            ]),
        )?;
        world.settle()?;
    }
    Ok(vault)
}

/// Each of `pads` Alice's device decides other than the deployment's own count does, named: a memo of vault A
/// she moves offline into vault B beside its pad.
fn limited(at: (&str, &str, &Path), pads: &[Pad]) -> Result<Vec<String>, String> {
    let mut limited = Limited::open(at, pads.first().map_or(Beside::Nothing, |pad| pad.beside))?;
    let mut wrong = Vec::new();
    for pad in pads {
        wrong.extend(limited.decide(pad)?.0);
    }
    Ok(wrong)
}

/// The world Alice's device decides [`Pad`]s in: vaults A and B and the vaults `also` adds, and for
/// [`Beside::Own`] a vault that is its own lineage where a memo of hers sealed her sender first.
struct Limited {
    world: World,
    vaults: Vec<String>,
    own: String,
    memos: u32,
    /// The vaults of their own opened for [`Beside::First`] moves, each watched under its own id.
    rooted: u32,
}

impl Limited {
    fn open((pack, program, dir): (&str, &str, &Path), beside: Beside) -> Result<Self, String> {
        let (mut world, pay) = opened(pack, program, dir)?;
        let vaults = vaults(&mut world, &pay, (5, 1), "limited")?;
        if vaults.len() < 2 {
            return Err("fewer than two vaults".to_owned());
        }
        let own = if beside == Beside::Own {
            rooted(&mut world, true, ROOTED)?
        } else {
            String::new()
        };
        Ok(Self {
            world,
            vaults,
            own,
            memos: 0,
            rooted: 0,
        })
    }

    /// A memo of vault A moved offline into the vault `pad` names beside its pad: where that
    /// differs from its fate, and whether the deployment's row holds the pad. A [`Beside::First`]
    /// move is her first seal in a vault of its own.
    fn decide(&mut self, pad: &Pad) -> Result<(Vec<String>, bool), String> {
        let into = match pad.beside {
            Beside::Own => self.own.clone(),
            Beside::First => {
                self.rooted += 1;
                rooted(&mut self.world, false, ROOTED + self.rooted)?
            }
            _ => self.vaults.get(1).cloned().unwrap_or_default(),
        };
        let memo = self.memo()?;
        let world = &mut self.world;
        if pad.beside == Beside::Own {
            let moved = object(&[
                ("memo", Value::String(memo.clone())),
                ("vault", Value::String(into.clone())),
                ("length", Value::Float64(0.0)),
            ]);
            world.loaded(0, CallKind::Mutation, "vaults:memoPadded", &moved)?;
            world.settle()?;
        }
        world.network(0, false)?;
        let heard = world.peer(0)?.rejections.len();
        let moved = matches!(pad.beside, Beside::Own | Beside::First);
        let mutation = if moved {
            "vaults:memoMoved"
        } else {
            "vaults:memoPadded"
        };
        let args = object(&self.args(&memo, &into, pad));
        let world = &mut self.world;
        let answered = world
            .loaded(0, CallKind::Mutation, mutation, &args)
            .map(|answer| match answer {
                Some(Value::String(text)) => text,
                other => format!("{other:?}"),
            });
        let patched = matches!(&answered, Ok(text) if text == "patched");
        let refused = match &answered {
            Ok(text) | Err(text) => text.contains("Value is too large"),
        };
        let written = pad.fate != Fate::Refused;
        let mut wrong = Vec::new();
        if (written && !patched) || (!written && !refused) {
            wrong.push(format!(
                "a pad of {} with {} reference(s) beside {:?}, which the device's count {}: {answered:?}",
                pad.length,
                pad.references,
                pad.beside,
                if written { "writes" } else { "refuses" }
            ));
        }
        world.network(0, true)?;
        world.settle()?;
        if !(written && moved) {
            return Ok((wrong, false));
        }
        let (ended, landed) = ended(world, &memo, pad, heard)?;
        wrong.extend(ended);
        Ok((wrong, landed))
    }

    /// A fresh memo of vault A, settled.
    fn memo(&mut self) -> Result<String, String> {
        let a = self.vaults.first().cloned().unwrap_or_default();
        let n = self.memos;
        self.memos += 1;
        let memo = match self.world.loaded(
            0,
            CallKind::Mutation,
            "vaults:memo",
            &object(&[
                ("vault", Value::String(a)),
                ("n", Value::Float64(f64::from(n))),
                ("text", Value::String("memo".to_owned())),
            ]),
        )? {
            Some(Value::String(memo)) => memo,
            other => return Err(format!("vaults:memo answered {other:?}")),
        };
        self.world.settle()?;
        Ok(memo)
    }

    /// The arguments that move `memo` into `into` beside `pad`.
    fn args(&self, memo: &str, into: &str, pad: &Pad) -> Vec<(&'static str, Value)> {
        let also: Vec<Value> = self
            .vaults
            .iter()
            .skip(1)
            .take(pad.references - 1)
            .cloned()
            .map(Value::String)
            .collect();
        let mut args = vec![
            ("memo", Value::String(memo.to_owned())),
            ("vault", Value::String(into.to_owned())),
            ("length", Value::Float64(f64::from(pad.length))),
        ];
        if !also.is_empty() {
            args.push(("also", Value::Array(also)));
        }
        if pad.beside == Beside::Keyed {
            args.push((
                "keyed",
                object(&[("vault", Value::String(into.to_owned()))]),
            ));
        }
        if pad.beside == Beside::Label {
            let lineage = value::Minted {
                table: "vaults",
                bits: [0; 16],
            };
            args.push(("label", Value::String(lineage.text())));
        }
        args
    }
}

/// The strip a move `beside` a vault that is its own lineage leaves, between the last pad the
/// deployment lands and [`LIMIT`], found by bisection from [`MARGIN`] below it: where any pad's end
/// differs from its fate, and the strip's width. A pad [`MARGIN`] below lands, one in the strip's
/// middle and [`LIMIT`] itself are kept, and one past [`LIMIT`] is refused on the device; the
/// width is the placement encoding's and is reported, never gated (docs/spec/fields/lineage.yaml,
/// Counted), and is measured only where both bounds the bisection starts from hold.
fn stripped(at: (&str, &str, &Path), beside: Beside) -> Result<(Vec<String>, Option<u32>), String> {
    let mut limited = Limited::open(at, beside)?;
    let mut wrong = Vec::new();
    let mut decide = |length: u32, fate: Fate| -> Result<bool, String> {
        let (ended, landed) = limited.decide(&Pad {
            references: 1,
            beside,
            length,
            fate,
        })?;
        wrong.extend(ended);
        Ok(landed)
    };
    let (mut lands, mut kept) = (LIMIT - MARGIN, LIMIT);
    let outside = decide(lands, Fate::Lands)?;
    let inside = !decide(kept, Fate::Kept)?;
    decide(LIMIT + 1, Fate::Refused)?;
    if outside && inside {
        while kept - lands > 1 {
            let mid = lands + (kept - lands) / 2;
            if decide(mid, Fate::Searched)? {
                lands = mid;
            } else {
                kept = mid;
            }
        }
        decide(kept + (LIMIT - kept) / 2, Fate::Kept)?;
        return Ok((wrong, Some(LIMIT - lands)));
    }
    Ok((wrong, None))
}

/// [`stripped`] `beside`, gated, its width printed.
fn strips(at: (&str, &str, &Path), beside: Beside, name: &str, gate: &str) -> bool {
    match stripped((at.0, at.1, &at.2.join(name)), beside) {
        Ok((wrong, width)) => {
            match width {
                Some(width) => println!("audiences strip {name} {width}"),
                None => println!("audiences strip {name} unmeasured"),
            }
            for wrong in &wrong {
                eprintln!("{name}: {wrong}");
            }
            bench_trace::exact(
                "",
                gate,
                "checks",
                u64::try_from(wrong.len()).unwrap_or(u64::MAX),
                0,
            )
        }
        Err(error) => {
            eprintln!("{name}: {error}");
            false
        }
    }
}

/// What a pad the device wrote came to, where it differs from its [`Fate`]: whether the
/// deployment's row holds it, the call's `rejected` revision, the refusal its client logs since
/// `heard`, and whether the device's row is the deployment's.
fn ended(
    world: &mut World,
    memo: &str,
    pad: &Pad,
    heard: usize,
) -> Result<(Vec<String>, bool), String> {
    let rows = world.socket.rows("memos")?;
    let row = rows
        .iter()
        .find(|row| row["embedded"]["lineage"].as_str() == Some(memo))
        .ok_or("the deployment holds no memo")?;
    let stored = row["pad"].as_str().map(str::len);
    let memo = object(&[("memo", Value::String(memo.to_owned()))]);
    let revisions = world.loaded(0, CallKind::Query, "vaults:memoRevisions", &memo);
    let shown = world.loaded(0, CallKind::Query, "vaults:memoGet", &memo)?;
    let shown = shown
        .as_ref()
        .map(|row| row.get("pad").and_then(Value::as_str).map(str::len));
    let logged = world
        .peer(0)?
        .rejections
        .get(heard..)
        .unwrap_or_default()
        .iter()
        .any(|line| line == "vaults:memoMoved EMBEDDED_INADMISSIBLE limitExceeded");
    let landed = stored == Some(pad.length as usize);
    let kept = match pad.fate {
        Fate::Searched => !landed,
        fate => fate == Fate::Kept,
    };
    let mut wrong = Vec::new();
    let mut check = |holds: bool, what: &str| {
        if !holds {
            wrong.push(format!(
                "a pad of {} beside {:?} {what}",
                pad.length, pad.beside
            ));
        }
    };
    check(
        landed != kept,
        if kept {
            "landed on the deployment"
        } else {
            "never landed on the deployment"
        },
    );
    check(
        rejected(&revisions) == kept,
        &format!("left the revisions {revisions:?}"),
    );
    check(logged == kept, &format!("logged a refusal {logged}"));
    check(
        shown.as_ref() == Some(&stored),
        &format!("shows a pad of {shown:?} on the device, the deployment's {stored:?}"),
    );
    Ok((wrong, landed))
}

/// Ledger rows one query reads, each naming vault B [`NAMED`] times beside a pad. Plain Convex on a
/// local backend reads them beside a pad of 952,738 and refuses 952,739, so it charges a row its pad
/// and 34,157 bytes; the device's query is held to Convex's read limit less the 809 bytes its page's
/// run reads past its handler (docs/spec/runtime/limits/transactions.yaml, Query), so it reads them
/// beside 952,690 and refuses 952,691.
const ROWS: u32 = 17;

const NAMED: usize = 1_000;

const READS: [(u32, bool); 2] = [(952_690, true), (952_691, false)];

/// Each of [`READS`] Alice's device decides other than plain Convex does, named: [`ROWS`] ledger
/// rows she inserts offline into a vault of their own, then reads in one query, once a ledger row
/// she wrote and read online taught her device the table's id length
/// (docs/spec/runtime/limits/documents.yaml, Learned).
fn read_limited((pack, program, dir): (&str, &str, &Path)) -> Result<Vec<String>, String> {
    let (mut world, pay) = opened(pack, program, dir)?;
    let (rounds, also) = ledgered(&mut world, &pay, READS.len(), "read")?;
    let mut wrong = Vec::new();
    for ((length, read), vault) in READS.into_iter().zip(&rounds) {
        filled(&mut world, vault, length, &also)?;
        let answered = world.loaded(
            0,
            CallKind::Query,
            "vaults:ledgersRead",
            &object(&[("vault", Value::String(vault.clone()))]),
        );
        let counted =
            matches!(&answered, Ok(Some(Value::String(text))) if *text == ROWS.to_string());
        let refused = match &answered {
            Ok(Some(Value::String(text))) => text.contains("Too many bytes read"),
            Err(error) => error.contains("Too many bytes read"),
            Ok(_) => false,
        };
        if (read && !counted) || (!read && !refused) {
            wrong.push(format!(
                "{ROWS} ledger rows naming {NAMED} vaults beside a pad of {length}, which the device {} as plain Convex does: {answered:?}",
                if read { "should read" } else { "should refuse" }
            ));
        }
    }
    world.network(0, true)?;
    world.settle()?;
    Ok(wrong)
}

/// `count` vaults of their own for Alice's ledger rounds and the `also` each row names, vault B
/// [`NAMED`] times, once a ledger row she wrote and read online taught her device the table's id
/// length (docs/spec/runtime/limits/documents.yaml, Learned); she is then offline.
fn ledgered(
    world: &mut World,
    pay: &Value,
    count: usize,
    run: &str,
) -> Result<(Vec<String>, Value), String> {
    let vaults = vaults(world, pay, (count + 1, 1), run)?;
    let [b, rounds @ ..] = vaults.as_slice() else {
        return Err("no vaults".to_owned());
    };
    let vault = || Value::String(b.clone());
    world.loaded(
        0,
        CallKind::Mutation,
        "vaults:ledger",
        &object(&[
            ("vault", vault()),
            ("n", Value::Float64(0.0)),
            ("length", Value::Float64(0.0)),
            ("also", Value::Array(Vec::new())),
        ]),
    )?;
    world.settle()?;
    world.loaded(
        0,
        CallKind::Query,
        "vaults:ledgersRead",
        &object(&[("vault", vault())]),
    )?;
    world.network(0, false)?;
    Ok((rounds.to_vec(), Value::Array(vec![vault(); NAMED])))
}

/// [`ROWS`] ledger rows of `vault` beside a pad of `length`, each naming `also`, written offline.
fn filled(world: &mut World, vault: &str, length: u32, also: &Value) -> Result<(), String> {
    for n in 0..ROWS {
        world.loaded(
            0,
            CallKind::Mutation,
            "vaults:ledger",
            &object(&[
                ("vault", Value::String(vault.to_owned())),
                ("n", Value::Float64(f64::from(n))),
                ("length", Value::Float64(f64::from(length))),
                ("also", also.clone()),
            ]),
        )?;
    }
    Ok(())
}

/// A pad past Convex's read limit for [`ROWS`] ledger rows, on the device and plain Convex alike.
const OVER: u32 = 960_000;

/// What Alice's device answers other than plain Convex on a local backend does, named, to a
/// mutation and to a query that catch the read limit over [`ROWS`] ledger rows beside [`OVER`]:
/// plain Convex's handler catches `Too many bytes read in a single function execution (limit:
/// 16777216 bytes)`, and the mutation's insert after it commits, its row read once online
/// (docs/spec/runtime/limits/transactions.yaml, Convex).
fn caught((pack, program, dir): (&str, &str, &Path)) -> Result<[Vec<String>; 2], String> {
    let (mut world, pay) = opened(pack, program, dir)?;
    let (rounds, also) = ledgered(&mut world, &pay, 1, "caught")?;
    let [vault] = rounds.as_slice() else {
        return Err("no vault".to_owned());
    };
    filled(&mut world, vault, OVER, &also)?;
    let args = object(&[("vault", Value::String(vault.clone()))]);
    let words = "Too many bytes read in a single function execution (limit: 16777216 bytes)";
    let mut wrong = [
        (CallKind::Mutation, "vaults:ledgersCaught", " | inserted"),
        (CallKind::Query, "vaults:ledgersRead", ""),
    ]
    .map(|(kind, name, after)| {
        let answered = world.loaded(0, kind, name, &args);
        let right = matches!(&answered, Ok(Some(Value::String(text)))
            if text.contains(words) && text.ends_with(after));
        if right {
            Vec::new()
        } else {
            vec![format!("{name} answered {answered:?}")]
        }
    });
    world.network(0, true)?;
    world.settle()?;
    let landed = world.loaded(0, CallKind::Query, "vaults:ledgerCaught", &args);
    if !matches!(&landed, Ok(Some(rows)) if *rows == Value::Float64(1.0)) {
        wrong[0].push(format!(
            "vaults:ledgerCaught answered {landed:?} once online"
        ));
    }
    Ok(wrong)
}

/// [`caught`], gated: the mutation's row, then the query's.
fn catches(at: (&str, &str, &Path)) -> [bool; 2] {
    let wrong = caught((at.0, at.1, &at.2.join("caught")));
    let gated = |at: usize, gate: &str| {
        let count = match &wrong {
            Ok(wrong) => {
                for wrong in &wrong[at] {
                    eprintln!("caught: {wrong}");
                }
                u64::try_from(wrong[at].len()).unwrap_or(u64::MAX)
            }
            Err(error) => {
                eprintln!("caught: {error}");
                u64::MAX
            }
        };
        bench_trace::exact("", gate, "checks", count, 0)
    };
    [gated(0, CAUGHT_MUTATION), gated(1, CAUGHT_QUERY)]
}

const CAUGHT_MUTATION: &str = "a mutation reading past Convex's read limit catches Convex's own words, its limit named, and its insert after the catch lands, as plain Convex's handler does";

const CAUGHT_QUERY: &str = "a query reading past Convex's read limit catches Convex's own words, its limit named 16777216, as plain Convex's handler does";

/// A ledger row Alice inserts offline beside a pad, naming vault B [`NAMED`] times or 1,000 ledger
/// rows she inserted before it, and what it comes to. Convex measures either as its pad and 34,165
/// bytes. The row the deployment stores also holds its lineage and pairs, 116
/// bytes beside one vault and 32,128 beside the 1,000 rows, which the device counts, and the units
/// its room placed, which it cannot (docs/spec/fields/lineage.yaml, Counted).
struct Ledger {
    distinct: bool,
    length: u32,
    comes: Comes,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Comes {
    Landed,
    Rejected,
    Refused,
}

const LEDGERS: [(Ledger, &str); 5] = [
    (
        Ledger {
            distinct: false,
            length: 1_000_000,
            comes: Comes::Landed,
        },
        "a ledger row naming one vault 1,000 times beside a pad of 1,000,000, inserted offline lands on the deployment and stays on its device",
    ),
    (
        Ledger {
            distinct: true,
            length: 980_000,
            comes: Comes::Landed,
        },
        "a ledger row naming 1,000 distinct ledger rows beside a pad of 980,000, inserted offline lands on the deployment and stays on its device",
    ),
    (
        Ledger {
            distinct: true,
            length: 982_283,
            comes: Comes::Rejected,
        },
        "a ledger row naming 1,000 distinct ledger rows whose pairs fit and whose units do not is kept on its device as a rejected revision",
    ),
    (
        Ledger {
            distinct: true,
            length: 982_284,
            comes: Comes::Refused,
        },
        "a ledger row naming 1,000 distinct ledger rows whose pairs pass the document limit by a byte is refused by the insert, typed, and shown nowhere",
    ),
    (
        Ledger {
            distinct: false,
            length: 1_014_296,
            comes: Comes::Refused,
        },
        "a ledger row naming one vault 1,000 times whose pair passes the document limit by a byte is refused by the insert, typed, and shown nowhere",
    ),
];

/// What each of [`LEDGERS`] came to other than it says, a list each.
fn referenced((pack, program, dir): (&str, &str, &Path)) -> Result<[Vec<String>; 5], String> {
    let (mut world, pay) = opened(pack, program, dir)?;
    let (rounds, also) = ledgered(&mut world, &pay, 1, "referenced")?;
    let [vault] = rounds.as_slice() else {
        return Err("no vault".to_owned());
    };
    let vault = Value::String(vault.clone());
    let named = world.call(
        0,
        CallKind::Mutation,
        "vaults:ledgers",
        &object(&[
            ("vault", vault.clone()),
            ("n", Value::Float64(0.0)),
            ("count", Value::Float64(1000.0)),
        ]),
    )?;
    let mut wrong = [const { Vec::new() }; 5];
    let mut inserted = Vec::new();
    for ((at, n), (ledger, _)) in (0..).zip(2000_u32..).zip(&LEDGERS) {
        let none = || Value::Array(Vec::new());
        let (also, named) = if ledger.distinct {
            (none(), named.clone())
        } else {
            (also.clone(), none())
        };
        let answered = world.loaded(
            0,
            CallKind::Mutation,
            "vaults:referenced",
            &object(&[
                ("vault", vault.clone()),
                ("n", Value::Float64(f64::from(n))),
                ("length", Value::Float64(f64::from(ledger.length))),
                ("also", also),
                ("named", named),
            ]),
        );
        match (ledger.comes, answered) {
            (Comes::Refused, Err(error))
                if error.contains("EMBEDDED_INADMISSIBLE")
                    && error.contains("Value is too large") => {}
            (Comes::Landed | Comes::Rejected, Ok(Some(id @ Value::String(_)))) => {
                let shown = ledger_held(&mut world, &id);
                if shown != Ok(Some(Value::Float64(f64::from(ledger.length)))) {
                    wrong[at].push(format!(
                        "the device answered {shown:?} before it went online"
                    ));
                }
                inserted.push((at, id));
            }
            (_, answered) => wrong[at].push(format!("the insert answered {answered:?}")),
        }
    }
    world.network(0, true)?;
    world.settle()?;
    let stored = world.socket.rows("ledgers")?;
    for ((at, n), (ledger, _)) in (0..).zip(2000_u32..).zip(&LEDGERS) {
        let on = stored
            .iter()
            .any(|row| row["n"].as_f64() == Some(f64::from(n)));
        if on != (ledger.comes == Comes::Landed) {
            wrong[at].push(format!("the deployment holds the row: {on}"));
        }
    }
    for online in [true, false] {
        world.network(0, online)?;
        for (at, id) in &inserted {
            let ledger = &LEDGERS[*at].0;
            let kept =
                (ledger.comes == Comes::Landed).then(|| Value::Float64(f64::from(ledger.length)));
            let shown = ledger_held(&mut world, id);
            if shown.as_ref() != Ok(&kept) {
                wrong[*at].push(format!("online {online}, the device answered {shown:?}"));
            }
            if kept.is_none() {
                let revisions = world.loaded(
                    0,
                    CallKind::Query,
                    "vaults:ledgerRevisions",
                    &object(&[("ledger", id.clone())]),
                );
                if !rejected(&revisions) {
                    wrong[*at].push(format!("online {online}, its revisions are {revisions:?}"));
                }
            }
        }
    }
    world.network(0, true)?;
    world.settle()?;
    Ok(wrong)
}

/// The length of the pad Alice's device reads in ledger row `id`, none where it holds no such row.
fn ledger_held(world: &mut World, id: &Value) -> Result<Option<Value>, String> {
    let ledger = object(&[("ledger", id.clone())]);
    match world.loaded(0, CallKind::Query, "vaults:ledgerHeld", &ledger)? {
        Some(length @ Value::Float64(_)) => Ok(Some(length)),
        Some(Value::Null) => Ok(None),
        read => Err(format!("vaults:ledgerHeld answered {read:?}")),
    }
}

/// Whether a list of revisions holds one the deployment refused at a limit.
fn rejected(revisions: &Result<Option<Value>, String>) -> bool {
    matches!(revisions, Ok(Some(Value::Array(items)))
        if items.iter().any(|item| matches!(item, Value::String(text) if text == "rejected:EMBEDDED_INADMISSIBLE:limitExceeded")))
}

/// [`referenced`], gated, a gate each of [`LEDGERS`].
fn references(at: (&str, &str, &Path)) -> [bool; 5] {
    let wrong = referenced((at.0, at.1, &at.2.join("referenced")));
    if let Err(error) = &wrong {
        eprintln!("referenced: {error}");
    }
    std::array::from_fn(|at| {
        let count = wrong.as_ref().map_or(u64::MAX, |wrong| {
            for wrong in &wrong[at] {
                eprintln!("referenced {at}: {wrong}");
            }
            wrong[at].len() as u64
        });
        bench_trace::exact("", LEDGERS[at].1, "checks", count, 0)
    })
}

/// Pads near the document limit beside a merged list: a patch the deployment runs, then widens by
/// the list's version and the units it placed (docs/spec/fields/merge.yaml, Versioned).
const LINED: std::ops::RangeInclusive<u32> = 1_047_680..=1_048_280;

/// The pads of [`LINED`] whose patch, made offline, is neither stored nor kept as a rejected
/// revision once online: of the pad and the list, or of the list alone beside a pad `stored` before,
/// by a nested call, whose push folds the list as it lands (docs/spec/fields/log.yaml, Hold).
fn lined((pack, program, dir): (&str, &str, &Path), stored: bool) -> Result<Vec<String>, String> {
    let (mut world, pay) = opened(pack, program, dir)?;
    let vaults = vaults(&mut world, &pay, (1, 1), "lined")?;
    let vault = vaults.first().ok_or("no vault")?.clone();
    let mut wrong = Vec::new();
    for length in LINED.step_by(60) {
        let n = f64::from(length);
        let Some(memo) = world.loaded(
            0,
            CallKind::Mutation,
            "vaults:memo",
            &object(&[
                ("vault", Value::String(vault.clone())),
                ("n", Value::Float64(n)),
                ("text", Value::String("memo".to_owned())),
            ]),
        )?
        else {
            return Err("vaults:memo answered nothing".to_owned());
        };
        if stored {
            let pad = "p".repeat(length as usize);
            world.loaded(
                0,
                CallKind::Mutation,
                "vaults:repad",
                &object(&[
                    ("memo", memo.clone()),
                    ("pad", Value::String(pad)),
                    ("nested", Value::Boolean(false)),
                ]),
            )?;
        }
        world.settle()?;
        world.network(0, false)?;
        let line = ("line", Value::String("a".to_owned()));
        let (function, written) = if stored {
            ("vaults:reline", ("nested", Value::Boolean(true)))
        } else {
            ("vaults:memoLined", ("length", Value::Float64(n)))
        };
        let args = object(&[("memo", memo.clone()), line, written]);
        let patched = world.loaded(0, CallKind::Mutation, function, &args);
        world.network(0, true)?;
        world.settle()?;
        if let Err(error) = &patched
            && error.contains("EMBEDDED_INADMISSIBLE")
        {
            continue;
        }
        let held = world.socket.rows("memos")?.iter().any(|row| {
            row["n"].as_f64() == Some(n)
                && row["pad"].as_str().map(str::len) == Some(length as usize)
                && row["lines"].is_array()
        });
        let revisions = world.loaded(
            0,
            CallKind::Query,
            "vaults:memoRevisions",
            &object(&[("memo", memo)]),
        );
        if held == rejected(&revisions) {
            wrong.push(format!(
                "a pad of {length}: patched {patched:?}, stored {held}, revisions {revisions:?}"
            ));
        }
    }
    Ok(wrong)
}

/// [`lined`], gated, of the pad and the list and of the list alone.
fn lines(at: (&str, &str, &Path)) -> [bool; 2] {
    [(false, "lined", LINES), (true, "lined-alone", ALONE)].map(|(stored, name, gate)| {
        let count = match &lined((at.0, at.1, &at.2.join(name)), stored) {
            Ok(wrong) => {
                for wrong in wrong {
                    eprintln!("{name}: {wrong}");
                }
                wrong.len() as u64
            }
            Err(error) => {
                eprintln!("{name}: {error}");
                u64::MAX
            }
        };
        bench_trace::exact("", gate, "checks", count, 0)
    })
}

const LINES: &str = "memos near the document limit whose patch writes a merged list, made offline, are each stored whole or kept on their device as a rejected revision";

const ALONE: &str = "memos near the document limit whose merged list alone a patch writes, made offline, are each stored whole or kept on their device as a rejected revision";

/// [`read_limited`], gated.
fn read_limits(at: (&str, &str, &Path)) -> bool {
    let wrong = read_limited((at.0, at.1, &at.2.join("read")));
    let count = match &wrong {
        Ok(wrong) => {
            for wrong in wrong {
                eprintln!("read: {wrong}");
            }
            u64::try_from(wrong.len()).unwrap_or(u64::MAX)
        }
        Err(error) => {
            eprintln!("read: {error}");
            u64::MAX
        }
    };
    bench_trace::exact("", READ, "checks", count, 0)
}

const READ: &str = "ledger rows naming a vault a thousand times each, read offline by one query at Convex's read limit less its page's reads, are read on the device exactly where plain Convex's charge reads them";

const LIMITED: &str = "a memo row at Convex's document limit, with one reference and with five, is written on the device exactly where its lineage and pairs leave the deployment room for it";

const OWNED: &str = "a memo row at the document limit, moved into a vault that is its own lineage, lands where the units and room the deployment stores leave it room, and past that up to where its lineage and its audience's pair leave the device room is written on the device, kept as a rejected limitExceeded revision whose refusal its client logs, and shown as the deployment's row again";

const FIRST: &str = "a memo row at the document limit, moved into a vault that is its own lineage as her first seal there, lands where the units and room the deployment stores leave it room, and past that up to where its lineage and its audience's pair leave the device room is written on the device, kept as a rejected limitExceeded revision whose refusal its client logs, and shown as the deployment's row again";

const UNIONED: &str = "a memo row at Convex's document limit, with a reference both arms of a union name, or another table's id in a string field, is written on the device exactly where its lineage and pairs leave the deployment room for it";

/// [`strips`] beside her earlier move into the vault, then as her first seal there: whether both
/// passed.
fn owned(at: (&str, &str, &Path)) -> bool {
    strips(at, Beside::Own, "owned", OWNED) & strips(at, Beside::First, "first", FIRST)
}

/// [`limited`], gated.
fn limits(at: (&str, &str, &Path), pads: &[Pad], name: &str, gate: &str) -> bool {
    match limited((at.0, at.1, &at.2.join(name)), pads) {
        Ok(wrong) => {
            for wrong in &wrong {
                eprintln!("{name}: {wrong}");
            }
            bench_trace::exact(
                "",
                gate,
                "checks",
                u64::try_from(wrong.len()).unwrap_or(u64::MAX),
                0,
            )
        }
        Err(error) => {
            eprintln!("{name}: {error}");
            false
        }
    }
}
