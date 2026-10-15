//! The v2 engine's parity driver (`arch/architecture-v2.md` §11 G14), the Rust half of
//! `packages/embedded/bench/walker/v2.ts`: a trace's transactions are typed by `writers` devices
//! in turn, each a record resolved on its device's `B` (its canonical copy with its in-flight
//! records folded), and the sequencer places a device's oldest record at the head whenever it
//! holds `k` in flight, after which that device learns the head. Every entry's canonical ops, the
//! head's view root and every device's convergence are printed as one JSON line per trace.

use std::collections::VecDeque;
use std::time::Instant;

use sequence::v2::{
    Edit, EditForm, Hashes, Layer, Memory, Mint, Op, OpForm, Page, Placing, Tag, Text, TextEdit,
    TextOp, FOLD,
};
use sequence::{Change, Writer};
use serde_json::{json, Value as Json};

/// FNV-1a over 32 bits, as the TypeScript half computes it.
struct Fnv(u32);

impl Fnv {
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u32::from(*byte);
            self.0 = self.0.wrapping_mul(0x0100_0193);
        }
    }
}

/// A record as its device pushed it.
struct Rec {
    base: u64,
    edits: Vec<TextEdit>,
}

struct Entry {
    writer: usize,
    rec: Rec,
    ops: Vec<TextOp>,
}

/// One device: its canonical copy of the field, the head seq it holds, and its records in flight.
struct Device {
    nodes: Memory,
    text: Text,
    mint: Mint,
    writer: Writer,
    known: u64,
    inflight: VecDeque<Rec>,
}

impl Device {
    fn pin(&self) -> u64 {
        self.inflight
            .iter()
            .map(|rec| rec.base)
            .fold(self.known, u64::min)
    }
}

struct Race {
    nodes: Memory,
    text: Text,
    entries: Vec<Entry>,
    devices: Vec<Device>,
    k: usize,
    parted: u64,
}

fn encode(op: &TextOp) -> Vec<u8> {
    Op {
        container: 0,
        form: OpForm::Text(op.clone()),
    }
    .encode()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        for nibble in [byte >> 4, byte & 0xf] {
            out.push(char::from(b"0123456789abcdef"[usize::from(nibble)]));
        }
    }
    out
}

impl Race {
    fn new(writers: usize, k: usize) -> Self {
        Self {
            nodes: Memory::new(),
            text: Text::new(0),
            entries: Vec::new(),
            devices: (0..writers)
                .map(|at| {
                    let writer = Writer::replica(&format!("w{at}"));
                    Device {
                        nodes: Memory::new(),
                        text: Text::new(0),
                        mint: Mint::new(writer, 0),
                        writer,
                        known: 0,
                        inflight: VecDeque::new(),
                    }
                })
                .collect(),
            k,
            parted: 0,
        }
    }

    /// Device `w` types `patches` as one record.
    fn author(&mut self, w: usize, patches: &[Json]) -> Result<(), String> {
        let device = &mut self.devices[w];
        let mut nodes = Layer::new(&device.nodes, FOLD);
        let mut text = device.text.clone();
        for (at, rec) in device.inflight.iter().enumerate() {
            let mut op = 0u32;
            for edit in &rec.edits {
                let placing = Placing {
                    writer: device.writer,
                    base: rec.base,
                    seq: FOLD + at as u64,
                    own: true,
                    names: false,
                };
                text.place(&mut nodes, edit, &placing, &mut op)
                    .map_err(|error| error.to_string())?;
            }
        }
        let mut len = text.view.weight();
        let mut changes = Vec::new();
        for patch in patches {
            let index = patch[0].as_u64().ok_or("a patch index")?;
            let remove = patch[1].as_u64().ok_or("a patch removal")?;
            let insert = patch[2].as_str().ok_or("a patch insertion")?;
            let pos = index.min(len);
            let del = remove.min(len - pos);
            if del > 0 {
                changes.push(Change::Delete {
                    rank: u32::try_from(pos).map_err(|error| error.to_string())?,
                    len: u32::try_from(del).map_err(|error| error.to_string())?,
                });
                len -= del;
            }
            if !insert.is_empty() {
                changes.push(Change::Insert {
                    rank: u32::try_from(pos).map_err(|error| error.to_string())?,
                    text: insert.to_owned(),
                });
                len += insert.chars().count() as u64;
            }
        }
        if changes.is_empty() {
            return Ok(());
        }
        let placing = Placing {
            writer: device.writer,
            base: device.known,
            seq: FOLD + device.inflight.len() as u64,
            own: true,
            names: false,
        };
        let edits = text
            .resolve(&mut nodes, &changes, &placing, &mut device.mint)
            .map_err(|error| error.to_string())?;
        if edits.is_empty() {
            return Ok(());
        }
        let base = device.known;
        device.inflight.push_back(Rec { base, edits });
        while self.devices[w].inflight.len() >= self.k {
            self.place(w)?;
        }
        Ok(())
    }

    /// The sequencer places device `w`'s oldest record at the head; the device then learns it.
    fn place(&mut self, w: usize) -> Result<(), String> {
        let Some(rec) = self.devices[w].inflight.pop_front() else {
            return Ok(());
        };
        let seq = self.entries.len() as u64 + 1;
        self.nodes.stamp(seq);
        let writer = self.devices[w].writer;
        let mut op = 0u32;
        let mut ops = Vec::new();
        for edit in &rec.edits {
            let placing = Placing {
                writer,
                base: rec.base,
                seq,
                own: true,
                names: true,
            };
            for placed in self
                .text
                .place(&mut self.nodes, edit, &placing, &mut op)
                .map_err(|error| error.to_string())?
            {
                ops.push(placed.op);
            }
        }
        self.entries.push(Entry {
            writer: w,
            rec,
            ops,
        });
        self.learn(w)?;
        let pin = self.devices[w].pin();
        self.text
            .expire(&mut self.nodes, writer, pin)
            .map_err(|error| error.to_string())?;
        self.nodes.collect(seq);
        Ok(())
    }

    /// Device `w` applies every entry up to the head: its own by placing them, as the head did.
    fn learn(&mut self, w: usize) -> Result<(), String> {
        let device = &mut self.devices[w];
        while device.known < self.entries.len() as u64 {
            let seq = device.known + 1;
            let entry =
                &self.entries[usize::try_from(seq - 1).map_err(|error| error.to_string())?];
            device.nodes.stamp(seq);
            if entry.writer == w {
                let mut op = 0u32;
                let mut ops = Vec::new();
                for edit in &entry.rec.edits {
                    let placing = Placing {
                        writer: device.writer,
                        base: entry.rec.base,
                        seq,
                        own: true,
                        names: true,
                    };
                    for placed in device
                        .text
                        .place(&mut device.nodes, edit, &placing, &mut op)
                        .map_err(|error| error.to_string())?
                    {
                        ops.push(placed.op);
                    }
                }
                if ops.iter().map(encode).ne(entry.ops.iter().map(encode)) {
                    self.parted += 1;
                }
            } else {
                for (index, op) in entry.ops.iter().enumerate() {
                    let tag = Tag::new(
                        seq,
                        u32::try_from(index).map_err(|error| error.to_string())?,
                    );
                    device
                        .text
                        .apply(&mut device.nodes, op, tag, None)
                        .map_err(|error| error.to_string())?;
                }
            }
            device.known = seq;
        }
        let pin = device.pin();
        device
            .text
            .expire(&mut device.nodes, device.writer, pin)
            .map_err(|error| error.to_string())?;
        device.nodes.collect(device.known);
        Ok(())
    }

    /// Place every record still in flight, writer by writer in turn, then let every device learn.
    fn drain(&mut self) -> Result<(), String> {
        loop {
            let mut any = false;
            for w in 0..self.devices.len() {
                if !self.devices[w].inflight.is_empty() {
                    self.place(w)?;
                    any = true;
                }
            }
            if !any {
                break;
            }
        }
        for w in 0..self.devices.len() {
            self.learn(w)?;
        }
        Ok(())
    }
}

/// Replay the trace at `path` and answer its line.
pub(super) fn replay(path: &str, writers: usize, k: usize) -> Result<Json, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let loaded: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    let txns = loaded["txns"].as_array().ok_or("a trace's transactions")?;
    let started = Instant::now();
    let mut race = Race::new(writers, k);
    for (at, txn) in txns.iter().enumerate() {
        let patches = txn["patches"].as_array().ok_or("a transaction's patches")?;
        race.author(at % writers, patches)?;
    }
    race.drain()?;
    let ms = started.elapsed().as_secs_f64() * 1e3;
    let mut digest = Fnv(0x811c_9dc5);
    let mut edits = Fnv(0x811c_9dc5);
    let mut ops = 0u64;
    for entry in &race.entries {
        for op in &entry.ops {
            digest.bytes(&encode(op));
            ops += 1;
        }
        digest.bytes(&[0xff]);
        for edit in &entry.rec.edits {
            let mut out = value::Writer::new();
            Edit {
                container: 0,
                form: EditForm::Text(edit.clone()),
            }
            .write(&mut out);
            edits.bytes(&out.finish());
        }
        edits.bytes(&[0xff]);
    }
    let head = race
        .text
        .render(&race.nodes)
        .map_err(|error| error.to_string())?;
    let root = hex(&race
        .text
        .root(&mut race.nodes, &mut Hashes::default())
        .map_err(|error| error.to_string())?);
    let mut pages = Fnv(0x811c_9dc5);
    let mut listed = Vec::new();
    race.text
        .order
        .nodes(&race.nodes, &mut listed)
        .map_err(|error| error.to_string())?;
    race.text
        .view
        .nodes(&race.nodes, &mut listed)
        .map_err(|error| error.to_string())?;
    for (_, page) in &listed {
        pages.bytes(&match &**page {
            Page::Order(page) => page.encode(),
            Page::View(page) => page.encode(),
        });
    }
    let mut converged = 0;
    for device in &mut race.devices {
        let rendered = device
            .text
            .render(&device.nodes)
            .map_err(|error| error.to_string())?;
        let reached = hex(&device
            .text
            .root(&mut device.nodes, &mut Hashes::default())
            .map_err(|error| error.to_string())?);
        if rendered == head && reached == root {
            converged += 1;
        }
    }
    let mut rendered = Fnv(0x811c_9dc5);
    rendered.bytes(head.as_bytes());
    Ok(json!({
        "trace": path,
        "writers": writers,
        "k": k,
        "records": race.entries.len(),
        "ops": ops,
        "digest": digest.0,
        "edits": edits.0,
        "text": rendered.0,
        "root": root,
        "pages": pages.0,
        "parted": race.parted,
        "converged": format!("{converged}/{writers}"),
        "ms": ms,
    }))
}
