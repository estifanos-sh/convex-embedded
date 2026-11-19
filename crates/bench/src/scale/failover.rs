//! `failover [dir]`: what a leader change costs the new leader's core (docs/spec/runtime/tabs.yaml, Handoff;
//! docs/spec/runtime/tabs.yaml, Failover). The term before left `k` mutations sent and unanswered across `n` clients, each kept
//! as its client's receipt; a worker takes the lock, fences its term, and every worker attaches
//! carrying what its page has not settled. Counted from the fence until every worker acknowledged
//! its answers: the inputs the hosts hand the core, its effects by kind, the fates it judged by
//! kind, the receipts left, and the allocations. The replayed calls run with no pack installed, so
//! each settles at once as refused: the mutations' own runs are the runner's
//! (`walker failover` counts them), and the core's part is the judging, the keeping and the sweep.
//!
//! Then the walk: a deposed leader's late frames, two leaders racing one lock release, a page that
//! closes mid-replay or as it attaches, a page that arrives during the handoff, a call and its
//! page's departure in one turn (the call is admitted first), and a token source carried across a
//! term (one that never reached a core keeps its own freshness).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{
    CallKind, Carried, CoreAnswer, CoreEffect, CoreInput, Fate, Replay, Replays, Reply, Stand,
};
use kernel::Core;
use storage::{EmbeddedStore, StoreSchema};
use value::Value;

use super::device::{now, request};
use crate::HEAP;

#[derive(Default)]
struct Tally {
    inputs: u64,
    effects: BTreeMap<&'static str, u64>,
    attended: Vec<String>,
    deposed: u64,
    settled: Vec<(u32, CoreAnswer)>,
}

const fn kind(effect: &CoreEffect) -> &'static str {
    match effect {
        CoreEffect::Settle { .. } => "settle",
        CoreEffect::Attend { .. } => "attend",
        CoreEffect::Deposed { .. } => "deposed",
        CoreEffect::Holder { .. } => "holder",
        CoreEffect::Status { .. } => "status",
        _ => "other",
    }
}

const fn fated(fate: Fate) -> &'static str {
    match fate {
        Fate::Run => "run",
        Fate::Receipt => "receipt",
        Fate::Done => "done",
        Fate::Indeterminate => "indeterminate",
        Fate::Fresh => "fresh",
        Fate::Carried => "carried",
    }
}

/// The core of the worker that leads, over a store the term before left receipts in.
struct Leading {
    core: Core,
    db: String,
    step: u32,
    call: u32,
}

impl Leading {
    /// A store at `path` whose last term, fenced `1`, kept a receipt for each of `receipts`.
    fn open(path: &Path, receipts: &[(String, String)]) -> Result<Self, String> {
        std::fs::remove_dir_all(path).ok();
        std::fs::create_dir_all(path).map_err(|error| error.to_string())?;
        let db = path.join("device.db").to_string_lossy().into_owned();
        {
            let store = EmbeddedStore::open(&db, "", "", [9; 32], crate::KEY, now(1))
                .map_err(|error| error.to_string())?;
            store
                .migration()
                .prepare(&StoreSchema {
                    hash: "f".repeat(64),
                    tables: Vec::new(),
                })
                .map_err(|error| error.to_string())?;
            store
                .fence()
                .write(None)
                .map_err(|error| error.to_string())?;
            for (owner, mutation) in receipts {
                store
                    .mutation()
                    .receipt()
                    .send(owner, mutation)
                    .map_err(|error| error.to_string())?;
            }
        }
        let core = Core::open(&db, "", "", [7; 32], crate::KEY, now(1))
            .map_err(|error| error.to_string())?;
        Ok(Self {
            core,
            db,
            step: 1,
            call: 0,
        })
    }

    const fn next(&mut self) -> u32 {
        self.call += 1;
        self.call
    }

    /// Hands the core `inputs` and runs it until it idles, counting what crossed.
    fn run(&mut self, mut inputs: Vec<CoreInput>, tally: &mut Tally) -> Result<(), String> {
        for _ in 0..10_000 {
            self.step += 1;
            tally.inputs += inputs.len() as u64;
            let reply = self.core.run(now(self.step), std::mem::take(&mut inputs));
            let busy = Reply::decode(&reply, &mut |input| {
                let busy = input.bool()?;
                if input.bool()? {
                    input.f64()?;
                }
                while !input.rest().is_empty() {
                    let effect = CoreEffect::decode(input)?;
                    *tally.effects.entry(kind(&effect)).or_default() += 1;
                    match effect {
                        CoreEffect::Settle { call, answer } => tally.settled.push((call, answer)),
                        CoreEffect::Attend { client } => tally.attended.push(client),
                        CoreEffect::Deposed { .. } => tally.deposed += 1,
                        _ => {}
                    }
                }
                Ok(busy)
            })
            .map_err(|failure| failure.message)?;
            if !busy && inputs.is_empty() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    }

    /// The fence the core wrote for `leader` over `floor`.
    fn fence(&mut self, floor: &str, leader: &str, tally: &mut Tally) -> Result<String, String> {
        let call = self.next();
        self.run(
            vec![CoreInput::Fence {
                call,
                floor: Some(floor.to_owned()),
                leader: leader.to_owned(),
            }],
            tally,
        )?;
        match answer(tally, call) {
            Some(CoreAnswer::Fenced { fence }) => Ok(fence.clone()),
            _ => Err(format!("the fence of {leader} was not written")),
        }
    }

    fn close(mut self) -> Result<Vec<String>, String> {
        let call = self.next();
        self.run(vec![CoreInput::Flush { call }], &mut Tally::default())?;
        let Self { core, db, .. } = self;
        drop(core);
        let store = EmbeddedStore::open(&db, "", "", [9; 32], crate::KEY, now(1))
            .map_err(|error| error.to_string())?;
        store
            .mutation()
            .receipt()
            .owners()
            .map_err(|error| error.to_string())
    }
}

fn answer(tally: &Tally, call: u32) -> Option<&CoreAnswer> {
    tally
        .settled
        .iter()
        .rev()
        .find_map(|(settled, answer)| (*settled == call).then_some(answer))
}

fn attach(call: u32, worker: &str, carried: Vec<Carried>) -> CoreInput<'static> {
    CoreInput::Attach {
        call,
        worker: worker.to_owned(),
        client: worker.to_owned(),
        hosted: false,
        carries: true,
        held: false,
        reset: false,
        carried: carried
            .into_iter()
            .map(|request| Carried {
                owner: worker.to_owned(),
                ..request
            })
            .collect(),
    }
}

fn sent(mutation: &str) -> Carried {
    Carried {
        kind: Replays::Mutation,
        sent: true,
        mutation_id: Some(mutation.to_owned()),
        fresh: false,
        owner: String::new(),
    }
}

fn replay(call: u32, owner: &str, mutation: &str, provider: u32) -> CoreInput<'static> {
    let mut asked = request(CallKind::Mutation, "notes:add", &Value::Null);
    asked.stand = Stand::Provider { provider };
    asked.replay = Some(Replay {
        mutation_id: mutation.to_owned(),
        owner: owner.to_owned(),
        carried: false,
    });
    CoreInput::Call {
        call,
        request: asked,
    }
}

fn worker(at: u32) -> String {
    format!("page{at}")
}

/// What one leader change costs with `k` mutations in flight across `n` workers.
struct Change {
    tally: Tally,
    fates: BTreeMap<&'static str, u64>,
    /// The allocations of the fence, the attaches, the replays and the acknowledgements.
    blocks: [u64; 4],
    left: usize,
}

fn change(dir: &Path, n: u32, k: u32) -> Result<Change, String> {
    let owned: Vec<(String, String)> = (0..k)
        .map(|at| (worker(at % n), format!("m{at}")))
        .collect();
    let mut by_worker: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (owner, mutation) in &owned {
        by_worker
            .entry(owner.clone())
            .or_default()
            .push(mutation.clone());
    }
    let mut leading = Leading::open(&dir.join(format!("failover-{n}-{k}")), &owned)?;
    let mut tally = Tally::default();
    let mut blocks = [0; 4];
    let (usage, fenced) = HEAP.measure(|| leading.fence("1", &worker(0), &mut tally));
    fenced?;
    blocks[0] = usage.blocks;
    let attaches: Vec<(u32, CoreInput)> = (0..n)
        .map(|at| {
            let call = leading.next();
            let carried = by_worker
                .get(&worker(at))
                .map_or_else(Vec::new, |mutations| {
                    mutations.iter().map(|mutation| sent(mutation)).collect()
                });
            (call, attach(call, &worker(at), carried))
        })
        .collect();
    let calls: Vec<u32> = attaches.iter().map(|(call, _)| *call).collect();
    let inputs = attaches.into_iter().map(|(_, input)| input).collect();
    let (usage, ran) = HEAP.measure(|| leading.run(inputs, &mut tally));
    ran?;
    blocks[1] = usage.blocks;
    let mut providers = BTreeMap::new();
    let mut fates = BTreeMap::new();
    for (at, call) in (0..n).zip(calls) {
        match answer(&tally, call) {
            Some(CoreAnswer::Attached {
                provider,
                fates: judged,
            }) => {
                providers.insert(worker(at), *provider);
                for fate in judged {
                    *fates.entry(fated(*fate)).or_default() += 1;
                }
            }
            _ => return Err(format!("{} was not attached", worker(at))),
        }
    }
    let replays = owned
        .iter()
        .map(|(owner, mutation)| {
            let call = leading.next();
            let provider = providers.get(owner).copied().unwrap_or(0);
            replay(call, owner, mutation, provider)
        })
        .collect();
    let (usage, ran) = HEAP.measure(|| leading.run(replays, &mut tally));
    ran?;
    blocks[2] = usage.blocks;
    let acks = by_worker
        .into_iter()
        .map(|(worker, mutation_ids)| CoreInput::Ack {
            client: worker,
            mutation_ids,
        })
        .collect();
    let (usage, ran) = HEAP.measure(|| leading.run(acks, &mut tally));
    ran?;
    blocks[3] = usage.blocks;
    let left = leading.close()?.len();
    Ok(Change {
        tally,
        fates,
        blocks,
        left,
    })
}

fn laws(dir: &Path) -> Result<bool, String> {
    let (n, k) = (10, 100);
    let (small, large) = (change(dir, n, k)?, change(dir, 10 * n, k)?);
    let unit = format!("per leader change, {k} in flight");
    let mut rows = vec![
        ("inputs".to_owned(), small.tally.inputs, large.tally.inputs),
        (
            "allocations".to_owned(),
            small.blocks.iter().sum(),
            large.blocks.iter().sum(),
        ),
    ];
    for (phase, name) in ["fence", "attaches", "replays", "acks"]
        .into_iter()
        .enumerate()
    {
        rows.push((
            format!("allocations, {name}"),
            small.blocks[phase],
            large.blocks[phase],
        ));
    }
    let kinds: std::collections::BTreeSet<_> = small
        .tally
        .effects
        .keys()
        .chain(large.tally.effects.keys())
        .collect();
    for kind in kinds {
        rows.push((
            format!("effects {kind}"),
            small.tally.effects.get(kind).copied().unwrap_or(0),
            large.tally.effects.get(kind).copied().unwrap_or(0),
        ));
    }
    let fates: std::collections::BTreeSet<_> =
        small.fates.keys().chain(large.fates.keys()).collect();
    for fate in fates {
        rows.push((
            format!("fates {fate}"),
            small.fates.get(fate).copied().unwrap_or(0),
            large.fates.get(fate).copied().unwrap_or(0),
        ));
    }
    for (name, at, at_m) in rows {
        println!(
            "{}",
            super::gate(
                "C1",
                &format!("failover {name}"),
                &unit,
                (u64::from(n), u64::from(10 * n)),
                (at, at_m),
                "report",
                true,
            )
        );
    }
    let replays = |change: &Change| change.fates.get("receipt").copied().unwrap_or(0);
    let exact = replays(&small) == u64::from(k) && replays(&large) == u64::from(k);
    println!(
        "{}",
        super::gate(
            "C1",
            "failover replays each sent mutation once",
            "receipt fates",
            (u64::from(n), u64::from(10 * n)),
            (replays(&small), replays(&large)),
            &format!("= {k}"),
            exact,
        )
    );
    let swept = small.left == 0 && large.left == 0;
    println!(
        "{}",
        super::gate(
            "C1",
            "failover leaves no receipt once acknowledged",
            "workers with receipts",
            (u64::from(n), u64::from(10 * n)),
            (small.left as u64, large.left as u64),
            "= 0",
            swept,
        )
    );
    Ok(exact && swept)
}

/// One scenario of the walk: its name and whether the law held.
fn walked(name: &str, held: bool) -> bool {
    println!(
        "{}",
        super::gate(
            "C2",
            &format!("failover walk: {name}"),
            "held",
            (1, 1),
            (u64::from(held), u64::from(held)),
            "= 1",
            held
        )
    );
    held
}

fn left(tally: &Tally, call: u32) -> bool {
    matches!(answer(tally, call), Some(CoreAnswer::Left))
}

fn fates(tally: &Tally, call: u32) -> Vec<Fate> {
    match answer(tally, call) {
        Some(CoreAnswer::Attached { fates, .. }) => fates.clone(),
        _ => Vec::new(),
    }
}

fn provider(tally: &Tally, call: u32) -> u32 {
    match answer(tally, call) {
        Some(CoreAnswer::Attached { provider, .. }) => *provider,
        _ => 0,
    }
}

/// A deposed leader's late frames: the new term's core drops a frame of the term before, and
/// the old term's core, hearing the new one, is deposed once.
fn late(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let mut leading = Leading::open(&dir.join("walk-late"), &[])?;
    let mut tally = Tally::default();
    let fence = leading.fence("1", "b", &mut tally)?;
    leading.run(
        vec![CoreInput::Heard {
            fence: "1".to_owned(),
            leader: "a".to_owned(),
        }],
        &mut tally,
    )?;
    let late = tally.deposed == 0;
    leading.run(
        vec![CoreInput::Ack {
            client: "a".to_owned(),
            mutation_ids: vec!["m".to_owned()],
        }],
        &mut tally,
    )?;
    held &= walked(
        "a late frame of the term before is dropped",
        late && tally.deposed == 0,
    );
    leading.run(
        vec![CoreInput::Heard {
            fence: format!("{fence}0"),
            leader: "c".to_owned(),
        }],
        &mut tally,
    )?;
    held &= walked("a newer term deposes the leader", tally.deposed == 1);
    leading.close()?;
    Ok(held)
}

/// Two leaders race one lock release: each fences over the floor it heard, the store answers
/// each a fence above every one before, and only the later stands.
fn race(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let mut leading = Leading::open(&dir.join("walk-race"), &[])?;
    let mut tally = Tally::default();
    let first = leading.fence("1", "a", &mut tally)?;
    let second = leading.fence("1", "b", &mut tally)?;
    leading.run(
        vec![CoreInput::Heard {
            fence: first.clone(),
            leader: "a".to_owned(),
        }],
        &mut tally,
    )?;
    let stands = first != second && tally.deposed == 0;
    leading.run(
        vec![CoreInput::Heard {
            fence: second,
            leader: "c".to_owned(),
        }],
        &mut tally,
    )?;
    held &= walked(
        "racing leaders get distinct fences, the earlier is stale",
        stands,
    );
    held &= walked(
        "a second leader of one fence deposes the leader",
        tally.deposed == 1,
    );
    leading.close()?;
    Ok(held)
}

/// A page closes mid-replay: its receipts go once its replayed call settled, not before, and
/// its replay is not refused as `Left`.
fn closing(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let receipts = [
        ("p".to_owned(), "m1".to_owned()),
        ("p".to_owned(), "m2".to_owned()),
    ];
    let mut leading = Leading::open(&dir.join("walk-closing"), &receipts)?;
    let mut tally = Tally::default();
    leading.fence("1", "l", &mut tally)?;
    let call = leading.next();
    leading.run(
        vec![attach(call, "p", vec![sent("m1"), sent("m2")])],
        &mut tally,
    )?;
    let judged = fates(&tally, call) == [Fate::Receipt, Fate::Receipt];
    let provider_p = provider(&tally, call);
    let first = leading.next();
    leading.run(
        vec![
            replay(first, "p", "m1", provider_p),
            CoreInput::Gone {
                worker: "p".to_owned(),
            },
            CoreInput::Ended {
                client: "p".to_owned(),
            },
        ],
        &mut tally,
    )?;
    held &= walked(
        "a page closing mid-replay: its replay runs, then its receipts go",
        judged
            && answer(&tally, first).is_some()
            && !left(&tally, first)
            && leading.close()?.is_empty(),
    );
    Ok(held)
}

/// A page closes as it attaches: its attach is answered, and its receipts go with it.
fn attaching(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let mut leading = Leading::open(
        &dir.join("walk-attaching"),
        &[("p".to_owned(), "m1".to_owned())],
    )?;
    let mut tally = Tally::default();
    leading.fence("1", "l", &mut tally)?;
    let call = leading.next();
    leading.run(
        vec![
            attach(call, "p", vec![sent("m1")]),
            CoreInput::Gone {
                worker: "p".to_owned(),
            },
            CoreInput::Ended {
                client: "p".to_owned(),
            },
        ],
        &mut tally,
    )?;
    let attended = tally.attended == ["p"];
    held &= walked(
        "a page closing as it attaches is answered and leaves no receipt",
        attended && provider(&tally, call) != 0 && leading.close()?.is_empty(),
    );
    Ok(held)
}

/// A page arrives during the handoff: it carries nothing sent, so each request runs as it
/// would have, and a receipt of a client that never attaches waits for that client's end.
fn arriving(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let mut leading = Leading::open(
        &dir.join("walk-arriving"),
        &[("q".to_owned(), "m9".to_owned())],
    )?;
    let mut tally = Tally::default();
    leading.fence("1", "l", &mut tally)?;
    let call = leading.next();
    leading.run(
        vec![attach(
            call,
            "new",
            vec![
                Carried {
                    kind: Replays::Mutation,
                    sent: false,
                    mutation_id: Some("n1".to_owned()),
                    fresh: false,
                    owner: "new".to_owned(),
                },
                Carried {
                    kind: Replays::Unsafe,
                    sent: false,
                    mutation_id: None,
                    fresh: false,
                    owner: "new".to_owned(),
                },
            ],
        )],
        &mut tally,
    )?;
    let runs = fates(&tally, call) == [Fate::Run, Fate::Run];
    let waits = tally.attended.iter().any(|worker| worker == "q");
    leading.run(
        vec![CoreInput::Ended {
            client: "q".to_owned(),
        }],
        &mut tally,
    )?;
    held &= walked(
        "a page arriving during the handoff runs what it carries",
        runs && waits && leading.close()?.is_empty(),
    );
    Ok(held)
}

/// P1: a call and its page's departure reach the core in one turn, the call first: it is
/// admitted, never answered `Left`.
fn ordered(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let mut leading = Leading::open(&dir.join("walk-order"), &[])?;
    let mut tally = Tally::default();
    leading.fence("1", "l", &mut tally)?;
    let call = leading.next();
    let mutation = leading.next();
    leading.run(
        vec![
            attach(call, "p", Vec::new()),
            CoreInput::Gone {
                worker: "p".to_owned(),
            },
        ],
        &mut tally,
    )?;
    let gone_first = provider(&tally, call);
    let call = leading.next();
    leading.run(vec![attach(call, "r", Vec::new())], &mut tally)?;
    let provider_r = provider(&tally, call);
    leading.run(
        vec![
            {
                let mut asked = request(CallKind::Mutation, "notes:add", &Value::Null);
                asked.stand = Stand::Provider {
                    provider: provider_r,
                };
                CoreInput::Call {
                    call: mutation,
                    request: asked,
                }
            },
            CoreInput::Gone {
                worker: "r".to_owned(),
            },
        ],
        &mut tally,
    )?;
    held &= walked(
        "a call and its page's departure in one turn: the call is admitted",
        gone_first != 0 && answer(&tally, mutation).is_some() && !left(&tally, mutation),
    );
    leading.close()?;
    Ok(held)
}

/// P2: an install carried across a term keeps its own freshness where it never reached a core,
/// and is carried as the core took it where it did; a page that held the session is fresh.
fn install(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let mut leading = Leading::open(&dir.join("walk-install"), &[])?;
    let mut tally = Tally::default();
    leading.fence("1", "l", &mut tally)?;
    let install = |sent: bool, fresh: bool| Carried {
        kind: Replays::Install,
        sent,
        mutation_id: None,
        fresh,
        owner: String::new(),
    };
    let call = leading.next();
    leading.run(
        vec![attach(
            call,
            "p",
            vec![
                install(false, true),
                install(false, false),
                install(true, true),
            ],
        )],
        &mut tally,
    )?;
    let own = fates(&tally, call) == [Fate::Fresh, Fate::Carried, Fate::Carried];
    let call = leading.next();
    leading.run(
        vec![CoreInput::Attach {
            call,
            worker: "h".to_owned(),
            client: "h".to_owned(),
            hosted: false,
            carries: true,
            held: true,
            reset: false,
            carried: vec![Carried {
                owner: "h".to_owned(),
                ..install(true, false)
            }],
        }],
        &mut tally,
    )?;
    held &= walked(
        "an install keeps its freshness unless the core took it; the holder's is fresh",
        own && fates(&tally, call) == [Fate::Fresh],
    );
    leading.close()?;
    Ok(held)
}

fn walk(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for scenario in [late, race, closing, attaching, arriving, ordered, install] {
        held &= scenario(dir)?;
    }
    Ok(held)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let dir = args.first().map_or_else(
        || std::env::temp_dir().join("convex-embedded-failover"),
        std::path::PathBuf::from,
    );
    match (laws(&dir), walk(&dir)) {
        (Ok(true), Ok(true)) => ExitCode::SUCCESS,
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("failover: {error}");
            ExitCode::FAILURE
        }
        _ => ExitCode::FAILURE,
    }
}
