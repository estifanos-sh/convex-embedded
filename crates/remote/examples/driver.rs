//! `driver`: the replication driver's scale gates (sans-IO L2), each run at `n` and `10n`, the
//! driver fed inputs as a host would and its effects read back, with no socket and no deployment.
//! Each gate prints one `gate` line, which `bench/run.ts --race scale` reads.
//!
//! - `sessions`: `n` sessions that each connect and lose their socket while a round trip waits.
//!   The waits outstanding after them stay those of one session (nothing names a request a dead
//!   session issued), the driver's resident bytes do not grow with the sessions it outlived, and a
//!   session's inputs cost the allocations they did at `n`. It also prints the stale completions
//!   it dropped (a frame of a socket never issued, one a session).
//! - `scope`: a scope of `n` entries opening: the operations outstanding once its first page is
//!   asked for are one round trip, whatever the scope holds.
#![expect(clippy::print_stdout, reason = "a harness prints its gate lines")]

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use remote::{
    Command, DeploymentUrl, Effect, Erased, Input, Operations, RemoteConfig, RemoteDriver,
    RemoteScope, RemoteStore, RemoteSubscription, StoreJob, StoreJobs,
};
use storage::{EmbeddedStore, StorageError, Value};

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

/// The store answered on the calling thread, as the driver will run on the store's own.
struct Direct(Arc<EmbeddedStore>);

impl RemoteStore for Direct {
    fn jobs(&self) -> StoreJobs {
        StoreJobs::default()
    }

    fn run(&self, job: StoreJob) -> Result<Erased, StorageError> {
        (job.run)(&self.0).1
    }

    fn bind(&self, _: String) {}

    fn receipt(&self, job: StoreJob) -> Result<Erased, StorageError> {
        (job.run)(&self.0).1
    }
}

fn store(dir: &Path, name: &str) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
    let path = dir.join(name);
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let mut seed = [0; 32];
    getrandom04::fill(&mut seed).map_err(|error| error.to_string())?;
    let mut entropy = value::Entropy::new(seed);
    let store = EmbeddedStore::open(
        &path.join("store").to_string_lossy(),
        "",
        "",
        entropy.read(),
        value::Time::ZERO,
    )
    .map_err(|error| error.to_string())?;
    Ok((Arc::new(store), entropy))
}

fn open(
    store: Arc<EmbeddedStore>,
    entropy: value::Entropy,
    operations: Operations,
) -> Result<RemoteDriver, String> {
    let config = RemoteConfig::new(
        DeploymentUrl::parse("http://127.0.0.1:9").map_err(|error| error.to_string())?,
    );
    Ok(RemoteDriver::open(
        config,
        Direct(store),
        entropy,
        value::Time::ZERO,
        operations,
    ))
}

/// The socket the driver's last `Connect` named.
fn connected(effects: &[Effect]) -> Option<u32> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Connect { socket, .. } => Some(*socket),
        _ => None,
    })
}

/// What `n` sessions leave: the operations outstanding, the driver's live bytes, the
/// allocations the last session's inputs took, and the stale completions dropped.
fn sessions(dir: &Path, n: usize) -> Result<(usize, i64, u64, usize), String> {
    let (store, mut entropy) = store(dir, &format!("sessions-{n}"))?;
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Identity,
        },
    );
    let mut socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
    let before = HEAP.thread().live;
    let mut last = 0;
    for _ in 0..n {
        let (usage, next) = HEAP.measure(|| {
            driver.input(
                value::Time::ZERO,
                Input::Connected {
                    socket,
                    result: Ok(()),
                },
            );
            driver.input(
                value::Time::ZERO,
                Input::Frame {
                    socket: 0,
                    text: "{\"type\":\"Ping\"}".to_owned(),
                },
            );
            driver.input(
                value::Time::ZERO,
                Input::Closed {
                    socket,
                    reason: "lost".to_owned(),
                },
            );
            if let Some(now) = driver
                .wake()
                .and_then(|wake| value::Time::decode(wake.at, wake.at))
            {
                driver.due(now);
            }
            connected(&driver.effects())
        });
        socket = next.ok_or("the driver did not connect again")?;
        last = usage.blocks;
    }
    let live = HEAP.thread().live - before;
    Ok((driver.outstanding(), live, last, driver.stale()))
}

/// The operations outstanding once a scope of `n` entries asked for its first page.
fn scope(dir: &Path, n: usize) -> Result<usize, String> {
    let (store, mut entropy) = store(dir, &format!("scope-{n}"))?;
    let mut driver = open(
        store,
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let hold = (0..n)
        .map(|at| RemoteSubscription {
            pull_fn: "notes:list".to_owned(),
            pull_args: Value::Object(
                std::iter::once((
                    "n".to_owned(),
                    Value::Float64(f64::from(u32::try_from(at).unwrap_or(0))),
                ))
                .collect(),
            ),
            result_cache_key: format!("notes:list:{at}"),
            cursor: None,
            end: None,
        })
        .collect();
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Scope(RemoteScope {
                hold,
                release: Vec::new(),
            }),
        },
    );
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 2,
            command: Command::Pull {
                local_progress: false,
            },
        },
    );
    let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
    driver.input(
        value::Time::ZERO,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    driver.effects();
    Ok(driver.outstanding())
}

fn owners(dir: &Path, n: usize) -> Result<(usize, i64, usize), String> {
    let (store, mut entropy) = store(dir, &format!("owners-{n}"))?;
    let mut operations = Operations::default();
    let mut previous = 0;
    let mut stale = 0;
    let mut outstanding = 0;
    let before = HEAP.thread().live;
    for _ in 0..n {
        operations.discard();
        let mut driver = open(
            Arc::clone(&store),
            value::Entropy::new(entropy.read()),
            operations,
        )?;
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 1,
                command: Command::Identity,
            },
        );
        let socket =
            connected(&driver.effects()).ok_or("the replacement driver asked for no socket")?;
        if socket <= previous {
            return Err("a replacement driver reused an operation id".to_owned());
        }
        driver.input(
            value::Time::ZERO,
            Input::Connected {
                socket: previous,
                result: Ok(()),
            },
        );
        outstanding = outstanding.max(driver.outstanding());
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 2,
                command: Command::Close,
            },
        );
        if !driver.ended() {
            return Err("the retiring driver did not end".to_owned());
        }
        stale = driver.stale();
        operations = driver.retire();
        previous = socket;
    }
    Ok((outstanding, HEAP.thread().live - before, stale))
}

/// One gate line: `small` at `n`, `large` at `10n`, holding when `holds` does.
fn report(
    gate: &str,
    unit: &str,
    n: usize,
    small: i64,
    large: i64,
    bound: &str,
    holds: bool,
) -> bool {
    println!(
        "gate {{\"item\":\"L2\",\"gate\":\"{gate}\",\"unit\":\"{unit}\",\"n\":{n},\"m\":{},\"at\":{small},\"atM\":{large},\"bound\":\"{bound}\",\"pass\":{holds}}}",
        10 * n
    );
    holds
}

fn run(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (ops, live, blocks, stale) = sessions(dir, n)?;
    let (ops_m, live_m, blocks_m, stale_m) = sessions(dir, 10 * n)?;
    let mut held = true;
    held &= report(
        "sessions: outstanding",
        "operations",
        n,
        as_i64(ops),
        as_i64(ops_m),
        "equal",
        ops == ops_m,
    );
    held &= report(
        "sessions: resident",
        "driver live bytes",
        n,
        live,
        live_m,
        "<= 2x",
        live_m <= 2 * live.max(1),
    );
    held &= report(
        "sessions: a session",
        "allocations",
        n,
        as_i64(usize::try_from(blocks).unwrap_or(usize::MAX)),
        as_i64(usize::try_from(blocks_m).unwrap_or(usize::MAX)),
        "<= 2x",
        blocks_m <= 2 * blocks.max(1),
    );
    held &= report(
        "sessions: stale dropped",
        "completions",
        n,
        as_i64(stale),
        as_i64(stale_m),
        "one a session",
        stale == n && stale_m == 10 * n,
    );
    let (small, large) = (scope(dir, 1_000)?, scope(dir, 10_000)?);
    held &= report(
        "scope: outstanding",
        "operations",
        1_000,
        as_i64(small),
        as_i64(large),
        "equal",
        small == large,
    );
    let (ops, live, stale) = owners(dir, n)?;
    let (ops_m, live_m, stale_m) = owners(dir, 10 * n)?;
    held &= report(
        "owners: outstanding",
        "operations",
        n,
        as_i64(ops),
        as_i64(ops_m),
        "equal",
        ops == ops_m,
    );
    held &= report(
        "owners: resident",
        "table live bytes",
        n,
        live,
        live_m,
        "<= 2x",
        live_m <= 2 * live.max(1),
    );
    held &= report(
        "owners: stale dropped",
        "completions",
        n,
        as_i64(stale),
        as_i64(stale_m),
        "two a driver",
        stale == 2 * n && stale_m == 20 * n,
    );
    Ok(held)
}

fn as_i64(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn main() -> ExitCode {
    let dir = std::env::temp_dir().join(format!("remote-driver-{}", std::process::id()));
    let ran = run(&dir);
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            println!("driver: {error}");
            ExitCode::FAILURE
        }
    }
}
