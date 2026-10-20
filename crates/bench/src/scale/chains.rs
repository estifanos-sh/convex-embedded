//! G9, counted on the v2 engine: a pinned chain of 0, 10², 10³ and 10⁴ dropped tombstone runs
//! after one item; a placement's pass over it (absent from a record standing past the drop) and the
//! `named` raise over its gap each walk a number of nodes flat in the chain's length, at most two a
//! level of height.

use sequence::v2::{Frame, Lazy, OpForm, Tag, Text, TextOp};
use sequence::{Id, Writer};

fn writer(index: u64) -> Writer {
    Writer::replica(&format!("gates writer-{index}"))
}

fn order_height(text: &Text) -> u64 {
    u64::from(text.order.height())
}

/// G9 for one chain length: the walks, and the order tree's height.
fn chain(len: u64) -> Result<(u64, u64, u64), String> {
    let mut text = Text::new(0);
    let base = writer(0);
    let mut seq = 0u64;
    let mut apply = |text: &mut Text, op: TextOp| -> Result<(), String> {
        seq += 1;
        text.apply(&OpForm::Text(op), Tag::new(seq, 0), None)
            .map_err(|error| error.to_string())
    };
    let first = Id {
        writer: base,
        clock: 0,
    };
    apply(
        &mut text,
        TextOp::Insert {
            left: None,
            first,
            text: "a".repeat(1000),
        },
    )?;
    let anchor = first.add(499);
    // The chain: `len` runs, each its own placement, right after the anchor, all deleted.
    let mut chained = Vec::new();
    for at in 0..len {
        let id = Id {
            writer: writer(1 + at % 2),
            clock: at,
        };
        apply(
            &mut text,
            TextOp::Insert {
                left: Some(anchor),
                first: id,
                text: "x".to_owned(),
            },
        )?;
        chained.push(id);
    }
    for id in &chained {
        apply(
            &mut text,
            TextOp::Delete(sequence::v2::Interval {
                first: *id,
                last: *id,
            }),
        )?;
    }
    seq += 1;
    for id in &chained {
        text.order
            .drop_run(id, 1, seq)
            .map_err(|error| error.to_string())?;
    }
    let spot = text
        .order
        .locate(&anchor)
        .map_err(|error| error.to_string())?
        .ok_or("no anchor")?;
    let from = spot.total + 1;
    let frame =
        Frame::new(&text.order, base, &text.overrides).map_err(|error| error.to_string())?;
    let before = text.order.reads();
    let through = frame
        .present(&text.order, from, seq)
        .map_err(|error| error.to_string())?;
    let read = text.order.reads() - before;
    if through != from + len {
        return Err(format!(
            "read-through landed at {through}, not {}",
            from + len
        ));
    }
    let before = text.order.reads();
    seq += 1;
    text.order
        .tag(
            from,
            from + len.max(1),
            Lazy {
                named: seq,
                ..Lazy::default()
            },
        )
        .map_err(|error| error.to_string())?;
    let raise = text.order.reads() - before;
    Ok((read, raise, order_height(&text)))
}

pub(crate) fn chains() -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let (read0, raise0, h0) = chain(0)?;
    out.push(format!(
        "g9 chain=0 read-through={read0} named-raise={raise0} order-height={h0}"
    ));
    let mut walked = Vec::new();
    let mut pass = true;
    for len in [100u64, 1_000, 10_000] {
        let (read, raise, h) = chain(len)?;
        let slack = 2 * h.saturating_sub(h0);
        walked.push(read);
        pass &= read <= 2 * h && raise <= 2 * h;
        // G9: flat in the chain's length, at most two nodes a level of height. Beside it, the
        // length-0 walk plus 2·Δh and the one leaf more a walk past a chain reads when the chain
        // ends in the leaf after the anchor's, as any chain longer than a leaf's room does.
        out.push(format!(
            "g9 chain={len} read-through={read} named-raise={raise} order-height={h} bound(2 a level)={} pass={} length-0+2dh+1={} within={}",
            2 * h,
            read <= 2 * h && raise <= 2 * h,
            read0 + slack + 1,
            read <= read0 + slack + 1 && raise <= raise0 + slack + 1
        ));
    }
    out.push(super::gate(
        "G9",
        "chains",
        "nodes a read through a chain walks",
        (1_000, 10_000),
        (
            walked.get(1).copied().unwrap_or(0),
            walked.get(2).copied().unwrap_or(0),
        ),
        "<= 2 a level of height",
        pass,
    ));
    Ok(out)
}
