//! `host`: what a native host's loop allocates reading one turn's effects, counted
//! at `n` and `10n` effects and at `n` and `10n` rows in each answer. A turn's answers go on to the
//! application as the bytes they arrived in, so the loop's reading allocates only for the few
//! effects it performs itself, whatever the answers hold. A byte payload crossing the boundary is
//! copied once: the appended piece a call carries is read from its frame in place, and a reply's
//! pieces are written once into the buffer the platform owns.

use std::process::ExitCode;

use std::ffi::c_void;

use binding::{CoreAnswer, CoreCall, CoreEffect, FetchRequest, Header, Reply, Upload};
use host::abi::c::{cem_buffer_free, CemBuffer, CemPerformer};
use host::{Performer, Turn};
use kernel::Outbox;
use value::{Message, Value, Writer};

use crate::HEAP;

const PERFORMED: u32 = 4;

fn turn(effects: u32, rows: usize) -> Vec<u8> {
    let mut outbox = Outbox::default();
    for call in 0..effects {
        outbox.settle(
            call + 1,
            CoreAnswer::Rejected {
                mutation_id: format!("{call:032x}"),
                error: Some("a refusal".to_owned()),
                data: Some(Value::Array(
                    (0..rows)
                        .map(|row| Value::String(row.to_string()))
                        .collect(),
                )),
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
extern "C" fn release(_: *mut c_void) {}

/// What the loop allocates handing one turn of `groups` groups to a platform through the C ABI:
/// reading the turn and crossing each effect, the platform's callbacks doing nothing.
fn crossing(groups: u32) -> Result<(u64, u64), String> {
    let reply = performed(groups);
    let mut table: Box<dyn Performer> = Box::new(CemPerformer {
        context: std::ptr::null_mut(),
        perform: handed,
        app: handed,
        release,
    });
    let (usage, read) = HEAP.measure(|| {
        let turn = Turn::read(reply)?;
        table.perform(turn);
        Ok::<(), binding::Failure>(())
    });
    read.map_err(|failure| failure.message)?;
    Ok((usage.blocks, usage.allocated))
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
    if by_effects && by_rows && by_piece && by_reply && by_crossing {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
