//! `answers <pack> <socket> [dir]`: what a held page's answer of a plain row costs the deployment,
//! by the component calls, documents and index ranges each rerun of its `open` spends, over the
//! bench application's deployment in process as `paired.rs` plays it. Alice signs in with her
//! `Session` open, so her account scope is seated, and holds a plain sheet she renamed, whose push
//! rendered its account scope's fold unit, then one no frame of hers ever touched, each alone on its
//! watch (`structured:held`). The deployment renames each `n` times, then `10n`, and the page
//! answers each rename with one rerun of its `open`. An answer of the untouched sheet makes one
//! component call; an answer of the renamed sheet reads its fold units from the row it returns,
//! held in the row's reserved field, and so reads no document more (docs/spec/runtime/schema.yaml,
//! Versioned; docs/spec/sync/peers.yaml, Scope, Ranked; principles.Cost; owner ruling 12-10).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::{flat, one, within};
use binding::{CallKind, CoreInput};
use value::Value;

use super::{Driven, Peer, Socket, World, object, request};

const N: u64 = 2;
const UNTOUCHED: (&str, u32) = ("untouched", 21);
const FRAMED: (&str, u32) = ("framed", 22);

/// The `open` answers of renames of one sheet: their count, documents, index ranges and
/// component calls.
struct Answered {
    answers: u64,
    read: u64,
    ranges: u64,
    components: u64,
}

impl Answered {
    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "answers": self.answers,
            "read": self.read,
            "ranges": self.ranges,
            "components": self.components,
        })
    }

    /// `count` an answer, rounded up.
    fn per(&self, count: u64) -> u64 {
        count.div_ceil(self.answers.max(1))
    }
}

fn renamed(world: &mut World, run: &str, renames: u64) -> Result<Answered, String> {
    let [answers, read, ranges, components] = world.socket.pulled("open")?;
    for at in 0..renames {
        world.socket.write(
            "structured:rename",
            &serde_json::json!({ "run": run, "name": format!("{run} {at}") }),
        )?;
        world.settle()?;
    }
    let [answered, now, spent, made] = world.socket.pulled("open")?;
    Ok(Answered {
        answers: answered - answers,
        read: now - read,
        ranges: spent - ranges,
        components: made - components,
    })
}

fn watched(world: &mut World, (run, watch): (&str, u32), held: bool) -> Result<(), String> {
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    peer.driven.drive(vec![if held {
        CoreInput::Watch {
            watch,
            provider,
            request: request(
                CallKind::Query,
                "structured:held",
                &object(&[("run", Value::String(run.to_owned()))]),
            ),
            hosted: true,
        }
    } else {
        CoreInput::Unwatch { watch }
    }])?;
    world.settle()
}

/// Each sheet's answers at `n` and `10n` renames, the untouched's, then the framed's, and the fold
/// units the framed sheet's row holds in its reserved field, the untouched holding none.
fn measured(pack: &str, program: &str, dir: &Path) -> Result<([[Answered; 2]; 2], u64), String> {
    let mut world = World {
        socket: Socket::open(program)?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        unlinked: 0,
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        late: None,
    };
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("alice"))?);
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    for (run, _) in [UNTOUCHED, FRAMED] {
        world.socket.write(
            "structured:create",
            &serde_json::json!({ "run": run, "name": "" }),
        )?;
    }
    watched(&mut world, FRAMED, true)?;
    world.call(
        0,
        CallKind::Mutation,
        "structured:rename",
        &object(&[
            ("run", Value::String(FRAMED.0.to_owned())),
            ("name", Value::String("alice".to_owned())),
        ]),
    )?;
    let framed = [
        renamed(&mut world, FRAMED.0, N)?,
        renamed(&mut world, FRAMED.0, 10 * N)?,
    ];
    watched(&mut world, FRAMED, false)?;
    watched(&mut world, UNTOUCHED, true)?;
    let untouched = [
        renamed(&mut world, UNTOUCHED.0, N)?,
        renamed(&mut world, UNTOUCHED.0, 10 * N)?,
    ];
    let units = world
        .socket
        .rows("sheets")?
        .iter()
        .filter(|row| row["run"] == FRAMED.0)
        .map(|row| row["embedded"]["units"].as_array().map_or(0, Vec::len) as u64)
        .sum();
    world.socket.close();
    Ok(([untouched, framed], units))
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale answers <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("answers"),
        PathBuf::from,
    );
    let measured = measured(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let ([[small, large], [framed_small, framed_large]], units) = match measured {
        Ok(measured) => measured,
        Err(error) => {
            eprintln!("answers: {error}");
            return ExitCode::FAILURE;
        }
    };
    for (renames, untouched, framed) in
        [(N, &small, &framed_small), (10 * N, &large, &framed_large)]
    {
        println!(
            "answers {}",
            serde_json::json!({ "renames": renames, "untouched": untouched.json(), "framed": framed.json(), "units": units })
        );
    }
    let calls = |answered: &Answered| answered.per(answered.components);
    let read = |answered: &Answered| answered.per(answered.read);
    let each = |answered: &Answered, renames: u64| {
        if answered.answers < renames {
            0
        } else {
            answered.answers.div_ceil(renames)
        }
    };
    let passes = [
        one(
            "core plain answers",
            "answers of a plain row no account-scope frame touched, a rename",
            "answers per rename",
            N,
            each(&small, N),
            each(&large, 10 * N),
        ),
        one(
            "core plain answers",
            "answers of a plain row its account scope rendered, a rename",
            "answers per rename",
            N,
            each(&framed_small, N),
            each(&framed_large, 10 * N),
        ),
        one(
            "core plain answers",
            "component calls an answer of a plain row no account-scope frame touched makes",
            "calls per answer",
            N,
            calls(&small),
            calls(&large),
        ),
        one(
            "core plain answers",
            "component calls an answer of a plain row its account scope rendered makes",
            "calls per answer",
            N,
            calls(&framed_small),
            calls(&framed_large),
        ),
        flat(
            "core plain answers",
            "documents an answer of an untouched plain row reads",
            "documents per answer",
            N,
            read(&small),
            read(&large),
        ),
        within(
            "core plain answers",
            "documents an answer of a plain row its account scope rendered reads: the untouched's, its units in the row",
            "documents per answer",
            N,
            read(&large),
            read(&framed_small),
            read(&framed_large),
        ),
    ];
    if passes.into_iter().all(|pass| pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
