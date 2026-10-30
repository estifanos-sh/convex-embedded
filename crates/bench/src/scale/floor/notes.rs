//! The notes demo's operations as its apps run them (`demos/notes/swift/Notes`): the list of
//! documents a page of 32 at a time and the pins beside it, a note opened as its five watches.

use std::path::{Path, PathBuf};
use std::time::Instant;

use binding::{CallKind, CoreAnswer, CoreInput, RemoteOptions};
use value::{Object, Value};

use super::played::{Played, SEED, WORDS};
use super::profile::Profile;
use super::trace;
use super::{label, Device, Run, Sample, Until};
use crate::HEAP;

use super::super::device::request;

/// Opens a core over a store directory: the device, and what its open cost.
type Open<'a> = dyn Fn(&Path) -> Result<(Box<dyn Device>, Sample), String> + 'a;

const LIST: u32 = 1;
const PINS: u32 = 2;
const READ: u32 = 10;
const BLOCKS: u32 = 12;

fn object(fields: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (name, value) in fields {
        object.insert(name, value);
    }
    Value::Object(object)
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn paging(items: f64, cursor: Value) -> Value {
    object(vec![
        ("numItems", Value::Float64(items)),
        ("cursor", cursor),
    ])
}

fn watch(watch: u32, name: &str, args: &Value) -> CoreInput<'static> {
    CoreInput::Watch {
        watch,
        provider: 0,
        request: request(CallKind::Query, name, args),
        hosted: true,
    }
}

fn call(call: u32, name: &str, args: &Value) -> CoreInput<'static> {
    CoreInput::Call {
        call,
        request: request(CallKind::Mutation, name, args),
    }
}

/// What replication starts with: the played deployment, jobs run here, the device online.
fn start(device: &mut dyn Device) -> Vec<CoreInput<'static>> {
    let call = device.next();
    vec![
        CoreInput::Jobs { local: true },
        CoreInput::Start {
            call,
            options: RemoteOptions {
                url: "http://127.0.0.1:9".to_owned(),
                convex_client_header: None,
                schema_hash: String::new(),
                module_graph_hash: String::new(),
                contract_id: storage::CURRENT_WIRE_CONTRACT_ID.to_owned(),
            },
        },
        CoreInput::Network { online: true },
    ]
}

fn install(device: &mut dyn Device, played: &mut Played, root: &str) -> Result<Sample, String> {
    let call = device.next();
    let sample = device.run(
        played,
        vec![CoreInput::Install {
            call,
            root: root.to_owned(),
            files: Vec::new(),
            icu: None,
            key: None,
            cache: None,
        }],
        &[Until::Settled(call)],
    )?;
    match device.settled(call) {
        Some(CoreAnswer::Done) | None => Ok(sample),
        Some(other) => Err(format!("install answered {other:?}")),
    }
}

/// A store holding the deployment's `n` documents, as a device that scrolled through them all
/// holds them: each run of 64 disclosed by a query of its own, held by a store closed with its
/// pages, so a reopen holds every row and watches none of them.
pub(super) fn seed(run: &mut Run, root: &str) -> Result<(PathBuf, Played), String> {
    let image = run.dir.join("image");
    std::fs::remove_dir_all(&image).ok();
    let (driver, _) = super::kernel::Driver::open(&image.join("store"))?;
    let mut device: Box<dyn Device> = Box::new(driver);
    let device = device.as_mut();
    let mut played = Played::holding(run.n, run.blocks);
    install(device, &mut played, root)?;
    let inputs = start(device);
    device.run(&mut played, inputs, &[])?;
    let chunks = usize::try_from(run.n).unwrap_or(0).div_ceil(SEED);
    for first in (0..chunks).step_by(32) {
        let watches: Vec<u32> = (first..chunks.min(first + 32))
            .map(|at| 1_000 + u32::try_from(at).unwrap_or(0))
            .collect();
        let inputs = watches
            .iter()
            .map(|at| {
                watch(
                    *at,
                    "documents:read",
                    &object(vec![("prefix", text(&format!("seed-{}", at - 1_000)))]),
                )
            })
            .collect();
        let until: Vec<Until> = watches.iter().map(|at| Until::Landed(*at)).collect();
        device.run(&mut played, inputs, &until)?;
    }
    let call = device.next();
    device.run(
        &mut played,
        vec![CoreInput::Close { call }],
        &[Until::Settled(call)],
    )?;
    Ok((image, played))
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::remove_dir_all(to).ok();
    let copied = std::process::Command::new("cp")
        .arg("-R")
        .arg(from)
        .arg(to)
        .status()
        .map_err(|error| error.to_string())?;
    if copied.success() {
        Ok(())
    } else {
        Err(format!("cp {} {} failed", from.display(), to.display()))
    }
}

/// The value bytes `bytes` hold, decoded as a host decodes a published answer, timed.
fn decoded(bytes: &[u8]) -> Result<(Sample, Value), String> {
    let started = Instant::now();
    let (usage, value) = HEAP.measure(|| Value::decode(bytes));
    let spent = started.elapsed();
    let value = value.map_err(|_| "a published answer is no value".to_owned())?;
    Ok((
        Sample {
            latency: spent,
            total: spent,
            blocks: usage.blocks,
            allocated: usage.allocated,
            out: bytes.len() as u64,
            turns: 1,
            ..Sample::default()
        },
        value,
    ))
}

/// One cold open of a device over `store`: the store, the pack, the list's first run and its
/// publish, each a row under `named`.
fn cold(
    run: &mut Run,
    open: &Open<'_>,
    store: &Path,
    root: &str,
    named: &str,
    mut played: Played,
) -> Result<(Box<dyn Device>, Played), String> {
    Profile::label(label(&format!("{named}: store open")));
    let (mut device, opened) = open(store)?;
    run.table.add(&format!("{named}: store open"), &opened);
    Profile::label(label(&format!("{named}: pack load and install")));
    let installed = install(device.as_mut(), &mut played, root)?;
    run.table
        .add(&format!("{named}: pack load and install"), &installed);
    Profile::label(label(&format!("{named}: first run (list landed)")));
    let mut inputs = start(device.as_mut());
    inputs.push(watch(
        LIST,
        "documents:list",
        &object(vec![("paginationOpts", paging(32.0, Value::Null))]),
    ));
    inputs.push(watch(PINS, "local/pins:pinned", &object(Vec::new())));
    let first = device.run(&mut played, inputs, &[Until::Landed(LIST)])?;
    run.table
        .add(&format!("{named}: first run (list landed)"), &first);
    Profile::label(label(&format!("{named}: publish (host decodes the page)")));
    let page = device
        .published(LIST)
        .ok_or("the list landed no answer")?
        .to_vec();
    let (decode, _) = decoded(&page)?;
    run.table.add(
        &format!("{named}: publish (host decodes the page)"),
        &decode,
    );
    Profile::label(0);
    Ok((device, played))
}

/// `rounds` cold opens of the held `image` on the kernel, each part's wall time, allocations and
/// counted work printed as one `launch` line, in the order a native host launches: the store open
/// (the directory's file opens and names syncs), the install given with replication's start, and
/// the first run of the list and pins the app then watches, to the list landed (its watch runs and
/// turns). Each round reopens the store a session that watched the list and pins left, as an app
/// relaunches.
#[expect(clippy::cast_precision_loss, reason = "bytes printed in KiB")]
pub(super) fn launch(run: &Run, root: &str, image: &Path, seeded: &Played) -> Result<(), String> {
    let listed = run.dir.join("listed");
    copy(image, &listed)?;
    let mut before = seeded.clone();
    relaunch(&listed, root, &mut before)?;
    for round in 0..run.rounds {
        let dir = run.dir.join(format!("launch-{round}"));
        copy(&listed, &dir)?;
        let mut played = before.clone();
        let launched = relaunch(&dir, root, &mut played)?;
        std::fs::remove_dir_all(&dir).ok();
        let (opened, installed, first) = (&launched.opened, &launched.installed, &launched.first);
        println!(
            "launch {{\"round\":{round},\"openMs\":{:.4},\"opens\":{},\"namesSyncs\":{},\"openAllocs\":{},\"installMs\":{:.4},\"installAllocs\":{},\"installKiB\":{:.1},\"firstMs\":{:.4},\"firstIdleMs\":{:.4},\"firstAllocs\":{},\"runs\":{},\"turns\":{},\"publishes\":{},\"storeOps\":{}}}",
            opened.latency.as_secs_f64() * 1e3,
            launched.opens,
            launched.syncs,
            opened.blocks,
            installed.latency.as_secs_f64() * 1e3,
            installed.blocks,
            installed.allocated as f64 / 1024.0,
            first.latency.as_secs_f64() * 1e3,
            first.total.as_secs_f64() * 1e3,
            first.blocks,
            launched.runs,
            first.turns,
            first.publishes,
            first.reads,
        );
    }
    Ok(())
}

/// What one launch cost, part by part.
struct Launched {
    opened: Sample,
    opens: u64,
    syncs: u64,
    installed: Sample,
    first: Sample,
    runs: u64,
}

/// A launch of the store under `dir` to its list landed, then its close.
fn relaunch(dir: &Path, root: &str, played: &mut Played) -> Result<Launched, String> {
    let directory = lsm::counted::DIRECTORY.read();
    let (mut driver, opened) = super::kernel::Driver::open(&dir.join("store"))?;
    let (opens, syncs) = lsm::counted::DIRECTORY.read();
    let call = driver.next();
    let mut inputs = vec![CoreInput::Install {
        call,
        root: root.to_owned(),
        files: Vec::new(),
        icu: None,
        key: None,
        cache: None,
    }];
    inputs.extend(start(&mut driver));
    let installed = driver.run(played, inputs, &[Until::Settled(call)])?;
    let runs = driver.runs();
    let inputs = vec![
        watch(
            LIST,
            "documents:list",
            &object(vec![("paginationOpts", paging(32.0, Value::Null))]),
        ),
        watch(PINS, "local/pins:pinned", &object(Vec::new())),
    ];
    let first = driver.run(played, inputs, &[Until::Landed(LIST)])?;
    let runs = driver.runs() - runs;
    let call = driver.next();
    driver.run(
        played,
        vec![CoreInput::Close { call }],
        &[Until::Settled(call)],
    )?;
    Ok(Launched {
        opened,
        opens: opens - directory.0,
        syncs: syncs - directory.1,
        installed,
        first,
        runs,
    })
}

/// Every operation, measured over devices `open` makes: cold opens of the seeded `image` and of
/// a fresh store, then a session on the last held one.
pub(super) fn session(
    run: &mut Run,
    root: &str,
    image: &Path,
    seeded: &Played,
    open: &Open<'_>,
) -> Result<(), String> {
    let colds = run.rounds.clamp(1, 5);
    let mut kept = None;
    for round in 0..colds {
        let dir = run.dir.join(format!("held-{round}"));
        copy(image, &dir)?;
        let opened = cold(
            run,
            open,
            &dir.join("store"),
            root,
            "cold open, store held",
            seeded.clone(),
        )?;
        kept = Some(opened);
    }
    for round in 0..colds {
        let dir = run.dir.join(format!("fresh-{round}"));
        std::fs::remove_dir_all(&dir).ok();
        cold(
            run,
            open,
            &dir.join("store"),
            root,
            "cold open, store fresh",
            Played::holding(run.n, run.blocks),
        )?;
    }
    let (mut device, mut played) = kept.ok_or("no cold open ran")?;
    operations(run, device.as_mut(), &mut played)?;
    let call = device.next();
    device.run(
        &mut played,
        vec![CoreInput::Close { call }],
        &[Until::Settled(call)],
    )?;
    Ok(())
}

/// The five watches the app opens a note with.
fn note(id: &str, first: u32) -> Vec<CoreInput<'static>> {
    let named = || object(vec![("id", text(id))]);
    vec![
        watch(first, "documents:read", &named()),
        watch(first + 1, "documents:outline", &named()),
        watch(
            first + 2,
            "documents:blocks",
            &object(vec![
                ("id", text(id)),
                ("paginationOpts", paging(64.0, Value::Null)),
            ]),
        ),
        watch(first + 3, "meta:get", &named()),
        watch(first + 4, "review:get", &named()),
    ]
}

fn landed(first: u32) -> Vec<Until> {
    (first..first + 5).map(Until::Landed).collect()
}

fn unwatch(device: &mut dyn Device, played: &mut Played, watches: &[u32]) -> Result<(), String> {
    let inputs = watches
        .iter()
        .map(|watch| CoreInput::Unwatch { watch: *watch })
        .collect();
    device.run(played, inputs, &[]).map(|_| ())
}

fn measured(
    run: &mut Run,
    operation: &str,
    measure: &mut dyn FnMut() -> Result<Sample, String>,
) -> Result<(), String> {
    Profile::label(label(operation));
    let traced = trace::enabled() && operation.contains("keystroke");
    if traced {
        trace::arm();
    }
    let sample = measure();
    if traced {
        let marks = trace::disarm();
        run.traced
            .entry(operation.to_owned())
            .or_default()
            .push(marks);
    }
    Profile::label(0);
    run.table.add(operation, &sample?);
    Ok(())
}

/// The continue cursor of the page a watch last answered.
fn cursor(device: &dyn Device, watch: u32) -> Result<Value, String> {
    let page = Value::decode(device.published(watch).ok_or("a page answered nothing")?)
        .map_err(|_| "a page is no value".to_owned())?;
    page.get("continueCursor")
        .cloned()
        .ok_or_else(|| "a page has no continueCursor".to_owned())
}

/// Every page of the note's blocks after the first watched, as an app scrolled to its end.
fn scrolled(device: &mut dyn Device, played: &mut Played, id: &str) -> Result<(), String> {
    let mut last = BLOCKS;
    for page in 0u32.. {
        let answer = Value::decode(device.published(last).ok_or("a page answered nothing")?)
            .map_err(|_| "a page is no value".to_owned())?;
        if answer.get("isDone") != Some(&Value::Boolean(false)) {
            return Ok(());
        }
        let after = cursor(device, last)?;
        last = 3_000 + page;
        let args = object(vec![
            ("id", text(id)),
            ("paginationOpts", paging(64.0, after)),
        ]);
        device.run(
            played,
            vec![watch(last, "documents:blocks", &args)],
            &[Until::Landed(last)],
        )?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "the session's operations, in the order the app runs them"
)]
fn operations(run: &mut Run, device: &mut dyn Device, played: &mut Played) -> Result<(), String> {
    let rounds = run.rounds;
    let listed: Vec<String> = played
        .docs
        .iter()
        .take(32)
        .map(|doc| doc.id.clone())
        .collect();
    for round in 0..rounds {
        let id = &listed[1 + round % (listed.len() - 1)];
        let first = 100 + u32::try_from(round).unwrap_or(0) * 5;
        measured(run, "open a note (5 watches landed)", &mut || {
            device.run(played, note(id, first), &landed(first))
        })?;
        unwatch(device, played, &(first..first + 5).collect::<Vec<_>>())?;
    }
    let id = listed[0].clone();
    device.run(played, note(&id, READ), &landed(READ))?;
    scrolled(device, played, &id)?;
    let mut shown = String::new();
    for round in 0..rounds {
        let next = format!(
            "{shown}{}",
            char::from(b'a' + u8::try_from(round % 26).unwrap_or(0))
        );
        let called = device.next();
        let args = object(vec![
            ("id", text(&id)),
            ("base", text(&shown)),
            ("next", text(&next)),
        ]);
        measured(run, "title keystroke (documents:editTitle)", &mut || {
            device.run(
                played,
                vec![call(called, "documents:editTitle", &args)],
                &[Until::Settled(called), Until::Landed(READ)],
            )
        })?;
        device.settled(called);
        shown = next;
    }
    let block = played
        .block(&id)
        .map(str::to_owned)
        .ok_or("the played deployment holds no block of the note")?;
    let mut body = String::new();
    for round in 0..rounds {
        let next = format!(
            "{body}{}",
            char::from(b'a' + u8::try_from(round % 26).unwrap_or(0))
        );
        let called = device.next();
        let args = object(vec![
            ("id", text(&block)),
            ("text", text(&next)),
            ("base", text(&body)),
        ]);
        measured(run, "body keystroke (blocks:type)", &mut || {
            device.run(
                played,
                vec![call(called, "blocks:type", &args)],
                &[Until::Settled(called), Until::Landed(BLOCKS)],
            )
        })?;
        device.settled(called);
        body = next;
    }
    for round in 0..rounds {
        let watched = 1_000 + u32::try_from(round).unwrap_or(0);
        let args = object(vec![
            ("query", text(WORDS[round % WORDS.len()])),
            ("paginationOpts", paging(32.0, Value::Null)),
        ]);
        measured(run, "search (documents:search landed)", &mut || {
            device.run(
                played,
                vec![watch(watched, "documents:search", &args)],
                &[Until::Landed(watched)],
            )
        })?;
        unwatch(device, played, &[watched])?;
    }
    let mut after = cursor(device, LIST)?;
    let pages = rounds.min(usize::try_from(run.n / 32).unwrap_or(0).saturating_sub(1));
    for round in 0..pages {
        let watched = 2_000 + u32::try_from(round).unwrap_or(0);
        let args = object(vec![("paginationOpts", paging(32.0, after.clone()))]);
        measured(run, "a list page (next page landed)", &mut || {
            device.run(
                played,
                vec![watch(watched, "documents:list", &args)],
                &[Until::Landed(watched)],
            )
        })?;
        after = cursor(device, watched)?;
    }
    for round in 0..rounds {
        let frame = played
            .edit(5 + round % 20)
            .ok_or("no held page lists the edited document")?;
        measured(run, "remote change applied (list answered)", &mut || {
            device.run(played, vec![frame.clone()], &[Until::Landed(LIST)])
        })?;
    }
    Ok(())
}

pub(super) struct Held {
    pub(super) live: i64,
    pub(super) parts: Vec<(&'static str, i64)>,
}

impl Held {
    pub(super) fn freed(&self) -> i64 {
        self.parts.iter().map(|(_, bytes)| bytes).sum()
    }
}

const PARTS: [(&str, kernel::Part); 17] = [
    ("answers", kernel::Part::Answers),
    ("fan", kernel::Part::Fan),
    ("retained", kernel::Part::Retained),
    ("edits", kernel::Part::Edits),
    ("reads", kernel::Part::Reads),
    ("readers", kernel::Part::Readers),
    ("described", kernel::Part::Described),
    ("scope", kernel::Part::Scope),
    ("hosts", kernel::Part::Hosts),
    ("watched", kernel::Part::Watched),
    ("handlers", kernel::Part::Handlers),
    (
        "remote rows",
        kernel::Part::Remote(remote::driver::Part::Rows),
    ),
    (
        "remote feeds",
        kernel::Part::Remote(remote::driver::Part::Feeds),
    ),
    (
        "remote sync",
        kernel::Part::Remote(remote::driver::Part::Client),
    ),
    (
        "remote scope",
        kernel::Part::Remote(remote::driver::Part::Scope),
    ),
    ("client", kernel::Part::Client),
    ("kernel rest", kernel::Part::Rest),
];

pub(super) fn held(
    run: &Run,
    root: &str,
    image: &Path,
    seeded: &Played,
    count: usize,
) -> Result<Held, String> {
    let dir = run.dir.join(format!("held-{count}"));
    copy(image, &dir)?;
    let (mut driver, _) = super::kernel::Driver::open(&dir.join("store"))?;
    let mut played = seeded.clone();
    install(&mut driver, &mut played, root)?;
    let mut inputs = start(&mut driver);
    inputs.push(watch(
        LIST,
        "documents:list",
        &object(vec![("paginationOpts", paging(32.0, Value::Null))]),
    ));
    inputs.push(watch(PINS, "local/pins:pinned", &object(Vec::new())));
    driver.run(&mut played, inputs, &[Until::Landed(LIST)])?;
    let ids: Vec<String> = played
        .docs
        .iter()
        .take(count)
        .map(|doc| doc.id.clone())
        .collect();
    if ids.len() < count {
        return Err(format!("{count} notes held of {} documents", ids.len()));
    }
    let before = HEAP.thread().live;
    let engine = driver.store_held();
    for (at, id) in ids.iter().enumerate() {
        let first = 100 + u32::try_from(at).unwrap_or(0) * 5;
        driver.run(&mut played, note(id, first), &landed(first))?;
    }
    let live = HEAP.thread().live - before;
    let engine = driver.store_held() - engine;
    let mut parts: Vec<(&'static str, i64)> = PARTS
        .iter()
        .map(|(name, part)| (*name, driver.shed(*part)))
        .collect();
    let end = driver.end();
    parts.push(("store engine", engine));
    parts.push(("store rest, calls and identity", end - engine));
    drop(played);
    std::fs::remove_dir_all(&dir).ok();
    Ok(Held { live, parts })
}
