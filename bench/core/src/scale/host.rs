//! `host`: what a native host's loop allocates reading one turn's effects, counted
//! at `n` and `10n` effects and at `n` and `10n` rows in each answer. A turn's answers go on to the
//! application as the bytes they arrived in, so the loop's reading allocates only for the few
//! effects it performs itself, whatever the answers hold. A byte payload crossing the boundary is
//! copied once: the appended piece a call carries is read from its frame in place, and a reply's
//! pieces are written once into the buffer the platform owns. Then H7: a turn the platform cannot
//! take ends the store (docs/spec/storage/end.md, Turn), so a call it carried never hangs. Then H8: a
//! resolve the core refuses by its form (a key that is not 32 bytes, an address cut short) is
//! refused alone and traced, the store serving the flushes after it
//! (docs/spec/runtime/kernel.yaml, Broken). Then H9: a read the platform fails once, in each
//! transaction in turn that a browse and two flushes begin, ends no store: the step it failed is
//! owed again, read once more, and both flushes settle; failed in the owed turn too, it ends the
//! store `EMBEDDED_STORAGE` (docs/spec/storage/end.md, Failed; docs/spec/runtime/kernel.yaml,
//! Broken). Then H10: a C entrypoint that panics answers `EMBEDDED_INVARIANT`, never
//! `EMBEDDED_STORE_ENDED` (docs/spec/errors/codes.yaml, Bridged).

use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use std::ffi::c_void;

use binding::{
    CoreAnswer, CoreCall, CoreEffect, CoreInput, Failure, FetchRequest, Header, Reply, Upload,
};
use host::abi::c::{CemBuffer, CemPerformer, CemPlacement, CemSlice, cem_buffer_free, cem_place};
use host::{Host, Once, Performer, Settled, Turn};
use kernel::Outbox;
use value::{Message, Value, Writer};

use crate::HEAP;

use crate::scale::scratch;

const PERFORMED: u32 = 4;

fn turn(effects: u32, rows: usize) -> Vec<u8> {
    let mut outbox = Outbox::default();
    for call in 0..effects {
        outbox.effect(&CoreEffect::Settle {
            call: call + 1,
            answer: CoreAnswer::Returned {
                value: Value::Array(
                    (0..rows)
                        .map(|row| Value::String(row.to_string()))
                        .collect(),
                )
                .encode(),
            },
        });
    }
    for socket in 0..PERFORMED {
        outbox.effect(&CoreEffect::Send {
            socket,
            message: "ping".to_owned(),
        });
    }
    let mut out = Writer::new();
    out.byte(0);
    out.bool(false);
    out.bool(false);
    out.raw(&outbox.release());
    out.finish()
}

fn cost(effects: u32, rows: usize) -> Result<i64, String> {
    let reply = turn(effects, rows);
    let (usage, read) = HEAP.measure(|| Turn::read(reply));
    read.map_err(|failure| Reply::failed(&failure).len().to_string())?;
    Ok(i64::try_from(usage.blocks).unwrap_or(i64::MAX))
}

fn append(size: usize) -> Vec<u8> {
    binding::store_transfer_append(7, &vec![0xAB; size])
}

fn decode(size: usize) -> Result<i64, String> {
    let request = append(size);
    let (usage, call) = HEAP.measure(|| CoreCall::decode(&request));
    call.map_err(|refusal| format!("{refusal:?}"))?;
    Ok(i64::try_from(usage.allocated).unwrap_or(i64::MAX))
}

fn reply(size: usize) -> i64 {
    let message = Message {
        bytes: vec![1; 16],
        place: 8,
        pieces: vec![vec![0xCD; size]],
    };
    let mut buffer = vec![0; message.len()];
    let (usage, ()) = HEAP.measure(|| {
        message.write_to(&mut buffer);
    });
    i64::try_from(usage.allocated).unwrap_or(i64::MAX)
}

/// Each effect a platform performs, once, and one settlement the application takes.
fn performed(groups: u32) -> Vec<u8> {
    let mut outbox = Outbox::default();
    for group in 0..groups {
        let socket = group;
        let op = group;
        outbox.effect(&CoreEffect::Connect {
            socket,
            url: "wss://example.convex.cloud/api/1.0/sync".to_owned(),
            convex_client_header: "embedded-0.0.0".to_owned(),
        });
        outbox.effect(&CoreEffect::Send {
            socket,
            message: "{\"type\":\"ModifyQuerySet\"}".to_owned(),
        });
        outbox.effect(&CoreEffect::Close { socket });
        outbox.effect(&CoreEffect::Auth {
            op,
            provider: 1,
            force_refresh_token: false,
        });
        outbox.effect(&CoreEffect::Upload {
            op,
            upload: Upload {
                size: 1024,
                content_type: Some("text/plain".to_owned()),
                upload_url: "https://example.convex.cloud/upload".to_owned(),
            },
        });
        outbox.effect(&CoreEffect::Download {
            op,
            url: "https://example.convex.cloud/file".to_owned(),
            chunk: 0,
        });
        outbox.effect(&CoreEffect::Cancel { op });
        outbox.effect(&CoreEffect::Fetch {
            op,
            request: FetchRequest {
                url: "https://example.com/".to_owned(),
                method: "POST".to_owned(),
                headers: (0..4)
                    .map(|at| Header {
                        name: format!("x-{at}"),
                        value: "v".to_owned(),
                    })
                    .collect(),
                body: Some(vec![7; 32]),
            },
        });
        outbox.effect(&CoreEffect::Settle {
            call: group + 1,
            answer: CoreAnswer::Done,
        });
    }
    let mut out = Writer::new();
    out.byte(0);
    out.bool(false);
    out.bool(false);
    out.raw(&outbox.release());
    out.finish()
}

const EFFECTS_PER_GROUP: u64 = 9;

extern "C" fn handed(_: *mut c_void, buffer: CemBuffer) {
    // SAFETY: the library handed this buffer over, and it is freed once.
    unsafe { cem_buffer_free(buffer) };
}
extern "C" fn lent(_: *mut c_void, _: CemSlice) {}
extern "C" fn release(_: *mut c_void) {}

/// What the loop allocates handing one turn of `groups` groups to a platform through the C ABI:
/// reading the turn and crossing each effect, the platform's callbacks doing nothing.
fn crossing(groups: u32) -> Result<(u64, u64), String> {
    let reply = performed(groups);
    let mut table: Box<dyn Performer> = Box::new(CemPerformer {
        context: std::ptr::null_mut(),
        perform: lent,
        app: handed,
        release,
    });
    let (usage, read) = HEAP.measure(|| {
        let turn = Turn::read(reply)?;
        table.perform(turn)
    });
    read.map_err(|failure| failure.message)?;
    Ok((usage.blocks, usage.allocated))
}

enum Heard {
    Took,
    Failed(Failure),
}

/// A platform that cannot take a turn: refusing it as the JNI does, or dropping it as it did before.
struct Untaken {
    refuses: bool,
    heard: Sender<Heard>,
}

impl Performer for Untaken {
    fn perform(&mut self, _turn: Turn) -> Result<(), Failure> {
        self.heard.send(Heard::Took).ok();
        if self.refuses {
            Err(Failure::coded(
                "EMBEDDED_RUNTIME",
                "the application refused the turn",
            ))
        } else {
            Ok(())
        }
    }

    fn failed(&mut self, failure: &Failure) {
        self.heard.send(Heard::Failed(failure.clone())).ok();
    }
}

const UNTAKEN_HANG: Duration = Duration::from_secs(10);

/// A store at `path` whose turns `performer` takes.
fn open(path: &std::path::Path, performer: Box<dyn Performer>) -> Result<Host, String> {
    std::fs::remove_dir_all(path).ok();
    let (opened, opening) = mpsc::channel();
    Host::open(
        path.to_string_lossy().into_owned(),
        None,
        None,
        crate::KEY,
        performer,
        Once::new(
            Box::new(move |host| {
                opened.send(host).ok();
            }),
            || {
                Err(Failure::coded(
                    "EMBEDDED_STORE_ENDED",
                    "the open was dropped",
                ))
            },
        ),
    );
    opening
        .recv_timeout(UNTAKEN_HANG)
        .map_err(|_| "the store never opened".to_owned())?
        .map_err(|failure| failure.message)
}

/// What the store answered `ask`, none when it never did.
fn asked(ask: impl FnOnce(Settled<()>)) -> Option<Result<(), Failure>> {
    let (told, telling) = mpsc::channel();
    ask(Once::new(
        Box::new(move |done| {
            told.send(done).ok();
        }),
        || Ok(()),
    ));
    telling.recv_timeout(UNTAKEN_HANG).ok()
}

fn close(host: Host) {
    asked(|stopped| host.close(stopped));
}

/// Waits out the turn that takes what `host` was given, and the turn after it: the loop takes a
/// suspend only after the turn of the inputs before it, and a resume runs the next at once
/// (docs/spec/runtime/host.yaml, Loop).
fn turned(host: Host) {
    asked(|suspended| host.suspend(suspended));
    asked(|resumed| host.resume(resumed));
}

/// Whether the platform hears its store fail once a flush settles in a turn it cannot take.
fn untaken(dir: &std::path::Path, refuses: bool) -> Result<bool, String> {
    let path = dir.join(if refuses {
        "refused.store"
    } else {
        "dropped.store"
    });
    let (heard, hearing) = mpsc::channel();
    let host = open(&path, Box::new(Untaken { refuses, heard }))?;
    host.give(vec![CoreInput::Flush { call: 0 }])
        .map_err(|failure| failure.message)?;
    let failed = loop {
        match hearing.recv_timeout(UNTAKEN_HANG) {
            Ok(Heard::Took) => {}
            Ok(Heard::Failed(failure)) => break Some(failure),
            Err(_) => break None,
        }
    };
    close(host);
    println!(
        "H7 host: a flush whose turn the platform {}: {}",
        if refuses { "refused" } else { "dropped" },
        failed.as_ref().map_or_else(
            || "nothing answered it (hung)".to_owned(),
            |failure| format!(
                "the store failed {}",
                failure.code.as_deref().unwrap_or("untyped")
            ),
        ),
    );
    Ok(failed.is_some())
}

enum Served {
    Settled(u32),
    Traced(String),
    Failed(Failure),
}

/// A platform that takes every turn, telling the calls it settled and the spans it traced.
struct Taken {
    heard: Sender<Served>,
}

impl Performer for Taken {
    fn perform(&mut self, turn: Turn) -> Result<(), Failure> {
        let Some(reply) = turn.reply() else {
            return Ok(());
        };
        let heard = &self.heard;
        Reply::decode(&reply, &mut |input| {
            input.bool()?;
            if input.bool()? {
                input.f64()?;
            }
            while !input.rest().is_empty() {
                match CoreEffect::decode(input)? {
                    CoreEffect::Settle {
                        call,
                        answer: CoreAnswer::Done,
                    } => {
                        heard.send(Served::Settled(call)).ok();
                    }
                    CoreEffect::Trace { span, .. } => {
                        heard.send(Served::Traced(span)).ok();
                    }
                    CoreEffect::Settle {
                        answer: CoreAnswer::Failed { failure },
                        ..
                    } => {
                        heard.send(Served::Failed(failure)).ok();
                    }
                    _ => {}
                }
            }
            Ok(())
        })
    }

    fn failed(&mut self, failure: &Failure) {
        self.heard.send(Served::Failed(failure.clone())).ok();
    }
}

const FLUSHES: [u32; 2] = [7, 8];

/// Whether a store handed a resolve of `key` at `addresses` serves the flushes after it, each
/// behind a resolve of a key it does not want, and traces the resolve exactly when `refused`.
fn resolved(
    dir: &std::path::Path,
    name: &str,
    (key, addresses): (Vec<u8>, Vec<u8>),
    refused: bool,
) -> Result<bool, String> {
    let (heard, hearing) = mpsc::channel();
    let host = open(
        &dir.join(format!("{}.store", name.replace(' ', "-"))),
        Box::new(Taken { heard }),
    )?;
    host.give(vec![CoreInput::Found { key, addresses }])
        .map_err(|failure| failure.message)?;
    turned(host);
    turned(host);
    let mut settled = 0;
    let mut traced = Vec::new();
    let mut failed = None;
    'flushes: for call in FLUSHES {
        let given = host
            .give(vec![CoreInput::Found {
                key: vec![9; 32],
                addresses: Vec::new(),
            }])
            .and_then(|_| host.give(vec![CoreInput::Flush { call }]));
        if given.is_err() {
            break;
        }
        loop {
            match hearing.recv_timeout(UNTAKEN_HANG) {
                Ok(Served::Settled(done)) if done == call => {
                    settled += 1;
                    break;
                }
                Ok(Served::Settled(_)) => {}
                Ok(Served::Traced(span)) => traced.push(span),
                Ok(Served::Failed(failure)) => {
                    failed = Some(failure);
                    break 'flushes;
                }
                Err(_) => break 'flushes,
            }
        }
        turned(host);
    }
    close(host);
    for heard in hearing.try_iter() {
        match heard {
            Served::Failed(failure) => failed = Some(failure),
            Served::Traced(span) => traced.push(span),
            Served::Settled(_) => {}
        }
    }
    let spans: &[&str] = if refused { &["peers.found"] } else { &[] };
    let pass = failed.is_none() && settled == FLUSHES.len() && traced == spans;
    println!(
        "H8 host: a resolve of {name}: {}, {settled} of {} flushes after it settled, traced [{}]: {}",
        failed.as_ref().map_or_else(
            || "the store served on".to_owned(),
            |failure| format!(
                "the store failed {}",
                failure.code.as_deref().unwrap_or("untyped")
            ),
        ),
        FLUSHES.len(),
        traced.join(", "),
        if pass { "pass" } else { "RED" },
    );
    Ok(pass)
}

/// What a store came to that was handed two flushes, the transaction `at` begun after its open's
/// turns failing once as a read the platform failed: the flushes settled, the failure that ended
/// it, and the transactions it began.
fn unread(
    dir: &std::path::Path,
    first: &dyn Fn() -> CoreInput<'static>,
    at: Option<(u64, u64)>,
) -> Result<(usize, Option<Failure>, u64), String> {
    let (heard, hearing) = mpsc::channel();
    let host = open(&dir.join("unread.store"), Box::new(Taken { heard }))?;
    turned(host);
    turned(host);
    let arm = |armed| {
        *storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = armed;
    };
    let before = storage::TRANSACTIONS.load(Ordering::Relaxed);
    arm(at);
    let mut settled = 0;
    let mut failed = None;
    let mut first = Some(first());
    'flushes: for call in FLUSHES {
        let inputs = first
            .take()
            .into_iter()
            .chain([CoreInput::Flush { call }])
            .collect();
        if host.give(inputs).is_err() {
            break;
        }
        loop {
            match hearing.recv_timeout(UNREAD_HANG) {
                Ok(Served::Settled(done)) if done == call => {
                    settled += 1;
                    break;
                }
                Ok(Served::Settled(_) | Served::Traced(_)) => {}
                Ok(Served::Failed(failure)) => {
                    failed = Some(failure);
                    break 'flushes;
                }
                Err(_) => break 'flushes,
            }
        }
    }
    arm(None);
    turned(host);
    turned(host);
    let began = storage::TRANSACTIONS.load(Ordering::Relaxed) - before;
    close(host);
    for heard in hearing.try_iter() {
        if let Served::Failed(failure) = heard {
            failed = Some(failure);
        }
    }
    Ok((settled, failed, began))
}

const UNREAD_HANG: Duration = Duration::from_secs(2);

/// Whether a store whose browse fails its one read serves on, both flushes settled, and reads
/// for that browse once more, and ends only where the read fails in the turn it was owed to too.
fn unreads(
    dir: &std::path::Path,
    name: &str,
    first: &dyn Fn() -> CoreInput<'static>,
) -> Result<bool, String> {
    let (settled, failed, began) = unread(dir, first, None)?;
    if settled != FLUSHES.len() || failed.is_some() || began == 0 {
        return Err(format!(
            "{name} and two flushes with no read failed began {began} transactions, settled {settled} and ended {}",
            failed
                .and_then(|failure| failure.code)
                .as_deref()
                .unwrap_or("no store")
        ));
    }
    let mut ended = Vec::new();
    let mut hung = Vec::new();
    let mut unowed = Vec::new();
    for at in 0..began {
        let (settled, failed, again) = unread(dir, first, Some((at, 1)))?;
        match failed {
            Some(failure) => ended.push(format!(
                "{at} {}",
                failure.code.as_deref().unwrap_or("untyped")
            )),
            None if settled != FLUSHES.len() => hung.push(at.to_string()),
            None if again != began + 1 => unowed.push(format!("{at} began {again}")),
            None => {}
        }
    }
    let (_, every, _) = unread(dir, first, Some((0, u64::MAX)))?;
    let every = every.and_then(|failure| failure.code);
    let pass = ended.is_empty()
        && hung.is_empty()
        && unowed.is_empty()
        && every.as_deref() == Some("EMBEDDED_STORAGE");
    println!(
        "H9 host: one failed read in each of {began} transactions of {name} and two flushes: the store ended at [{}], a flush never settled at [{}], the read was not owed once more at [{}]; every read failed: {}: {}",
        ended.join(", "),
        hung.join(", "),
        unowed.join(", "),
        every.as_deref().unwrap_or("the store served on"),
        if pass { "pass" } else { "RED" },
    );
    Ok(pass)
}

/// Whether each malformed resolve is refused alone, and a whole one of an unwanted key ignored.
fn resolves(dir: &std::path::Path) -> Result<bool, String> {
    let mut held = true;
    for (name, resolve, refused) in [
        ("a 31-byte key", (vec![7; 31], vec![0; 18]), true),
        ("a cut address", (vec![7; 32], vec![0; 17]), true),
        (
            "a whole key it does not want",
            (vec![7; 32], vec![0; 18]),
            false,
        ),
    ] {
        held &= resolved(dir, name, resolve, refused)?;
    }
    Ok(held)
}

extern "C" fn placed(context: *mut c_void, _: *const CemPlacement, buffer: CemBuffer) {
    // SAFETY: `panicked_place` lends its cell for the call, which settles before it returns.
    let answered = unsafe { &*context.cast::<Mutex<Option<String>>>() };
    let text = if buffer.len == 0 {
        String::new()
    } else {
        // SAFETY: the library handed this buffer over, `len` bytes long.
        String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(buffer.ptr, buffer.len) })
            .into_owned()
    };
    *answered.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
    // SAFETY: the library handed this buffer over, and it is freed once.
    unsafe { cem_buffer_free(buffer) };
}

/// H10: `cem_place` handed more files than memory holds panics inside its unwind guard, and its
/// answer, dropped by the unwind, is `EMBEDDED_INVARIANT` as `cem_call`'s is.
fn panicked_place() -> bool {
    let answered = Mutex::new(None::<String>);
    // SAFETY: every pointer outlives the call, which settles before it returns: the panic unwinds
    // inside it, and `files` is never read past the count's allocation.
    unsafe {
        cem_place(
            c"host-panicked".as_ptr(),
            std::ptr::null(),
            usize::MAX,
            c"origin".as_ptr(),
            std::ptr::null_mut(),
            (&raw const answered).cast_mut().cast(),
            placed,
        );
    }
    let answer = answered
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .unwrap_or_default();
    let held = answer.contains("EMBEDDED_INVARIANT");
    println!(
        "H10 host: a cem_place that panics answers {}: {}",
        if answer.is_empty() {
            "nothing"
        } else {
            &answer
        },
        if held { "held" } else { "red" }
    );
    held
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a per-effect average for the report"
)]
pub(crate) fn run() -> ExitCode {
    let n = 1_000_u32;
    let counts = (cost(n, 8), cost(10 * n, 8));
    let rows = (cost(100, n as usize), cost(100, 10 * n as usize));
    let (Ok(small), Ok(large), Ok(few), Ok(many)) = (counts.0, counts.1, rows.0, rows.1) else {
        eprintln!("the host loop refused a turn the core could write");
        return ExitCode::FAILURE;
    };
    let by_effects = super::flat(
        "H4",
        "host: allocations by effects",
        "blocks",
        u64::from(n),
        small.unsigned_abs(),
        large.unsigned_abs(),
    );
    let by_rows = super::flat(
        "H4",
        "host: allocations by answer rows",
        "blocks",
        u64::from(n),
        few.unsigned_abs(),
        many.unsigned_abs(),
    );
    let size = 1 << 20;
    let (Ok(piece), Ok(pieces)) = (decode(size), decode(10 * size)) else {
        eprintln!("the core refused an append the table encoded");
        return ExitCode::FAILURE;
    };
    let by_piece = super::flat(
        "H5",
        "host: bytes allocated reading an appended piece",
        "bytes",
        size as u64,
        piece.unsigned_abs(),
        pieces.unsigned_abs(),
    );
    let by_reply = super::flat(
        "H5",
        "host: bytes allocated writing a reply's pieces",
        "bytes",
        size as u64,
        reply(size).unsigned_abs(),
        reply(10 * size).unsigned_abs(),
    );
    let groups = 100_u32;
    let (Ok((few_blocks, few_bytes)), Ok((many_blocks, many_bytes))) =
        (crossing(groups), crossing(10 * groups))
    else {
        eprintln!("the host loop refused a turn of performed effects");
        return ExitCode::FAILURE;
    };
    let effects = u64::from(groups) * EFFECTS_PER_GROUP;
    println!(
        "H6 host: crossing per effect: {:.2} blocks, {:.1} bytes at {effects} effects; {:.2} blocks, {:.1} bytes at {} effects",
        few_blocks as f64 / effects as f64,
        few_bytes as f64 / effects as f64,
        many_blocks as f64 / (10 * effects) as f64,
        many_bytes as f64 / (10 * effects) as f64,
        10 * effects,
    );
    let by_crossing = super::flat(
        "H6",
        "host: allocations crossing performed effects",
        "blocks",
        effects,
        few_blocks,
        many_blocks / 10,
    );
    let dir = scratch(None, "host-untaken");
    std::fs::create_dir_all(&*dir).ok();
    let (Ok(dropped), Ok(refused)) = (untaken(&dir, false), untaken(&dir, true)) else {
        eprintln!("the untaken store never opened");
        return ExitCode::FAILURE;
    };
    let by_untaken = refused;
    if dropped {
        println!(
            "H7 host: a dropped turn was answered, so the refused case is no longer the only way out"
        );
    }
    let by_served = match resolves(&dir)
        .and_then(|held| Ok(unreads(&dir, "a browse", &|| CoreInput::Browsed)? && held))
    {
        Ok(held) => held,
        Err(error) => {
            eprintln!("the store handed a resolve or failed a read: {error}");
            return ExitCode::FAILURE;
        }
    };
    let by_host = panicked_place() && by_untaken && by_served;
    if by_effects && by_rows && by_piece && by_reply && by_crossing && by_host {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
