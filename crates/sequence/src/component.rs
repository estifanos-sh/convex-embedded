//! docs/engineering/shape.yaml, Engines

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use value::{Reader, Value, Writer as Bytes};

use crate::chunk::codec::Chunk;
use crate::chunk::fold::kept::Residue;
use crate::chunk::fold::{Content, assign, kind_at};
use crate::chunk::key::{Author, Minter, Who};
use crate::chunk::op::Row;
use crate::chunk::router::Router;
use crate::fold::{
    Before, By, Counter, Field, Finish, Finished, Housed, Part, Ran, Recorded, Seek, Settled,
    Splice, Stop,
};
use crate::{
    Address, Applied, Bound, Doc, DocId, Docs, Edited, Error, Fold, Found, Judged, Kind, Rank,
    Refused,
};

const CORRECT: u8 = 8;
const ASSIGN: u8 = 13;
const WRITE: u8 = 14;
const RENDER: u8 = 15;
const LAID: u8 = 16;

const WHOLE: u8 = 0;
const SHOWN: u8 = 2;

const FOLDED: u8 = 0;
const UNLENT: u8 = 1;
const UNNAMED: u8 = 2;
const UNREAD: u8 = 3;

const ANSWERED: u8 = 0;
const INVARIANT: u8 = 1;
const LIMITED: u8 = 2;
const INVALID: u8 = 3;

/// docs/spec/principles.yaml, Typed
#[cfg(target_family = "wasm")]
mod heap {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicBool, Ordering};

    static FULL: AtomicBool = AtomicBool::new(false);

    struct Heap;

    fn marked(at: *mut u8) -> *mut u8 {
        if at.is_null() {
            FULL.store(true, Ordering::Relaxed);
        }
        at
    }

    // SAFETY: docs/spec/principles.yaml, Typed
    unsafe impl GlobalAlloc for Heap {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: docs/spec/principles.yaml, Typed
            marked(unsafe { System.alloc(layout) })
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            // SAFETY: docs/spec/principles.yaml, Typed
            marked(unsafe { System.alloc_zeroed(layout) })
        }

        unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            // SAFETY: docs/spec/principles.yaml, Typed
            marked(unsafe { System.realloc(at, layout, size) })
        }

        unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
            // SAFETY: docs/spec/principles.yaml, Typed
            unsafe { System.dealloc(at, layout) }
        }
    }

    #[global_allocator]
    static HEAP: Heap = Heap;

    #[unsafe(no_mangle)]
    pub(super) extern "C" fn full() -> u32 {
        u32::from(FULL.load(Ordering::Relaxed))
    }
}

#[derive(Default)]
struct Instance {
    buffer: Vec<u8>,
}

thread_local! {
    static INSTANCE: RefCell<Instance> = RefCell::new(Instance::default());
}

#[unsafe(no_mangle)]
pub extern "C" fn room(len: usize) -> *mut u8 {
    INSTANCE.with_borrow_mut(|instance| {
        instance.buffer.clear();
        instance.buffer.resize(len, 0);
        instance.buffer.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn call() -> *const u8 {
    INSTANCE.with_borrow_mut(|instance| {
        let input = std::mem::take(&mut instance.buffer);
        let mut answer = match answered(&input) {
            Ok(answer) => answer,
            Err(error) => failed(
                &error,
                matches!(input.first(), Some(&(CORRECT | RENDER | ASSIGN))),
            ),
        };
        let length = u32::try_from(answer.len()).unwrap_or(u32::MAX);
        answer.splice(0..0, length.to_le_bytes());
        instance.buffer = answer;
        instance.buffer.as_ptr()
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(error: &Error, corrected: bool) -> Vec<u8> {
    let mut out = Bytes::new();
    out.byte(match error {
        Error::Limit(_) => LIMITED,
        Error::Invalid(_) if corrected => INVALID,
        _ => INVARIANT,
    });
    out.str(&error.to_string());
    out.finish()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unknown() -> Error {
    Error::invalid("a call the engine does not answer")
}

fn answered(input: &[u8]) -> Result<Vec<u8>, Error> {
    let mut reader = Reader::new(input);
    let verb = reader.byte()?;
    let mut out = Bytes::new();
    out.byte(ANSWERED);
    match verb {
        CORRECT => corrected(&mut reader, &mut out)?,
        WRITE => write(&mut reader, &mut out)?,
        RENDER => render(&mut reader, &mut out)?,
        LAID => laid(&mut reader, &mut out)?,
        ASSIGN => {
            let kind = kind(&mut reader)?;
            assign(&kind, &Value::read(&mut reader)?)?.write(&mut out);
        }
        _ => return Err(unknown()),
    }
    Ok(out.finish())
}

fn kind(reader: &mut Reader<'_>) -> Result<Kind, Error> {
    Ok(match reader.byte()? {
        0 => Kind::Value,
        1 => Kind::Text,
        2 => Kind::Rich,
        3 => Kind::List(Box::new(kind(reader)?)),
        4 => Kind::Tree(Box::new(kind(reader)?)),
        5 => {
            let count = reader.count()?;
            let mut fields = Vec::with_capacity(count.min(1024));
            for _ in 0..count {
                let name = reader.str()?;
                fields.push((name, kind(reader)?));
            }
            Kind::Map(fields)
        }
        6 => Kind::Set,
        7 => Kind::Count,
        8 => Kind::Cell,
        _ => return Err(unknown()),
    })
}

/// docs/spec/sync/peers.yaml, Indexed
enum Unlisted {
    Unlent,
    /// docs/spec/sync/peers.yaml, Indexed
    MapsAbsent,
}

/// docs/spec/principles.yaml, Cost
struct Handed<'k> {
    kind: &'k Kind,
    docs: BTreeMap<(Address, DocId), Option<Vec<u8>>>,
    unlisted: Unlisted,
}

impl<'k> Handed<'k> {
    fn read(kind: &'k Kind, reader: &mut Reader<'_>) -> Result<Self, Error> {
        let unlisted = if reader.bool()? {
            Unlisted::MapsAbsent
        } else {
            Unlisted::Unlent
        };
        let mut docs = BTreeMap::new();
        for _ in 0..reader.count()? {
            let at = address(reader)?;
            let id = doc_id(reader)?;
            let bytes = reader.bool()?.then(|| reader.bytes()).transpose()?;
            docs.insert((at, id), bytes);
        }
        Ok(Self {
            kind,
            docs,
            unlisted,
        })
    }
}

impl Docs for Handed<'_> {
    fn get(&mut self, at: &Address, id: DocId) -> Result<Found, Error> {
        Ok(match self.docs.get(&(at.clone(), id)) {
            None => match (&self.unlisted, id) {
                (Unlisted::MapsAbsent, DocId::Map(_)) => Found::Absent,
                (Unlisted::Unlent | Unlisted::MapsAbsent, _) => Found::Unlent,
            },
            Some(None) => Found::Absent,
            Some(Some(bytes)) => {
                let content = Content::of(kind_at(self.kind, &at.spelled())?)?;
                Found::Held(Rc::new(Doc::decode(id, content, bytes)?))
            }
        })
    }
}

fn address(reader: &mut Reader<'_>) -> Result<Address, Error> {
    let count = reader.count()?;
    let mut spelled = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        spelled.push(reader.str()?);
    }
    Address::decode(&spelled)
}

fn spelled(out: &mut Bytes, keys: &[String]) {
    out.count(keys.len());
    for key in keys {
        out.str(key);
    }
}

fn doc_id(reader: &mut Reader<'_>) -> Result<DocId, Error> {
    Ok(match reader.byte()? {
        0 => DocId::Router,
        1 => DocId::Index,
        2 => DocId::Directory,
        3 => DocId::Valued,
        4 => DocId::Chunk(reader.u32()?),
        5 => DocId::Ids(reader.u32()?),
        6 => DocId::Slots(reader.u32()?),
        7 => DocId::Values(reader.u32()?),
        8 => DocId::Map(reader.u32()?),
        _ => return Err(unknown()),
    })
}

fn named_doc(out: &mut Bytes, at: &Address, id: DocId) {
    spelled(out, &at.spelled());
    doc_tag(out, id);
}

fn doc_tag(out: &mut Bytes, id: DocId) {
    let (tag, number) = match id {
        DocId::Router => (0, None),
        DocId::Index => (1, None),
        DocId::Directory => (2, None),
        DocId::Valued => (3, None),
        DocId::Chunk(inc) => (4, Some(inc)),
        DocId::Ids(number) => (5, Some(number)),
        DocId::Slots(number) => (6, Some(number)),
        DocId::Values(number) => (7, Some(number)),
        DocId::Map(inc) => (8, Some(inc)),
    };
    out.byte(tag);
    if let Some(number) = number {
        out.u32(number);
    }
}

fn size(reader: &mut Reader<'_>) -> Result<usize, Error> {
    Ok(usize::try_from(reader.u32()?).unwrap_or(usize::MAX))
}

/// docs/spec/fields/log.yaml, Bounded
struct Record {
    own: u32,
    rank: Option<Rank>,
    judged: Judged,
    rows: Vec<Edited>,
}

impl Record {
    fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        let own = reader.u32()?;
        let rank = reader.bool()?.then(|| Rank::read(reader)).transpose()?;
        let judge = reader.byte()?;
        let limit = reader.bool()?.then(|| reader.i64()).transpose()?;
        let judged = match judge {
            0 => Judged::None,
            1 => Judged::Bytes { limit },
            2 => Judged::Held { limit },
            3 => Judged::Admit {
                tie: reader.u64()?,
                limit,
            },
            4 => Judged::Adopt { tie: reader.u64()? },
            _ => return Err(unknown()),
        };
        let count = reader.count()?;
        let mut rows = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let keys = reader.count()?;
            let mut address = Vec::with_capacity(keys.min(64));
            for _ in 0..keys {
                address.push(reader.str()?);
            }
            let ops = Row::decode(reader.slice()?, Row::OWN, None)?.ops;
            rows.push(Edited { address, ops });
        }
        Ok(Self {
            own,
            rank,
            judged,
            rows,
        })
    }
}

/// docs/spec/principles.yaml, Cost; docs/spec/fields/log.yaml, Named
fn stopped(stop: Stop, out: &mut Bytes) -> Result<(), Error> {
    match stop {
        Stop::Failed(error) => Err(error),
        Stop::Unlent(wanted) => {
            out.byte(UNLENT);
            out.count(wanted.len());
            for (at, id) in &wanted {
                named_doc(out, at, *id);
            }
            Ok(())
        }
        Stop::Unnamed => {
            out.byte(UNNAMED);
            Ok(())
        }
    }
}

fn applied(out: &mut Bytes, each: &Applied, refused: Option<Refused>) -> Result<(), Error> {
    match refused {
        None => out.byte(0),
        Some(Refused::Held) => out.byte(1),
        Some(Refused::Over) => out.byte(2),
        Some(Refused::Untied {
            index,
            spelled,
            held,
        }) => {
            out.byte(3);
            out.u32(index);
            out.u64(spelled);
            out.u64(held);
        }
        Some(Refused::Crowded) => out.byte(4),
        Some(Refused::Unnamed) => out.byte(5),
        Some(Refused::Collided) => out.byte(6),
    }
    out.i64(each.bytes);
    out.bool(each.whole);
    out.bool(each.floored);
    out.count(each.rows.len());
    for (at, row) in each.rows.iter().enumerate() {
        spelled(out, &row.address);
        out.bytes(
            &Row {
                ops: row.ops.clone(),
            }
            .encode(Row::OWN, None)?,
        );
        out.count(each.under.iter().filter(|(of, _)| *of == at).count());
        for (_, id) in each.under.iter().filter(|(of, _)| *of == at) {
            out.str(&id.text());
        }
    }
    Ok(())
}

fn documents(out: &mut Bytes, docs: &[(DocId, Rc<Doc>)]) -> Result<(), Error> {
    out.count(docs.len());
    for (id, doc) in docs {
        doc_tag(out, *id);
        out.bytes(&doc.encoded()?);
    }
    Ok(())
}

/// docs/engineering/shape.yaml, Engines
fn recorded(
    out: &mut Bytes,
    recorded: &Recorded,
    finished: Option<&Finished>,
) -> Result<(), Error> {
    recorded.residue.write(out);
    out.bytes(&recorded.valued.encode());
    documents(out, &recorded.docs)?;
    out.bool(finished.is_some());
    let Some(finished) = finished else {
        return Ok(());
    };
    out.bytes(&Doc::Router(finished.router.clone()).encoded()?);
    out.bool(finished.shelves.is_some());
    if let Some(shelves) = &finished.shelves {
        out.bytes(&shelves.encoded()?);
    }
    out.count(finished.maps.len());
    for map in &finished.maps {
        let mut bytes = Bytes::new();
        map.write(&mut bytes)?;
        out.bytes(&bytes.finish());
    }
    documents(out, &finished.docs)?;
    out.count(finished.dropped.len());
    for number in &finished.dropped {
        out.u32(*number);
    }
    Ok(())
}

/// docs/spec/fields/log.yaml, Named; docs/spec/fields/merge.yaml, Floor
fn field(reader: &mut Reader<'_>) -> Result<(Kind, Option<String>, u32), Error> {
    let kind = kind(reader)?;
    let named = reader.bool()?.then(|| reader.str()).transpose()?;
    Ok((kind, named, reader.u32()?))
}

/// docs/spec/fields/log.yaml, Keeps, Paged, Bounded, Valued
fn write(reader: &mut Reader<'_>, out: &mut Bytes) -> Result<(), Error> {
    let (kind, named, floor) = field(reader)?;
    let bytes = reader.i64()?;
    let bound = Bound {
        bytes: size(reader)?,
        chars: size(reader)?,
        runs: size(reader)?,
    };
    let finish = if reader.bool()? {
        Some(Finish {
            version: reader.u32()?,
            next: reader.u32()?,
        })
    } else {
        None
    };
    let shown = reader.bool()?;
    let items = match reader.byte()? {
        0 => Housed::Owned,
        1 => Housed::Held,
        2 => Housed::Unheld,
        _ => return Err(unknown()),
    };
    let count = reader.count()?;
    let mut parts = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let address = address(reader)?;
        let counter = if reader.bool()? {
            Counter::Own(reader.u32()?)
        } else {
            Counter::Shared
        };
        parts.push(Part {
            residue: Residue::read(reader)?,
            ..Part::new(address, counter)
        });
    }
    let count = reader.count()?;
    let mut records = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        records.push(Record::read(reader)?);
    }
    let count = reader.count()?;
    let mut ties = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let index = reader.u32()?;
        ties.push((index, reader.bool()?.then(|| reader.u64()).transpose()?));
    }
    let mut handed = Handed::read(&kind, reader)?;
    let field = Field {
        kind: &kind,
        bound,
        floor,
        named: named.as_deref(),
        bytes,
        items,
        parts,
        ties: &ties,
    };
    match written(Fold::new(field, &mut handed), &records, finish, shown, out) {
        Ok(()) => Ok(()),
        Err(stop) => stopped(stop, out),
    }
}

/// docs/spec/fields/log.yaml, Keeps, Paged, Bounded
fn written(
    mut fold: Fold<'_>,
    records: &[Record],
    finish: Option<Finish>,
    shown: bool,
    out: &mut Bytes,
) -> Result<(), Stop> {
    let mut ran = Vec::with_capacity(records.len());
    let mut records = records.iter();
    let tail = loop {
        let Some(record) = records.next() else {
            break Ok(fold);
        };
        let (next, applied) = fold.apply(record.own, record.rank, &record.rows, record.judged)?;
        ran.push(applied);
        match next {
            Ran::Open(next) => fold = next,
            Ran::Refused(loaded, refused) => break Err((loaded, refused)),
            Ran::Unread(indexes) => {
                out.byte(UNREAD);
                out.count(indexes.len());
                for index in indexes {
                    out.u32(index);
                }
                return Ok(());
            }
        }
    };
    let (refused, kept, settled, rendered) = match (tail, finish) {
        (Ok(fold), None) => {
            let mut fold = fold.complete()?;
            let kept = fold.recorded()?;
            (None, kept, None, shown.then(|| fold.render()).transpose()?)
        }
        (Ok(mut fold), Some(finish)) => {
            let mut kept = fold.recorded()?;
            let mut settled = fold.settle(finish)?;
            let rendered = shown.then(|| settled.render()).transpose()?;
            if !settled
                .finished()
                .into_iter()
                .flatten()
                .any(|each| each.split)
            {
                for each in &mut kept {
                    each.docs.clear();
                }
            }
            (None, kept, Some(settled), rendered)
        }
        (Err((mut loaded, refused)), finish) => {
            let mut kept = loaded.recorded()?;
            if finish.is_some() {
                for each in &mut kept {
                    each.docs.clear();
                }
            }
            let rendered = shown.then(|| loaded.render()).transpose()?;
            (Some(refused), kept, None, rendered)
        }
    };
    let finished = settled.as_ref().map_or_default(Settled::finished);
    let answer = Answer {
        ran: &ran,
        refused,
        root: settled.as_ref().map(Settled::root),
        kept: &kept,
        finished: &finished,
    };
    Ok(answer.write(out, rendered.as_ref())?)
}

/// docs/spec/fields/log.yaml, Keeps, Paged
struct Answer<'a> {
    ran: &'a [Applied],
    refused: Option<Refused>,
    root: Option<u32>,
    kept: &'a [Recorded],
    finished: &'a [Option<&'a Finished>],
}

impl Answer<'_> {
    fn write(&self, out: &mut Bytes, rendered: Option<&Value>) -> Result<(), Error> {
        out.byte(FOLDED);
        out.count(self.ran.len());
        let last = self.ran.len().saturating_sub(1);
        for (at, each) in self.ran.iter().enumerate() {
            let refused = self.refused.filter(|_| at == last);
            applied(out, each, refused)?;
        }
        out.bool(self.root.is_some());
        out.bool(self.finished.iter().flatten().any(|each| each.split));
        out.u32(self.root.unwrap_or_default());
        for (at, each) in self.kept.iter().enumerate() {
            recorded(out, each, self.finished.get(at).copied().flatten())?;
        }
        out.bool(rendered.is_some());
        if let Some(value) = rendered {
            value.write(out);
        }
        Ok(())
    }
}

/// docs/spec/fields/kinds.yaml, Unwritten
fn unwritten<'f>(kind: &'f Kind, floor: u32, named: Option<&'f str>) -> Field<'f> {
    Field {
        kind,
        bound: Bound {
            bytes: 0,
            chars: 0,
            runs: Bound::RUNS,
        },
        floor,
        named,
        bytes: 0,
        items: Housed::Owned,
        parts: Vec::new(),
        ties: &[],
    }
}

/// docs/spec/fields/merge.yaml, Born, Floor
fn laid(reader: &mut Reader<'_>, out: &mut Bytes) -> Result<(), Error> {
    let kind = kind(reader)?;
    let mut next = reader.u32()?;
    let bound = Bound {
        bytes: size(reader)?,
        chars: size(reader)?,
        runs: size(reader)?,
    };
    let count = reader.count()?;
    let mut addresses = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        addresses.push(spelled_address(reader)?);
    }
    let laid = crate::fold::laid(&kind, &addresses, &mut next, &bound)?;
    out.count(laid.len());
    for each in &laid {
        for docs in [&each.state, &each.docs] {
            out.count(docs.len());
            for (id, doc) in docs {
                doc_tag(out, *id);
                out.bytes(&doc.encoded()?);
            }
        }
    }
    out.u32(next);
    Ok(())
}

/// docs/spec/fields/kinds.yaml, Unwritten
fn render(reader: &mut Reader<'_>, out: &mut Bytes) -> Result<(), Error> {
    let (kind, named, floor) = field(reader)?;
    let mode = reader.byte()?;
    let opened = (mode != WHOLE).then(|| Value::read(reader)).transpose()?;
    let whole = mode == SHOWN && reader.bool()?;
    let before = if mode == WHOLE {
        None
    } else {
        Some(before(reader)?)
    };
    let mut handed = Handed::read(&kind, reader)?;
    let mut fold = Fold::new(unwritten(&kind, floor, named.as_deref()), &mut handed);
    let rendered = match (&opened, &before) {
        (Some(opened), Some(before)) => {
            let splice = if mode == SHOWN {
                Splice::Shown { opened, whole }
            } else {
                Splice::Spliced(opened)
            };
            fold.spliced(splice, before)
        }
        _ => fold.render().map(|value| vec![value]),
    };
    match rendered {
        Ok(values) => {
            out.byte(FOLDED);
            if mode == SHOWN {
                out.count(values.len());
            }
            for value in values {
                value.write(out);
            }
            Ok(())
        }
        Err(stop) => stopped(stop, out),
    }
}

/// docs/spec/fields/log.yaml, Named
fn before(reader: &mut Reader<'_>) -> Result<Before, Error> {
    let mut touched = BTreeSet::new();
    for _ in 0..reader.count()? {
        let at = spelled_address(reader)?;
        for depth in 1..=at.len() {
            touched.insert(at[..depth].to_vec());
        }
    }
    let mut routers = BTreeMap::new();
    for _ in 0..reader.count()? {
        let at = spelled_address(reader)?;
        routers.insert(at, Reader::whole(reader.slice()?, Router::read)?);
    }
    let mut stored: BTreeMap<Vec<String>, BTreeMap<u32, Chunk>> = BTreeMap::new();
    for _ in 0..reader.count()? {
        let at = spelled_address(reader)?;
        let inc = reader.u32()?;
        let chunk = Chunk::decode_list(reader.slice()?, inc)?;
        stored.entry(at).or_default().insert(inc, chunk);
    }
    Ok(Before {
        routers,
        stored,
        touched,
    })
}

fn spelled_address(reader: &mut Reader<'_>) -> Result<Vec<String>, Error> {
    let count = reader.count()?;
    let mut spelled = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        spelled.push(reader.str()?);
    }
    Ok(spelled)
}

/// docs/spec/fields/kinds.yaml, Diff; docs/spec/fields/merge.yaml, Born
fn corrected(reader: &mut Reader<'_>, out: &mut Bytes) -> Result<(), Error> {
    let kind = kind(reader)?;
    let floor = reader.u32()?;
    let minter = if reader.bool()? {
        Minter::Deployment
    } else {
        Minter::Device
    };
    let who = if reader.bool()? {
        Who::Named(reader.u32()?)
    } else {
        Who::Index(reader.u32()?)
    };
    let tie = reader.u64()?;
    let mut counter =
        i64::try_from(reader.u64()?).map_err(|_| Error::mismatch("a counter past its range"))?;
    let born = reader.bool()?;
    let mode = reader.byte()?;
    let address = if mode == 2 {
        spelled_address(reader)?
    } else {
        Vec::new()
    };
    let written = Value::read(reader)?;
    let mut shown = Vec::new();
    if mode == 1 {
        for _ in 0..reader.count()? {
            shown.push(Value::read(reader)?);
        }
    }
    let seek = match mode {
        0 => Seek::Whole(&written),
        1 => Seek::Windowed {
            written: &written,
            shown: &shown,
        },
        2 => Seek::Born {
            address,
            written: &written,
        },
        _ => return Err(unknown()),
    };
    let mut handed = Handed::read(&kind, reader)?;
    let field = unwritten(&kind, floor, None);
    let by = By {
        author: Author::new(who, minter),
        tie,
        born,
    };
    match Fold::new(field, &mut handed).correct(seek, by, &mut counter) {
        Ok(edited) => {
            out.byte(FOLDED);
            out.u64(
                u64::try_from(counter).map_err(|_| Error::mismatch("a counter past its range"))?,
            );
            out.count(edited.len());
            for each in edited {
                spelled(out, &each.address);
                out.bytes(&Row { ops: each.ops }.frame(Row::OWN, tie)?);
            }
            Ok(())
        }
        Err(stop) => stopped(stop, out),
    }
}
