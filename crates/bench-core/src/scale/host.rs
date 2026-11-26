//! `host`: what a native host's loop allocates reading one turn's effects, counted
//! at `n` and `10n` effects and at `n` and `10n` rows in each answer. A turn's answers go on to the
//! application as the bytes they arrived in, so the loop's reading allocates only for the few
//! effects it performs itself, whatever the answers hold. A byte payload crossing the boundary is
//! copied once: the appended piece a call carries is read from its frame in place, and a reply's
//! pieces are written once into the buffer the platform owns. Then H7: a turn the platform cannot
//! take ends the store (docs/spec/storage/end.md, Turn), so a call it carried never hangs.

use std::process::ExitCode;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use std::ffi::c_void;

use binding::{
    CoreAnswer, CoreCall, CoreEffect, CoreInput, Failure, FetchRequest, Header, Reply, Upload,
};
use host::abi::c::{CemBuffer, CemPerformer, CemSlice, cem_buffer_free};
use host::{Host, Once, Performer, Turn};
use kernel::Outbox;
use value::{Message, Value, Writer};

use crate::HEAP;

const PERFORMED: u32 = 4;

fn turn(effects: u32, rows: usize) -> Vec<u8> {
    let mut outbox = Outbox::default();
    for call in 0..effects {
        outbox.settle(
            call + 1,
            CoreAnswer::Returned {
                value: Value::Array(
                    (0..rows)
                        .map(|row| Value::String(row.to_string()))
                        .collect(),
                )
                .encode(),
            },
        );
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
        outbox.settle(group + 1, CoreAnswer::Done);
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

/// Whether the platform hears its store fail once a flush settles in a turn it cannot take.
fn untaken(dir: &std::path::Path, refuses: bool) -> Result<bool, String> {
    let path = dir.join(if refuses {
        "refused.store"
    } else {
        "dropped.store"
    });
    std::fs::remove_dir_all(&path).ok();
    let (heard, hearing) = mpsc::channel();
    let (opened, opening) = mpsc::channel();
    Host::open(
        path.to_string_lossy().into_owned(),
        None,
        None,
        crate::KEY,
        Box::new(Untaken { refuses, heard }),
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
    let host = opening
        .recv_timeout(UNTAKEN_HANG)
        .map_err(|_| "the store never opened".to_owned())?
        .map_err(|failure| failure.message)?;
    host.give(vec![CoreInput::Flush { call: 0 }])
        .map_err(|failure| failure.message)?;
    let failed = loop {
        match hearing.recv_timeout(UNTAKEN_HANG) {
            Ok(Heard::Took) => {}
            Ok(Heard::Failed(failure)) => break Some(failure),
            Err(_) => break None,
        }
    };
    let (stopped, stopping) = mpsc::channel();
    host.close(Once::new(
        Box::new(move |closed| {
            stopped.send(closed).ok();
        }),
        || Ok(()),
    ));
    stopping.recv_timeout(UNTAKEN_HANG).ok();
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
    let dir = std::env::temp_dir().join("host-untaken");
    std::fs::create_dir_all(&dir).ok();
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
    if by_effects && by_rows && by_piece && by_reply && by_crossing && by_untaken {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
