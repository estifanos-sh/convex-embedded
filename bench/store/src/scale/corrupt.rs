//! `corrupt`: a segment block flipped after open, rot in a frame of the outbox with frames after
//! it, a torn tail, an arena record, store records their codec refuses (a document's stored
//! value, a document's fields past its creation time, a kept room frame, a revision snapshot that
//! is no object, a queued push's envelope, the count of sends, the replica record, the cached
//! identity state and one naming another partition, a table's hosted number met as a write reads it
//! and as a named id notes it, a forward record beside a call not forwarded, a document an index entry names gone, a search
//! index's heads gone, a file body whose runs cover fewer chunks than its size, a count of sends
//! past its range, a negative count of queued pushes, a push's frames keyed by no mutation id and
//! one whose header its codec refuses, a synced row's head holding its revision alone, a searched row's text that is no UTF-8, a vector whose
//! element is text in no UTF-8), an outbox header of another format and one whose two copies disagree on the
//! format, each with `n` and `10n` calls queued and as many applied (docs/spec/storage/end.md,
//! Corrupt and Torn; docs/spec/storage/outbox.md, Rot and Frozen: an outbox of another format
//! empties with the store, its queued calls not replayed).
use std::path::Path;
use std::rc::Rc;

use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::Edited;
use sequence::chunk::key::{El, Run};
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::op::{Landed, Op};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Span, Text};
use storage::held::Chars;

use super::store::{Flaw, Recovery, close_held, corrupt as probe, undecodable};

fn equal(
    item: &str,
    name: &str,
    unit: &str,
    n: u64,
    (small, large): (u64, u64),
    want: (u64, u64),
) -> bool {
    let pass = (small, large) == want;
    let bound = format!("= {} and {}", want.0, want.1);
    println!(
        "{}",
        super::gate(item, name, unit, (n, 10 * n), (small, large), &bound, pass)
    );
    pass
}

/// Each flaw: the calls queued, the flaw, its name, what the call that met it answers, the opens
/// to serve again, whether its queued calls are replayed, and whether the store opened emptied and
/// damage again refuses the open. A
/// flipped block is met only by a read the block cache does not serve: at 8 calls the segment is
/// one data block, which the open decodes and keeps, so the block row starts at 80, whose segment
/// spans blocks the open has not read.
type Case = (
    usize,
    Flaw,
    &'static str,
    Option<&'static str>,
    u64,
    bool,
    bool,
);

const CASES: [Case; 31] = [
    (8, Flaw::Frame, "frame", None, 1, true, true),
    (8, Flaw::Tail, "tail", None, 1, false, false),
    (8, Flaw::Format, "format", None, 1, false, true),
    (8, Flaw::Mixed, "mixed", None, 1, false, true),
    (
        8,
        Flaw::Arena,
        "arena",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Record,
        "record",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Fields,
        "fields",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Room,
        "room",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Snapshot,
        "snapshot",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Envelope,
        "envelope",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Sends,
        "sends",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Replica,
        "replica",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Identity,
        "identity",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Misidentified,
        "misidentified",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Hosted,
        "hosted",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Noted,
        "noted",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Forwarded,
        "forwarded",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unbodied,
        "unbodied",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Headless,
        "headless",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Runs,
        "runs",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unsent,
        "unsent",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Uncounted,
        "uncounted",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unkeyed,
        "unkeyed",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Misroomed,
        "misroomed",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unclocked,
        "unclocked",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unheadered,
        "unheadered",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unroomed,
        "unroomed",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Untexted,
        "untexted",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unvectored,
        "unvectored",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        8,
        Flaw::Unspelled,
        "unspelled",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
    (
        80,
        Flaw::Block,
        "block",
        Some("EMBEDDED_STORE_ENDED"),
        2,
        true,
        true,
    ),
];

/// A held text whose stored chunk names an incarnation its router does not rank ends the instance
/// where the held field is installed from it (docs/spec/storage/end.md, Corrupt).
fn followed() -> bool {
    let run = |inc| -> Run { Rc::from([El::inc(inc)].as_slice()) };
    let router = Router::new(vec![Entry {
        inc: 1,
        version: 0,
        chars: 1,
    }]);
    let stray = Chunk::new(2, Text::new(vec![Seg::new(run(2), 0, "x".to_owned())]));
    let installed = Chars::install(router, &[stray], Maps::default())
        .err()
        .map(|error| error.code());
    answered(
        "D5",
        "corrupt followed: a held chunk whose cell its router does not rank",
        installed,
        "EMBEDDED_STORE_ENDED",
    )
}

fn answered(item: &str, name: &str, answered: Option<&str>, want: &str) -> bool {
    let met = answered == Some(want);
    println!(
        "{}",
        super::gate(
            item,
            &format!("{name} answered {}", answered.unwrap_or("nothing")),
            "calls",
            (1, 1),
            (u64::from(met), u64::from(met)),
            "= 1",
            met
        )
    );
    met
}

/// The deployment door (docs/spec/sync/link.yaml, Failed): a followed record that does not fold
/// over a whole held text fails replication, and a re-key map with no entry is refused where it is
/// read, the store's (docs/spec/storage/end.md, Corrupt) as the deployment's.
fn door() -> Result<bool, String> {
    let run = |inc| -> Run { Rc::from([El::inc(inc)].as_slice()) };
    let router = Router::new(vec![Entry {
        inc: 1,
        version: 0,
        chars: 1,
    }]);
    let chunk = Chunk::new(1, Text::new(vec![Seg::new(run(1), 0, "x".to_owned())]));
    let mut chars = Chars::install(router.clone(), &[chunk], Maps::default())
        .map_err(|error| error.to_string())?;
    let records = [Landed {
        writer: sequence::Writer([0; sequence::WRITER]),
        index: 0,
        counter: 1,
        edits: vec![Edited {
            address: Vec::new(),
            ops: vec![Op::Mark {
                key: "bold".to_owned(),
                value: None,
                spans: vec![Span {
                    run: run(1),
                    off: 0,
                    len: 1,
                }],
            }],
        }],
        rank: None,
    }];
    let landed = Chars::install(router.clone(), &[], Maps::default())
        .map_err(|error| error.to_string())?
        .apply(
            &[(
                0,
                None,
                &[Op::Insert {
                    spans: vec![Span {
                        run: run(2),
                        off: 0,
                        len: 1,
                    }],
                    text: "y".to_owned(),
                }],
            )],
            Vec::new(),
            router,
            None,
        )
        .err()
        .map(|error| remote::RemoteError::from(error).code());
    let mut pass = answered(
        "D5",
        "door landed: a segment of an incarnation the landed router does not rank",
        landed,
        "EMBEDDED_REPLICATION",
    );
    let followed = chars
        .replay(&records, (&mut 1, 1))
        .err()
        .map(|error| remote::RemoteError::from(error).code());
    pass &= answered(
        "D5",
        "door followed: a record that does not fold over the held text",
        followed,
        "EMBEDDED_REPLICATION",
    );
    let empty = storage::held::mapped(&Map {
        inc: 1,
        at: 0,
        entries: Vec::new(),
    })
    .map_err(|error| error.to_string())?;
    let read = storage::held::unmapped(&empty)
        .err()
        .map(|error| error.code());
    pass &= answered(
        "D5",
        "door mapped: a re-key map with no entry",
        read,
        "EMBEDDED_STORE_ENDED",
    );
    Ok(pass)
}

/// The deployment door (docs/spec/sync/link.yaml, Failed): a started list whose head's index holds
/// no shelf fails replication before it is adopted.
fn started() -> Result<bool, String> {
    let router = Router::new(vec![Entry {
        inc: 1,
        version: 0,
        chars: 0,
    }]);
    let mut list =
        storage::held::Containers::empty(sequence::Kind::List(Box::new(sequence::Kind::Value)))
            .map_err(|error| error.to_string())?;
    let started = list
        .jump(
            vec![(
                Vec::new(),
                storage::held::Head {
                    router,
                    ..storage::held::Head::default()
                },
            )],
            None,
            true,
        )
        .err()
        .map(|error| remote::RemoteError::from(error).code());
    Ok(answered(
        "D5",
        "door started: a list's head whose index holds no shelf",
        started,
        "EMBEDDED_REPLICATION",
    ))
}

/// The peer door (docs/spec/errors/codes.yaml, PeerRefused): a frame's own write whose field row does
/// not decode is refused where the frame is decoded, never kept for a later read to meet as the
/// store's damage.
fn peered() -> bool {
    let named = |row: Vec<u8>| storage::room::Named {
        table: "notes".to_owned(),
        row: "row".to_owned(),
        field: "body".to_owned(),
        own: true,
        effect: storage::room::Effect::Reset,
        epoch: None,
        motion: storage::room::Motion::Stay,
        value: Some(storage::Value::Bytes(row)),
    };
    let decoded = |write: &storage::room::Named| {
        let mut out = value::Writer::new();
        write.encode(&mut out);
        let bytes = out.finish();
        storage::room::Named::decode(&mut value::Reader::new(&bytes)).is_ok()
    };
    let refused = !decoded(&named(vec![0xff; 3]));
    let row = sequence::fold::Row {
        writer: sequence::Writer([1; sequence::WRITER]),
        counter: 1,
        stamp: 0,
        frontier: sequence::fold::Frontier::default(),
        ops: Vec::new(),
    };
    let kept = decoded(&named(row.encode()));
    answered(
        "D5",
        "door peered: a frame's own write whose field row does not decode",
        (refused && kept).then_some("refused"),
        "refused",
    )
}

/// The peer door on a held record (docs/spec/sync/peers.yaml, Projected, Bounded): a frame's own
/// write holding neither a field row nor a held record, or a record whose framed rows do not
/// decode, is refused where the frame is decoded, never left for render to skip or meet as damage.
fn recorded() -> bool {
    let named = |value: storage::Value| storage::room::Named {
        table: "notes".to_owned(),
        row: "row".to_owned(),
        field: "body".to_owned(),
        own: true,
        effect: storage::room::Effect::Reset,
        epoch: None,
        motion: storage::room::Motion::Stay,
        value: Some(value),
    };
    let decoded = |write: &storage::room::Named| {
        let mut out = value::Writer::new();
        write.encode(&mut out);
        let bytes = out.finish();
        storage::room::Named::decode(&mut value::Reader::new(&bytes)).is_ok()
    };
    let record = |rows: Vec<u8>| {
        storage::Value::Array(vec![
            storage::Value::Bytes(vec![1; sequence::WRITER]),
            storage::Value::Int64(1),
            storage::Value::Bytes(rows),
            storage::Value::Null,
            storage::Value::Null,
        ])
    };
    let mut empty = value::Writer::new();
    empty.count(0);
    let refused = !decoded(&named(storage::Value::String("row".to_owned())))
        && !decoded(&named(record(vec![0xff; 3])));
    let kept = decoded(&named(record(empty.finish())));
    answered(
        "D5",
        "door recorded: a frame's own write holding no field row or a record whose rows do not decode",
        (refused && kept).then_some("refused"),
        "refused",
    )
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let mut pass = followed();
    pass &= door()?;
    pass &= started()?;
    pass &= peered();
    pass &= recorded();
    pass &= answered(
        "D5",
        "door contract: a member's frame no room message decodes refused its link",
        undecodable(dir).map_err(|error| error.to_string())?,
        "contract",
    );
    let held = |n: usize| match close_held(dir, n) {
        Ok(Some(held)) => Ok(held as u64),
        Ok(None) => Err("corrupt close: the close's write did not end the instance".to_owned()),
        Err(error) => Err(format!("corrupt close: {error}")),
    };
    pass &= super::none(
        "D5",
        "corrupt close: blocks the close holds after its instance ended and was freed",
        "blocks",
        100,
        held(100)?,
        held(1_000)?,
    );
    for (n, flaw, name, answered, opens, replayed, refused) in CASES {
        let run = |n: usize| -> Result<Recovery, String> {
            probe(dir, n, flaw).map_err(|error| format!("corrupt {name}: {error}"))
        };
        let (small, large) = (run(n)?, run(10 * n)?);
        let item = "D5";
        let size = n as u64;
        let ends = answered.is_some();
        let met = small.answered == answered
            && large.answered == answered
            && small.ended == ends
            && large.ended == ends;
        println!(
            "{}",
            super::gate(
                item,
                &format!(
                    "corrupt {name}: the call that met it answered {}{}",
                    answered.unwrap_or("nothing"),
                    if ends { " and ended the instance" } else { "" }
                ),
                "calls",
                (size, 10 * size),
                (u64::from(met), u64::from(met)),
                "= 1",
                met
            )
        );
        pass &= met;
        pass &= equal(
            item,
            &format!("corrupt {name}: opens to serve again"),
            "opens",
            size,
            (small.opens, large.opens),
            (opens, opens),
        );
        let held = if replayed { (size, 10 * size) } else { (0, 0) };
        pass &= equal(
            item,
            &format!("corrupt {name}: queued calls replayed"),
            "calls",
            size,
            (small.held, large.held),
            held,
        );
        pass &= super::none(
            item,
            &format!("corrupt {name}: applied calls replayed"),
            "calls",
            size,
            small.applied,
            large.applied,
        );
        let emptied = (u64::from(small.emptied), u64::from(large.emptied));
        let want = if refused { (1, 1) } else { (0, 0) };
        pass &= equal(
            item,
            &format!("corrupt {name}: the instance that served again opened emptied"),
            "opens",
            size,
            emptied,
            want,
        );
        let again = (u64::from(small.refused), u64::from(large.refused));
        let want = if refused { (1, 1) } else { (0, 0) };
        pass &= equal(
            item,
            &format!("corrupt {name}: damage again refuses the next open"),
            "refusals",
            size,
            again,
            want,
        );
    }
    Ok(pass)
}
