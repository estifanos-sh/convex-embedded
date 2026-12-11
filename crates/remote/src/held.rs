//! docs/spec/sync/link.yaml, Called, Folded; docs/spec/sync/push.yaml, Serial

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use sequence::Writer;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Content, Edited};
use sequence::chunk::items::{Ids, Index};
use sequence::chunk::key::{Inc, Run};
use sequence::chunk::keyed::{Directory, Slots};
use sequence::chunk::map::Map;
use sequence::chunk::op::{Followed, Op};
use sequence::chunk::router::Router;
use sequence::chunk::text::Span;
use sequence::chunk::values::{Valued, Values};
use storage::held::{
    Chars, Containers, Dot, Field, Head, Mutation, Phase, ROW_BOUND, State, Unkeyed,
};
pub use storage::held::{Pair, Version};
use value::{Hex, Reader, Value};

use crate::error::RemoteError;

type Out<T> = Result<T, RemoteError>;

#[cold]
#[optimize(size)]
#[inline(never)]
fn broken(what: &str) -> RemoteError {
    RemoteError::Protocol(format!("held: {what}"))
}

/// docs/spec/fields/log.yaml, Unlanded
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Page {
    pub row: Option<Version>,
    pub digest: u128,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug)]
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "docs/spec/sync/link.yaml, Folded"
    )
)]
pub enum Chunks {
    Unstarted {
        page: Page,
        /// docs/spec/fields/log.yaml, Born
        own: Option<u32>,
    },
    Started {
        control: Version,
        /// docs/spec/fields/log.yaml, Unlanded
        seed: u128,
        /// docs/spec/fields/log.yaml, Reseeded
        seeded: Option<Version>,
        page: Page,
        /// docs/spec/sync/link.yaml, Folded
        writer: Writer,
        own: Option<u32>,
        /// docs/spec/sync/link.yaml, Folded
        members: Vec<Named>,
        /// docs/spec/sync/link.yaml, Folded
        status: Option<Status>,
        /// docs/spec/sync/link.yaml, Folded
        admitted: Option<Box<Admitted>>,
        landing: Delivery,
    },
}

/// docs/spec/fields/log.yaml, Follow
#[derive(Clone, Debug)]
pub enum Delivery {
    Chunks {
        containers: Vec<Shape>,
        docs: Vec<(u32, Vec<u8>)>,
        maps: Vec<Map>,
        /// docs/spec/fields/log.yaml, Raw
        raw: Option<Box<Value>>,
    },
    Folds(Vec<Kept>),
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug)]
pub struct Kept {
    pub counter: u32,
    pub next: Inc,
    pub followed: Followed,
}

/// docs/spec/sync/peers.yaml, Indexed, Released
#[derive(Clone, Debug)]
pub struct Named {
    pub writer: String,
    pub status: Option<Status>,
    pub admission: Admission,
}

/// docs/spec/sync/reclaim.yaml, Wait, Ahead
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Admitted {
    pub ready: u64,
    pub clock: u64,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug)]
pub struct Shape {
    pub address: Vec<String>,
    pub router: Router,
    pub shelves: Option<Vec<u8>>,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub counter: i64,
    pub through: Option<i64>,
}

/// docs/spec/fields/log.yaml, Flipped
#[derive(Clone, Debug)]
pub struct Marker {
    pub id: u64,
    pub writer: Writer,
    pub field: String,
    pub flipped: Vec<(i64, Code)>,
}

/// docs/spec/fields/log.yaml, Settled
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Invariant,
    Rejected,
    LimitExceeded,
}

impl Code {
    /// docs/spec/fields/log.yaml, Settled
    #[must_use]
    pub const fn refusing(refusal: &storage::StorageError) -> Self {
        match refusal {
            storage::StorageError::Inadmissible(storage::Refusal::LimitExceeded, _) => {
                Self::LimitExceeded
            }
            storage::StorageError::Invariant(_) => Self::Invariant,
            _ => Self::Rejected,
        }
    }

    /// docs/spec/fields/log.yaml, Settled
    #[must_use]
    pub const fn rejecting(rejection: storage::Rejection) -> Self {
        match rejection {
            storage::Rejection::Inadmissible(storage::Refusal::LimitExceeded) => {
                Self::LimitExceeded
            }
            _ => Self::Rejected,
        }
    }

    /// docs/spec/fields/log.yaml, Settled
    #[must_use]
    pub const fn rejection(self) -> storage::Rejection {
        match self {
            Self::LimitExceeded => {
                storage::Rejection::Inadmissible(storage::Refusal::LimitExceeded)
            }
            Self::Rejected | Self::Invariant => storage::Rejection::Rejected,
        }
    }

    /// docs/spec/fields/log.yaml, Settled
    #[must_use]
    pub fn decode(code: &str) -> Option<Self> {
        match code {
            "EMBEDDED_INVARIANT" => Some(Self::Invariant),
            "EMBEDDED_REJECTED" => Some(Self::Rejected),
            "limitExceeded" | "EMBEDDED_INADMISSIBLE" => Some(Self::LimitExceeded),
            _ => None,
        }
    }

    /// docs/spec/fields/log.yaml, Settled
    #[must_use]
    pub const fn stated(self) -> &'static str {
        match self {
            Self::Invariant => value::Stated::EMBEDDED_INVARIANT,
            Self::Rejected => value::Stated::EMBEDDED_REJECTED,
            Self::LimitExceeded => value::Stated::EMBEDDED_INADMISSIBLE_LIMIT_EXCEEDED,
        }
    }
}

/// docs/spec/sync/peers.yaml, Released, Indexed, Moved; docs/spec/sync/reclaim.yaml, Sealed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Admission {
    pub ready: Option<u64>,
    pub index: Option<u32>,
    pub next: Option<Next>,
    pub sealed: bool,
}

/// docs/spec/sync/peers.yaml, Moved
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Next {
    pub writer: Writer,
    pub from: u64,
    pub status: Option<Status>,
    pub ready: Option<u64>,
    pub index: Option<u32>,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug, Default)]
pub struct Transition {
    pub ts: u64,
    pub pages: Vec<(String, Page)>,
    /// docs/spec/fields/log.yaml, Unlanded
    pub rows: Vec<(String, u128, Value)>,
    pub chunks: Vec<(String, Chunks)>,
    /// docs/spec/sync/link.yaml, Folded
    pub status: Vec<(Writer, String, Option<Status>, Admission)>,
    pub markers: Vec<Marker>,
    /// docs/spec/sync/link.yaml, Folded
    pub current: Vec<String>,
    /// docs/spec/sync/link.yaml, Folded
    pub refused: Vec<String>,
}

/// docs/spec/sync/link.yaml, Called
#[derive(Clone, Debug)]
pub struct Call {
    pub writer: Writer,
    pub records: Vec<(String, i64, Vec<Edited>)>,
    pub pairs: Vec<(String, Pair)>,
    pub runs: Vec<usize>,
    pub forget: Vec<u64>,
    pub fence: bool,
    /// docs/spec/sync/link.yaml, Called
    pub whole: bool,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Applied,
    /// docs/spec/sync/link.yaml, Folded
    Replaced,
    /// docs/spec/fields/log.yaml, Prepared
    Retracted,
    Refused(Code),
    /// docs/spec/mutations/admission.yaml, Reminted
    Reminted(Vec<(Vec<String>, Vec<u8>)>),
    /// docs/spec/sync/link.yaml, Called
    NotRun,
}

#[derive(Clone, Debug)]
pub enum Answer {
    /// docs/spec/fields/merge.yaml, Holds
    Ran {
        ts: u64,
        verdicts: Vec<Verdict>,
        chunks: Vec<(String, Chunks)>,
    },
    /// docs/spec/sync/reclaim.yaml, Refused
    Reclaimed,
    /// docs/spec/sync/link.yaml, Called
    Unread,
    /// docs/spec/sync/push.yaml, Untyped
    Kept,
    /// docs/spec/fields/log.yaml, Rekeyed
    Rekeyed,
}

/// docs/spec/fields/log.yaml, Reseeded, Rekeyed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seeded {
    /// docs/spec/fields/log.yaml, Reseeded
    Landed(Option<Version>),
    /// docs/spec/fields/log.yaml, Rekeyed
    Owed,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug, PartialEq)]
pub enum Settled {
    /// docs/spec/fields/log.yaml, Settled
    Refused {
        field: String,
        counter: i64,
        code: Code,
        shown: Value,
        mutation: Mutation,
    },
    Folded {
        field: String,
        counter: i64,
    },
    /// docs/spec/mutations/revisions.yaml, Archive
    Replaced {
        field: String,
        counter: i64,
        shown: Value,
        mutation: Mutation,
    },
}

/// docs/spec/sync/link.yaml, Called
#[derive(Clone, Copy, Debug)]
pub struct Lines {
    /// docs/spec/sync/link.yaml, Called
    pub run: u64,
    /// docs/spec/sync/link.yaml, Called
    pub call: u64,
    pub contexts: u32,
    /// docs/spec/sync/link.yaml, Called
    pub per_run: u32,
    /// docs/spec/sync/link.yaml, Called
    pub held_back: u32,
}

impl Default for Lines {
    fn default() -> Self {
        Self {
            run: 800_000,
            call: 12_000_000,
            contexts: 64,
            per_run: 3,
            held_back: 3,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Tracked {
    writer: Writer,
    /// docs/spec/sync/link.yaml, Folded
    ts: u64,
    /// docs/spec/sync/link.yaml, Folded
    folded: Option<u64>,
    /// docs/spec/sync/link.yaml, Folded
    retracted: bool,
}

impl Tracked {
    /// docs/spec/sync/link.yaml, Folded
    const fn own(writer: Writer, ts: u64, folded: Option<u64>) -> Self {
        Self {
            writer,
            ts,
            folded,
            retracted: false,
        }
    }

    /// docs/spec/sync/link.yaml, Folded
    const fn judged(&self, ts: u64) -> bool {
        self.ts <= ts
    }
}

/// docs/spec/sync/link.yaml, Folded
pub type Fields = BTreeMap<String, Field>;

fn field<'f>(fields: &'f mut Fields, name: &str) -> Out<&'f mut Field> {
    fields.get_mut(name).ok_or_else(|| broken("a held field"))
}

/// docs/spec/sync/link.yaml, Called
fn fit(
    fields: &mut Fields,
    counts: &BTreeMap<String, usize>,
    chosen: &[(u64, String, i64)],
) -> Out<usize> {
    let mut cut = chosen.len();
    for (name, count) in counts {
        let fits = field(fields, name)?.size(ROW_BOUND)?.min(*count);
        if fits < *count {
            let mut seen = 0;
            for (at, (_, field, _)) in chosen.iter().enumerate() {
                if field == name {
                    if seen == fits {
                        cut = cut.min(at);
                        break;
                    }
                    seen += 1;
                }
            }
        }
    }
    Ok(cut)
}

/// docs/spec/fields/log.yaml, Settled
fn refused(fields: &mut Fields, name: &str, counter: i64, code: Code) -> Out<Option<Settled>> {
    let settled = refusal(fields, name, counter, code)?;
    if settled.is_some() {
        field(fields, name)?.refuse(&[counter])?;
    }
    Ok(settled)
}

/// docs/spec/fields/log.yaml, Settled
fn refusal(fields: &mut Fields, name: &str, counter: i64, code: Code) -> Out<Option<Settled>> {
    let held = field(fields, name)?;
    let Some(mutation) = held.record(counter).map(|record| record.mutation.clone()) else {
        return Ok(None);
    };
    let shown = held.image(counter)?;
    Ok(Some(Settled::Refused {
        field: name.to_owned(),
        counter,
        code,
        shown,
        mutation,
    }))
}

/// docs/spec/fields/log.yaml, Settled
fn replaced(fields: &mut Fields, name: &str, counter: i64) -> Out<Option<Settled>> {
    let held = field(fields, name)?;
    let Some(mutation) = held.record(counter).map(|record| record.mutation.clone()) else {
        return Ok(None);
    };
    Ok(Some(Settled::Replaced {
        field: name.to_owned(),
        counter,
        shown: held.image(counter)?,
        mutation,
    }))
}

/// docs/spec/fields/log.yaml, Born
type Respelled = (u32, u32);

/// docs/spec/sync/link.yaml, Folded
struct Hold {
    /// docs/spec/fields/log.yaml, Raw
    answered: Option<(Option<Version>, Page)>,
    page: Option<Page>,
    /// docs/spec/sync/link.yaml, Folded
    paged: u64,
    /// docs/spec/fields/log.yaml, Unlanded
    refused: bool,
    /// docs/spec/sync/link.yaml, Folded
    chunked: u64,
    /// docs/spec/sync/link.yaml, Folded
    landed: Option<(Writer, u64, Option<Status>)>,
    pending: BTreeMap<Dot, Tracked>,
    /// docs/spec/sync/link.yaml, Folded
    ask: bool,
    /// docs/spec/fields/log.yaml, Unlanded
    row: Option<(u128, Value, Option<Respelled>)>,
    /// docs/spec/fields/log.yaml, Reseeded, Rekeyed
    seeded: Seeded,
    /// docs/spec/sync/reclaim.yaml, Wait
    deferred: Option<(Chunks, u64)>,
    /// docs/spec/sync/peers.yaml, Released
    statused: Vec<(Writer, Option<Status>, Admission)>,
    /// docs/spec/fields/log.yaml, Flipped
    flips: BTreeMap<i64, (Code, u64)>,
    /// docs/spec/sync/reclaim.yaml, Owners
    naming: BTreeSet<Writer>,
    rooms: Roomed,
    /// docs/spec/sync/link.yaml, Folded
    fresh: u64,
    /// docs/spec/mutations/revisions.yaml, Patch
    framed: i64,
}

/// docs/spec/sync/peers.yaml, Ranked, Indexed
#[derive(Clone, Debug, Default)]
struct Roomed {
    /// docs/spec/sync/link.yaml, Folded
    records: BTreeMap<Dot, (Writer, Option<u64>)>,
    /// docs/spec/sync/peers.yaml, Ranked, Released
    told: BTreeSet<(u64, Dot)>,
    /// docs/spec/sync/peers.yaml, Ranked, Released
    writers: BTreeMap<Writer, usize>,
    /// docs/spec/sync/peers.yaml, Ranked, Released
    unnamed: BTreeSet<Writer>,
}

impl Roomed {
    /// docs/spec/sync/peers.yaml, Ranked, Released
    fn place(&mut self, dot: Dot, writer: Writer) {
        let known = self.writers.contains_key(&writer);
        let was = self.records.insert(dot, (writer, None));
        if let Some((_, Some(ts))) = was {
            self.told.remove(&(ts, dot));
        }
        match was {
            Some((held, _)) if held == writer => {}
            Some((held, _)) => {
                self.release(held);
                *self.writers.entry(writer).or_default() += 1;
            }
            None => *self.writers.entry(writer).or_default() += 1,
        }
        if !known {
            self.unnamed.insert(writer);
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released
    fn release(&mut self, writer: Writer) {
        if let Some(count) = self.writers.get_mut(&writer) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.writers.remove(&writer);
                self.unnamed.remove(&writer);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released
    fn tell(&mut self, dot: Dot, ts: u64) {
        if let Some((_, told @ None)) = self.records.get_mut(&dot) {
            *told = Some(ts);
            self.told.insert((ts, dot));
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released
    fn take(&mut self, dot: Dot) {
        if let Some((writer, told)) = self.records.remove(&dot) {
            if let Some(ts) = told {
                self.told.remove(&(ts, dot));
            }
            self.release(writer);
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released
    fn telling(&self) -> bool {
        !self.told.is_empty()
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released
    fn leaving(&mut self, fresh: u64, refused: bool) -> Vec<Dot> {
        let kept = match fresh.checked_add(1).filter(|_| !refused) {
            Some(after) => self.told.split_off(&(after, Dot::own(i64::MIN))),
            None => BTreeSet::new(),
        };
        let left = std::mem::replace(&mut self.told, kept);
        let dots: Vec<Dot> = left.into_iter().map(|(_, dot)| dot).collect();
        #[cfg(feature = "counters")]
        crate::ROOMED_VISITED.fetch_add(
            u64::try_from(dots.len()).unwrap_or(u64::MAX),
            std::sync::atomic::Ordering::Relaxed,
        );
        for dot in &dots {
            self.take(*dot);
        }
        dots
    }
}

/// docs/spec/sync/reclaim.yaml, Wait
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admits {
    /// docs/spec/sync/reclaim.yaml, Wait
    Own,
    /// docs/spec/sync/reclaim.yaml, Wait
    Any,
    /// docs/spec/sync/reclaim.yaml, Wait
    Wait,
}

impl Hold {
    /// docs/spec/fields/log.yaml, Unlanded
    fn pair(&self, held: &Field) -> Pair {
        let (control, row) = self
            .answered
            .map_or((None, None), |(control, page)| (control, page.row));
        Pair {
            control,
            row,
            seed: control.is_none().then(|| held.origin()).flatten(),
        }
    }
}

/// docs/spec/sync/push.yaml, Lost
#[derive(Clone, Debug)]
pub struct Resumed {
    pub name: String,
    pub counter: i64,
    pub writer: Option<Writer>,
    /// docs/spec/sync/push.yaml, Lost
    pub answered: bool,
    /// docs/spec/fields/log.yaml, Prepared
    pub retracted: bool,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wants {
    /// docs/spec/sync/link.yaml, Folded
    pub chunks: Option<Option<Version>>,
    /// docs/spec/sync/link.yaml, Folded
    pub status: BTreeMap<Writer, Option<u64>>,
}

/// docs/spec/sync/link.yaml, Folded
fn mark(dirty: &mut Option<BTreeSet<String>>, name: &str) {
    if let Some(dirty) = dirty
        && !dirty.contains(name)
    {
        dirty.insert(name.to_owned());
    }
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    /// docs/spec/sync/link.yaml, Folded
    pub chunks: Vec<(String, Option<Version>)>,
    pub status: Vec<(Writer, String, Option<u64>)>,
    pub markers: Vec<Writer>,
}

/// docs/spec/sync/link.yaml, Counted
#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub calls: u64,
    pub fenced: u64,
    pub kept: u64,
    pub runs: u64,
    pub records: u64,
    /// docs/spec/sync/link.yaml, Counted
    pub walked: u64,
    /// docs/spec/sync/link.yaml, Counted
    pub deferred: u64,
}

/// docs/spec/sync/link.yaml, Called
struct Flight {
    records: Vec<(u64, String, i64)>,
    verdicted: usize,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Default)]
pub struct Verdicted {
    pub settled: Vec<Settled>,
    pub shown: BTreeSet<String>,
}

impl Verdicted {
    fn refused(&mut self, name: &str, refused: Option<Settled>) {
        if let Some(refused) = refused {
            self.shown.insert(name.to_owned());
            self.settled.push(refused);
        }
    }
}

pub struct Held {
    pub writer: Writer,
    retired: Vec<Writer>,
    fields: BTreeMap<String, Hold>,
    /// docs/spec/sync/link.yaml, Called
    order: BTreeMap<u64, (String, i64)>,
    next: u64,
    cost: BTreeMap<(String, i64), u64>,
    flight: Option<Flight>,
    /// docs/spec/sync/link.yaml, Called
    flown: Writer,
    /// docs/spec/sync/link.yaml, Called
    parts: VecDeque<usize>,
    whole: bool,
    /// docs/spec/sync/link.yaml, Folded
    revised: BTreeSet<u64>,
    durable: BTreeSet<u64>,
    seen: u64,
    /// docs/spec/sync/link.yaml, Folded
    dirty: Option<BTreeSet<String>>,
    /// docs/spec/fields/sequencer.yaml, Lag
    moved: Option<BTreeSet<String>>,
    lagged: BTreeSet<String>,
    /// docs/spec/sync/link.yaml, Folded
    waiting: bool,
    /// docs/spec/sync/link.yaml, Folded
    behind: Option<(i64, String)>,
    /// docs/spec/sync/reclaim.yaml, Wait
    pub heard: Option<(Writer, u64)>,
    /// docs/spec/sync/reclaim.yaml, Owners
    admitted: BTreeMap<Writer, u64>,
    /// docs/spec/sync/pages.yaml, Applied
    retracting: Vec<(String, i64, u64)>,
    pub lines: Lines,
    pub counts: Counts,
}

impl Held {
    #[must_use]
    pub fn new(writer: Writer) -> Self {
        Self {
            writer,
            retired: Vec::new(),
            fields: BTreeMap::new(),
            order: BTreeMap::new(),
            next: 0,
            cost: BTreeMap::new(),
            flight: None,
            flown: writer,
            parts: VecDeque::new(),
            whole: false,
            revised: BTreeSet::new(),
            durable: BTreeSet::new(),
            seen: 0,
            dirty: None,
            moved: None,
            lagged: BTreeSet::new(),
            waiting: false,
            behind: None,
            heard: None,
            admitted: BTreeMap::new(),
            retracting: Vec::new(),
            lines: Lines::default(),
            counts: Counts::default(),
        }
    }

    /// docs/spec/sync/push.yaml, Lost; docs/spec/fields/log.yaml, Prepared
    #[must_use]
    pub fn resume(writer: Writer, minted: &[Resumed]) -> Self {
        let mut held = Self::new(writer);
        for record in minted {
            held.hold(&record.name);
            let under = record.writer.unwrap_or(writer);
            if under != writer && !held.retired.contains(&under) {
                held.retired.push(under);
            }
            if !record.answered {
                continue;
            }
            let Some(holding) = held.fields.get_mut(&record.name) else {
                continue;
            };
            holding.pending.insert(
                Dot::own(record.counter),
                Tracked {
                    retracted: record.retracted,
                    ..Tracked::own(under, 0, None)
                },
            );
            if record.retracted {
                held.retracting
                    .push((record.name.clone(), record.counter, 0));
            }
        }
        held
    }

    /// docs/spec/sync/link.yaml, Folded
    pub fn hold(&mut self, name: &str) {
        if self.fields.contains_key(name) {
            return;
        }
        mark(&mut self.dirty, name);
        self.fields.insert(
            name.to_owned(),
            Hold {
                answered: None,
                page: None,
                paged: 0,
                refused: false,
                chunked: 0,
                landed: None,
                pending: BTreeMap::new(),
                ask: false,
                row: None,
                seeded: Seeded::Landed(None),
                deferred: None,
                statused: Vec::new(),
                flips: BTreeMap::new(),
                naming: BTreeSet::new(),
                rooms: Roomed::default(),
                fresh: 0,
                framed: 0,
            },
        );
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn holds(&self, name: &str) -> bool {
        self.fields.contains_key(name)
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn current(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(Self::agrees)
    }

    fn agrees(holding: &Hold) -> bool {
        match (holding.answered, holding.page) {
            (Some((_, answered)), Some(page)) => answered == page,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded; docs/spec/sync/reclaim.yaml, Wait
    pub fn keys(
        &mut self,
        fields: &mut Fields,
        name: &str,
        push: Option<u64>,
        born: bool,
    ) -> Out<bool> {
        self.hold(name);
        let held = field(fields, name)?;
        let holding = self
            .fields
            .get_mut(name)
            .ok_or_else(|| broken("a held field"))?;
        let decided = holding
            .deferred
            .as_ref()
            .is_some_and(|(chunks, _)| match self.heard {
                Some((front, _)) if front != self.writer => true,
                _ => matches!(chunks, Chunks::Started { writer, admitted: Some(admitted), .. }
                if *writer == self.writer
                    && self.heard.is_some_and(|(current, _)| current == *writer)
                    && push.is_some_and(|push| push <= admitted.ready)),
            });
        let keyed = match holding.answered {
            _ if holding.refused || decided => true,
            None if born => true,
            Some(_) if !held.seeded() => true,
            Some((None, page)) if Self::agrees(holding) || holding.chunked > holding.paged => {
                if held.origin() == Some(page.digest) {
                    held.stand();
                }
                true
            }
            Some((Some(_), _)) => {
                holding.answered = None;
                mark(&mut self.dirty, name);
                false
            }
            None | Some((None, _)) => false,
        };
        self.waiting |= !keyed;
        Ok(keyed)
    }

    /// docs/spec/fields/log.yaml, Unlanded
    #[must_use]
    pub const fn behind(&self) -> Option<&(i64, String)> {
        self.behind.as_ref()
    }

    /// docs/spec/sync/link.yaml, Folded
    pub fn walked(&mut self, push: (i64, String)) {
        self.behind = Some(push);
    }

    /// docs/spec/storage/ids.md, Settled
    pub fn renamed(&mut self, renamed: Vec<(String, String)>) {
        for (from, to) in renamed {
            mark(&mut self.dirty, &from);
            mark(&mut self.dirty, &to);
            if let Some(holding) = self.fields.remove(&from) {
                match self.fields.get_mut(&to) {
                    Some(into) => into.pending.extend(holding.pending),
                    None => {
                        self.fields.insert(to.clone(), holding);
                    }
                }
            }
            for (name, _) in self.order.values_mut() {
                if *name == from {
                    to.clone_into(name);
                }
            }
            for (_, name, _) in self
                .flight
                .iter_mut()
                .flat_map(|flight| &mut flight.records)
            {
                if *name == from {
                    to.clone_into(name);
                }
            }
            let costs: Vec<_> = self
                .cost
                .range((from.clone(), i64::MIN)..=(from.clone(), i64::MAX))
                .map(|((_, counter), micros)| (*counter, *micros))
                .collect();
            for (counter, micros) in costs {
                self.cost.remove(&(from.clone(), counter));
                self.cost.insert((to.clone(), counter), micros);
            }
            if self.lagged.remove(&from) {
                self.lagged.insert(to.clone());
            }
            for (name, _, _) in &mut self.retracting {
                if *name == from {
                    to.clone_into(name);
                }
            }
        }
    }

    /// docs/spec/sync/link.yaml, Folded
    pub fn waited(&mut self) -> bool {
        std::mem::take(&mut self.waiting)
    }

    /// docs/spec/sync/link.yaml, Folded
    pub fn author(&mut self, name: &str, counter: i64, micros: u64) {
        self.next += 1;
        self.order.insert(self.next, (name.to_owned(), counter));
        self.cost.insert((name.to_owned(), counter), micros);
    }

    /// docs/spec/sync/link.yaml, Called
    #[must_use]
    pub fn flying(&self) -> Vec<String> {
        let names: BTreeSet<&String> = self
            .flight
            .iter()
            .flat_map(|flight| &flight.records)
            .map(|(_, name, _)| name)
            .collect();
        names.into_iter().cloned().collect()
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    #[must_use]
    pub fn deferring(&self) -> Vec<String> {
        self.fields
            .iter()
            .inspect(|_| crate::visit(1))
            .filter(|(_, holding)| holding.deferred.is_some())
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    pub fn hear(&mut self, fields: &mut Fields, heard: Option<(Writer, u64)>) -> Out<Vec<Settled>> {
        self.heard = heard;
        self.release(fields)
    }

    /// docs/spec/sync/reset.md, Denied
    pub fn denied(
        &mut self,
        fields: &mut Fields,
        denied: &[(String, i64, Code, Writer)],
    ) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        for (name, counter, code, writer) in denied {
            let Some(record) = fields.get(name).and_then(|held| held.record(*counter)) else {
                continue;
            };
            if record.writer.is_some_and(|pushed| pushed != *writer) {
                continue;
            }
            mark(&mut self.dirty, name);
            if let Some(holding) = self.fields.get_mut(name) {
                holding.pending.remove(&Dot::own(*counter));
            }
            settled.extend(refused(fields, name, *counter, *code)?);
        }
        Ok(settled)
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn moving(&self, transition: &Transition) -> Vec<String> {
        let mut names = Self::touched(transition);
        names.extend(self.deferring());
        names.sort_unstable();
        names.dedup();
        names
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn touched(transition: &Transition) -> Vec<String> {
        let mut names: BTreeSet<&String> = BTreeSet::new();
        names.extend(transition.chunks.iter().map(|(name, _)| name));
        names.extend(transition.markers.iter().map(|marker| &marker.field));
        names.extend(transition.status.iter().map(|(_, name, _, _)| name));
        names.extend(transition.pages.iter().map(|(name, _)| name));
        names.extend(transition.current.iter());
        names.extend(transition.refused.iter());
        names.into_iter().cloned().collect()
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released
    #[must_use]
    pub fn placing(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(|holding| {
            holding
                .pending
                .keys()
                .next_back()
                .is_some_and(|dot| dot.owned().is_none())
                || holding.rooms.telling()
        })
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub fn placed(&mut self, held: Vec<storage::PlacedHeld>) {
        for placed in held {
            self.hold(&placed.field);
            mark(&mut self.dirty, &placed.field);
            if let Some(holding) = self.fields.get_mut(&placed.field) {
                holding.rooms.place(placed.dot, placed.writer);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub fn left(&mut self, left: Vec<storage::LeftHeld>, ts: u64) {
        for left in left {
            let Some(holding) = self.fields.get_mut(&left.field) else {
                continue;
            };
            mark(&mut self.dirty, &left.field);
            if left.landed {
                holding.rooms.tell(left.dot, ts);
            } else {
                holding.rooms.take(left.dot);
            }
        }
    }

    /// docs/spec/sync/link.yaml, Folded: the fields marked since the last `changed`, or `None`
    /// when every field counts as marked.
    #[must_use]
    pub const fn dirtied(&self) -> Option<&BTreeSet<String>> {
        self.dirty.as_ref()
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.fields.keys().cloned().collect()
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn revised(&self) -> Vec<u64> {
        self.revised.iter().copied().collect()
    }

    #[must_use]
    pub const fn busy(&self) -> bool {
        self.flight.is_some()
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn retracted(&self, through: u64) -> Vec<String> {
        let names: BTreeSet<&String> = self
            .retracting
            .iter()
            .inspect(|_| crate::visit(1))
            .filter(|(_, _, ts)| *ts <= through)
            .map(|(name, _, _)| name)
            .collect();
        names.into_iter().cloned().collect()
    }

    /// docs/spec/fields/log.yaml, Unlanded
    pub fn retract(&mut self, fields: &mut Fields, through: u64) -> Out<()> {
        let (due, kept) = std::mem::take(&mut self.retracting)
            .into_iter()
            .partition(|(_, _, ts)| *ts <= through);
        self.retracting = kept;
        let mut by: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for (name, counter, _) in due {
            by.entry(name).or_default().push(counter);
        }
        for (name, counters) in by {
            if let Some(holding) = self.fields.get_mut(&name) {
                for counter in &counters {
                    holding.pending.remove(&Dot::own(*counter));
                }
            }
            if let Some(held) = fields.get_mut(&name) {
                held.refuse(&counters)?;
                if let Some(holding) = self.fields.get_mut(&name) {
                    rebirth(holding, held, &name)?;
                }
            }
            mark(&mut self.dirty, &name);
        }
        Ok(())
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn unsettled(&self) -> usize {
        self.order.len()
            + self
                .fields
                .values()
                .map(|holding| holding.pending.len())
                .sum::<usize>()
    }

    /// docs/spec/sync/link.yaml, Called
    pub fn send(&mut self, fields: &mut Fields) -> Out<Option<Call>> {
        if self.flight.is_some() {
            return Ok(None);
        }
        if let Some(&part) = self.parts.front() {
            let chosen: Vec<(u64, String, i64)> = self
                .order
                .iter()
                .take(part)
                .map(|(seq, (name, counter))| (*seq, name.clone(), *counter))
                .collect();
            if !chosen.is_empty() {
                return self.carry(fields, chosen, false).map(Some);
            }
            self.parts.clear();
        }
        let (run, call) = (self.lines.run, self.lines.call);
        let most_runs = (self.lines.contexts.saturating_sub(self.lines.held_back)
            / self.lines.per_run.max(1)) as usize;
        let named: BTreeSet<String> = self
            .order
            .values()
            .inspect(|_| crate::visit(1))
            .map(|(name, _)| name.clone())
            .collect();
        let mut keyed = BTreeSet::new();
        for name in named {
            if self.keys(fields, &name, None, false)? {
                keyed.insert(name);
            }
        }
        let mut chosen: Vec<(u64, String, i64)> = Vec::new();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let (mut runs, mut in_run, mut total) = (1usize, 0u64, 0u64);
        let mut batch: Option<Writer> = None;
        let mut unnamed = None;
        for (seq, (name, counter)) in &self.order {
            if !keyed.contains(name) {
                break;
            }
            let writer = self.writer_of(fields, name, *counter)?;
            if batch.is_some_and(|batch| batch != writer) {
                break;
            }
            if !self.goes(fields, name, writer)? {
                unnamed = Some(name.clone());
                break;
            }
            batch = Some(writer);
            let micros = self
                .cost
                .get(&(name.clone(), *counter))
                .copied()
                .unwrap_or(0);
            if !chosen.is_empty() && micros > run {
                break;
            }
            if !chosen.is_empty() && in_run + micros > run {
                if runs == most_runs || total + micros > call {
                    break;
                }
                runs += 1;
                in_run = 0;
            }
            if !chosen.is_empty() && total + micros > call {
                break;
            }
            in_run += micros;
            total += micros;
            *counts.entry(name.clone()).or_default() += 1;
            chosen.push((*seq, name.clone(), *counter));
        }
        if let Some(name) = &unnamed {
            self.name(fields, name)?;
            self.waiting = true;
        }
        let mut fence = false;
        let writer = batch.unwrap_or(self.writer);
        for (name, count) in &counts {
            let held = field(fields, name)?;
            let pair = self
                .fields
                .get(name)
                .ok_or_else(|| broken("field"))?
                .pair(held);
            let minted = held.mint(*count, writer, pair)?;
            fence |= !minted.is_empty();
        }
        chosen.truncate(fit(fields, &counts, &chosen)?);
        if chosen.is_empty() {
            return Ok(None);
        }
        self.carry(fields, chosen, fence).map(Some)
    }

    /// docs/spec/sync/link.yaml, Called
    pub fn minted(
        &mut self,
        fields: &mut Fields,
        name: &str,
        counter: i64,
        cursor: &mut Option<(i64, usize)>,
    ) -> Out<(Vec<Edited>, Pair, bool)> {
        self.hold(name);
        let held = field(fields, name)?;
        let limit = if let Some((_, limit)) = cursor.filter(|(last, _)| *last < counter) {
            limit + 1
        } else {
            let mut walked = 0;
            let limit = held
                .recorded()
                .inspect(|_| walked += 1)
                .filter(|record| record.stage.phase() != Phase::Sent)
                .take_while(|record| record.counter <= counter)
                .count();
            self.counts.walked += walked;
            limit
        };
        *cursor = Some((counter, limit));
        let writer = held.writer_of(counter).unwrap_or(self.writer);
        let pair = self.holding(name)?.pair(held);
        let minted = held.mint(limit, writer, pair)?;
        let pair = held
            .record(counter)
            .map(|record| record.pair)
            .ok_or_else(|| broken("a held record a push names"))?;
        let rows = held
            .rows(counter)
            .ok_or_else(|| broken("a held record a push names"))?;
        Ok((rows, pair, !minted.is_empty()))
    }

    /// docs/spec/sync/link.yaml, Called
    pub fn fly(
        &mut self,
        fields: &mut Fields,
        entries: &[(String, i64)],
        fence: bool,
    ) -> Out<Call> {
        if self.flight.is_some() {
            return Err(broken("a second call on the wire"));
        }
        let chosen = entries
            .iter()
            .map(|(name, counter)| (0, name.clone(), *counter))
            .collect();
        self.carry(fields, chosen, fence)
    }

    /// docs/spec/sync/link.yaml, Called
    fn writer_of(&self, fields: &mut Fields, name: &str, counter: i64) -> Out<Writer> {
        Ok(field(fields, name)?
            .writer_of(counter)
            .unwrap_or(self.writer))
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn goes(&self, fields: &mut Fields, name: &str, writer: Writer) -> Out<bool> {
        Ok(!field(fields, name)?.unnamed(writer))
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn named(&mut self, fields: &mut Fields, name: &str, counter: i64) -> Out<bool> {
        let writer = self.writer_of(fields, name, counter)?;
        if self.goes(fields, name, writer)? {
            return Ok(true);
        }
        self.name(fields, name)?;
        self.waiting = true;
        Ok(false)
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    #[must_use]
    pub fn naming(&self, name: &str) -> bool {
        self.fields
            .get(name)
            .is_some_and(|holding| !holding.naming.is_empty())
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn name(&mut self, fields: &mut Fields, name: &str) -> Out<()> {
        let unnamed: BTreeSet<Writer> = field(fields, name)?.owners().unnamed_writers().collect();
        let Some(holding) = self.fields.get_mut(name) else {
            return Ok(());
        };
        if holding.naming != unnamed {
            holding.naming = unnamed;
            mark(&mut self.dirty, name);
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn admit(&mut self, fields: &Fields, name: &str, writer: Writer, admission: Admission) {
        let (Some(ready), Some(held)) = (admission.ready, fields.get(name)) else {
            return;
        };
        if held
            .owners()
            .retired
            .iter()
            .any(|retired| retired.writer == writer)
        {
            let admitted = self.admitted.entry(writer).or_default();
            *admitted = (*admitted).max(ready);
        }
    }

    /// docs/spec/sync/link.yaml, Folded
    fn admit_members(&mut self, fields: &Fields, name: &str, chunks: &Chunks) {
        let (Chunks::Started { members, .. }, Some(held)) = (chunks, fields.get(name)) else {
            return;
        };
        for named in members {
            let retired = held
                .owners()
                .retired
                .iter()
                .find(|retired| Hex::encode(&retired.writer.0) == named.writer);
            if let (Some(retired), Some(ready)) = (retired, named.admission.ready) {
                let admitted = self.admitted.entry(retired.writer).or_default();
                *admitted = (*admitted).max(ready);
            }
        }
    }

    /// docs/spec/sync/link.yaml, Called
    fn runs(&self, call: &Call) -> Vec<usize> {
        let line = self.lines.run;
        let mut runs = Vec::new();
        let (mut count, mut micros) = (0usize, 0u64);
        for (name, counter, _) in &call.records {
            let cost = self
                .cost
                .get(&(name.clone(), *counter))
                .copied()
                .unwrap_or(0);
            if count > 0 && micros + cost > line {
                runs.push(count);
                count = 0;
                micros = 0;
            }
            count += 1;
            micros += cost;
        }
        if count > 0 {
            runs.push(count);
        }
        runs
    }

    /// docs/spec/sync/link.yaml, Called
    fn carry(
        &mut self,
        fields: &mut Fields,
        chosen: Vec<(u64, String, i64)>,
        fence: bool,
    ) -> Out<Call> {
        let mut by_field: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
        for (_, name, counter) in &chosen {
            by_field.entry(name.clone()).or_default().insert(*counter);
        }
        let mut rows: BTreeMap<(String, i64), Vec<Edited>> = BTreeMap::new();
        let mut pairs = Vec::new();
        let writer = match chosen.first() {
            Some((_, name, counter)) => self.writer_of(fields, name, *counter)?,
            None => self.writer,
        };
        for (name, counters) in &by_field {
            let holding = self.fields.get(name).ok_or_else(|| broken("field"))?;
            let held = field(fields, name)?;
            for (counter, row) in send_some(held, counters) {
                rows.insert((name.clone(), counter), row);
            }
            let pair = counters
                .iter()
                .next_back()
                .and_then(|last| held.record(*last))
                .map_or_else(|| holding.pair(held), |record| record.pair);
            pairs.push((name.clone(), pair));
        }
        let mut records = Vec::new();
        for (_, name, counter) in &chosen {
            let row = rows
                .remove(&(name.clone(), *counter))
                .ok_or_else(|| broken("a chosen record not minted"))?;
            records.push((name.clone(), *counter, row));
        }
        if fence {
            self.durable.clone_from(&self.revised);
        }
        let forget: Vec<u64> = self.durable.iter().copied().collect();
        self.counts.calls += 1;
        self.counts.fenced += u64::from(fence);
        self.counts.records += records.len() as u64;
        let whole = std::mem::take(&mut self.whole);
        self.flight = Some(Flight {
            records: chosen,
            verdicted: 0,
        });
        self.flown = writer;
        let mut call = Call {
            writer,
            records,
            pairs,
            runs: Vec::new(),
            forget,
            fence,
            whole,
        };
        call.runs = self.runs(&call);
        self.counts.runs += call.runs.len() as u64;
        Ok(call)
    }

    /// docs/spec/sync/link.yaml, Called
    #[must_use]
    pub fn answering(&self, records: usize) -> Vec<String> {
        let names: BTreeSet<&String> = self
            .unverdicted()
            .take(records)
            .map(|(_, name, _)| name)
            .collect();
        names.into_iter().cloned().collect()
    }

    /// docs/spec/sync/link.yaml, Called
    fn unverdicted(&self) -> impl Iterator<Item = &(u64, String, i64)> {
        self.flight
            .iter()
            .flat_map(|flight| flight.records.iter().skip(flight.verdicted))
    }

    /// docs/spec/sync/link.yaml, Called, Folded; docs/spec/fields/log.yaml, Prepared
    pub fn verdicts(
        &mut self,
        fields: &mut Fields,
        ts: u64,
        verdicts: Vec<Verdict>,
    ) -> Out<Verdicted> {
        let records: Vec<(u64, String, i64)> =
            self.unverdicted().take(verdicts.len()).cloned().collect();
        if records.len() != verdicts.len() {
            return Err(broken("a verdict a record"));
        }
        let mut verdicted = Verdicted::default();
        let mut leaving: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for (record, verdict) in records.iter().zip(verdicts) {
            self.verdict(fields, ts, record, verdict, &mut verdicted, &mut leaving)?;
        }
        for (name, counters) in leaving {
            field(fields, &name)?.refuse(&counters)?;
        }
        if let Some(flight) = &mut self.flight {
            flight.verdicted += records.len();
        }
        Ok(verdicted)
    }

    /// docs/spec/sync/link.yaml, Called, Folded; docs/spec/fields/log.yaml, Prepared
    fn verdict(
        &mut self,
        fields: &mut Fields,
        ts: u64,
        (seq, name, counter): &(u64, String, i64),
        verdict: Verdict,
        verdicted: &mut Verdicted,
        leaving: &mut BTreeMap<String, Vec<i64>>,
    ) -> Out<()> {
        let writer = self.flown;
        match verdict {
            Verdict::NotRun => field(fields, name)?.keep(*counter),
            verdict @ (Verdict::Applied | Verdict::Replaced | Verdict::Reminted(_)) => {
                self.order.remove(seq);
                if let Verdict::Reminted(rows) = &verdict {
                    let tie = writer.tie();
                    let mut edits = Vec::with_capacity(rows.len());
                    for (address, row) in rows {
                        let ops = sequence::chunk::op::Row::decode(
                            row,
                            sequence::chunk::op::Row::OWN,
                            Some(tie),
                        )
                        .map_err(|_| broken("a reminted record's row"))?
                        .ops;
                        edits.push(Edited {
                            address: address.clone(),
                            ops,
                        });
                    }
                    field(fields, name)?.reminted(*counter, edits)?;
                }
                if let Some(code) = self.flip(name, *counter) {
                    Self::refuse(fields, verdicted, leaving, (name, *counter), code)?;
                    return Ok(());
                }
                if verdict == Verdict::Replaced {
                    verdicted.settled.extend(replaced(fields, name, *counter)?);
                }
                field(fields, name)?.answered(*counter);
                let holding = self.holding(name)?;
                let landed = holding.landed.is_some_and(|(asked, landed, status)| {
                    asked == writer && ts <= landed && folds(status.as_ref(), *counter)
                });
                let folded = landed.then_some(holding.chunked);
                holding
                    .pending
                    .insert(Dot::own(*counter), Tracked::own(writer, ts, folded));
            }
            Verdict::Retracted => {
                self.order.remove(seq);
                self.flip(name, *counter);
                field(fields, name)?.retracted(*counter);
                self.holding(name)?.pending.insert(
                    Dot::own(*counter),
                    Tracked {
                        retracted: true,
                        ..Tracked::own(writer, ts, None)
                    },
                );
                self.retracting.push((name.clone(), *counter, ts));
            }
            Verdict::Refused(code) => {
                self.order.remove(seq);
                self.flip(name, *counter);
                Self::refuse(fields, verdicted, leaving, (name, *counter), code)?;
                if code == Code::Rejected {
                    self.holding(name)?.ask = true;
                }
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Settled
    fn refuse(
        fields: &mut Fields,
        verdicted: &mut Verdicted,
        leaving: &mut BTreeMap<String, Vec<i64>>,
        (name, counter): (&str, i64),
        code: Code,
    ) -> Out<()> {
        let settled = refusal(fields, name, counter, code)?;
        if settled.is_some() {
            leaving.entry(name.to_owned()).or_default().push(counter);
        }
        verdicted.refused(name, settled);
        Ok(())
    }

    /// docs/spec/sync/link.yaml, Folded
    pub fn answer(&mut self, fields: &mut Fields, answer: Answer) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        let answer = match answer {
            Answer::Ran {
                ts,
                verdicts,
                chunks,
            } if self.flight.is_some() => {
                if verdicts.len() != self.unverdicted().count() {
                    return Err(broken("a verdict a record"));
                }
                settled.extend(self.verdicts(fields, ts, verdicts)?.settled);
                Answer::Ran {
                    ts,
                    verdicts: Vec::new(),
                    chunks,
                }
            }
            answer => answer,
        };
        let Flight {
            records: flight,
            verdicted,
        } = self
            .flight
            .take()
            .ok_or_else(|| broken("an answer with no call"))?;
        let part = self.parts.pop_front();
        let mut done: BTreeSet<String> = flight
            .iter()
            .take(verdicted)
            .map(|(_, name, _)| name.clone())
            .collect();
        match answer {
            Answer::Unread => {
                for (_, name, counter) in flight.iter().skip(verdicted) {
                    field(fields, name)?.keep(*counter);
                }
                self.whole = true;
                self.parts.push_front(part.unwrap_or(flight.len()));
            }
            Answer::Rekeyed => {
                for (_, name, counter) in flight.iter().skip(verdicted) {
                    field(fields, name)?.release(*counter)?;
                    let holding = self.holding(name)?;
                    holding.answered = None;
                    holding.seeded = Seeded::Owed;
                    holding.ask = true;
                    mark(&mut self.dirty, name);
                }
                self.parts.push_front(part.unwrap_or(flight.len()));
            }
            kept @ (Answer::Kept | Answer::Reclaimed) => {
                for (_, name, counter) in flight.iter().skip(verdicted) {
                    field(fields, name)?.keep(*counter);
                }
                if let (Answer::Reclaimed, Some(part)) = (kept, part) {
                    self.parts.push_front(part);
                }
            }
            Answer::Ran { ts, chunks, .. } => {
                settled.extend(self.answered(fields, ts, chunks, &mut done)?);
                let tail = flight
                    .iter()
                    .filter(|(seq, _, _)| self.order.contains_key(seq))
                    .count();
                if tail > 0 {
                    self.counts.kept += tail as u64;
                    self.parts.push_front(tail);
                }
            }
        }
        for name in done {
            if let (Some(holding), Some(held)) = (self.fields.get_mut(&name), fields.get_mut(&name))
            {
                mark(&mut self.dirty, &name);
                settled.extend(forget_folded(&name, holding, held)?);
            }
        }
        settled.extend(self.release(fields)?);
        Ok(settled)
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn admits(&self, name: &str, chunks: &Chunks, held: &Field) -> Admits {
        if let Chunks::Started { .. } = chunks {
            if self.retired_waits(name, held) {
                return Admits::Wait;
            }
            if self.heard.is_some_and(|(front, _)| front != self.writer) {
                return Admits::Own;
            }
        }
        let Chunks::Started {
            writer,
            admitted: Some(admitted),
            ..
        } = chunks
        else {
            return Admits::Own;
        };
        let Some((current, heard)) = self.heard else {
            return Admits::Own;
        };
        if *writer != self.writer || *writer != current || admitted.ready < heard {
            return Admits::Own;
        }
        let answered = self.fields.get(name).map(|holding| &holding.pending);
        let unanswered = held.recorded().any(|record| {
            answered.is_none_or(|answered| !answered.contains_key(&Dot::own(record.counter)))
        });
        if unanswered {
            Admits::Wait
        } else {
            Admits::Any
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn retired_waits(&self, name: &str, held: &Field) -> bool {
        let answered = self.fields.get(name).map(|holding| &holding.pending);
        held.recorded().any(|record| {
            held.writer_of(record.counter)
                .filter(|writer| *writer != self.writer)
                .and_then(|writer| self.admitted.get(&writer))
                .is_some_and(|ready| {
                    u64::try_from(record.counter).is_ok_and(|counter| counter <= *ready)
                })
                && answered.is_none_or(|answered| !answered.contains_key(&Dot::own(record.counter)))
        })
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn arrive(
        &mut self,
        fields: &mut Fields,
        (name, chunks): (&str, Chunks),
        (ts, at): (u64, u64),
    ) -> Out<Vec<Settled>> {
        self.admit_members(fields, name, &chunks);
        let admits = self.admits(name, &chunks, field(fields, name)?);
        let current = (admits == Admits::Own).then_some(self.writer);
        let Some(holding) = self.fields.get_mut(name) else {
            return Ok(Vec::new());
        };
        if admits == Admits::Wait {
            self.counts.deferred += 1;
            holding.deferred = Some((chunks, ts));
            return Ok(Vec::new());
        }
        holding.deferred.take_if(|(_, read)| *read <= ts);
        statused(holding, field(fields, name)?, (at, ts))?;
        let unkeyed = landing(holding, field(fields, name)?, chunks, current, (ts, at))?;
        Ok(self.unkeyed(name, unkeyed))
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn release(&mut self, fields: &mut Fields) -> Out<Vec<Settled>> {
        let deferred: Vec<String> = self
            .fields
            .iter()
            .inspect(|_| crate::visit(1))
            .filter(|(_, holding)| holding.deferred.is_some())
            .map(|(name, _)| name.clone())
            .collect();
        let mut settled = Vec::new();
        if deferred.is_empty() {
            return Ok(settled);
        }
        self.seen += 1;
        let at = self.seen;
        for name in deferred {
            let Some((chunks, ts)) = self
                .fields
                .get_mut(&name)
                .and_then(|holding| holding.deferred.take())
            else {
                continue;
            };
            mark(&mut self.dirty, &name);
            settled.extend(self.arrive(fields, (&name, chunks), (ts, at))?);
            let Some(holding) = self.fields.get_mut(&name) else {
                continue;
            };
            if holding.deferred.is_none() {
                rebirth(holding, field(fields, &name)?, &name)?;
                settled.extend(forget_folded(&name, holding, field(fields, &name)?)?);
            }
        }
        Ok(settled)
    }

    /// docs/spec/sync/link.yaml, Folded
    fn answered(
        &mut self,
        fields: &mut Fields,
        ts: u64,
        chunks: Vec<(String, Chunks)>,
        done: &mut BTreeSet<String>,
    ) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        if chunks.is_empty() {
            return Ok(settled);
        }
        self.seen += 1;
        let at = self.seen;
        for (name, chunks) in chunks {
            mark(&mut self.dirty, &name);
            if let (Chunks::Unstarted { page, own }, Some(holding)) =
                (&chunks, self.fields.get_mut(&name))
            {
                let (folded, unkeyed) = bare(
                    holding,
                    field(fields, &name)?,
                    &name,
                    (self.flown, ts),
                    (page.digest, *own),
                )?;
                settled.extend(folded);
                settled.extend(self.unkeyed(&name, unkeyed));
            }
            if let Some(holding) = self.fields.get_mut(&name) {
                statused(holding, field(fields, &name)?, (at, ts))?;
                let unkeyed = landing(
                    holding,
                    field(fields, &name)?,
                    chunks,
                    Some(self.flown),
                    (ts, at),
                )?;
                holding.deferred.take_if(|(_, read)| *read <= ts);
                settled.extend(self.unkeyed(&name, unkeyed));
            }
            if let Some(holding) = self.fields.get_mut(&name) {
                rebirth(holding, field(fields, &name)?, &name)?;
                done.insert(name);
            }
        }
        Ok(settled)
    }

    /// docs/spec/fields/log.yaml, Unlanded
    fn unkeyed(&mut self, name: &str, unkeyed: Vec<Unkeyed>) -> Vec<Settled> {
        if unkeyed.is_empty() {
            return Vec::new();
        }
        let counters: BTreeSet<i64> = unkeyed.iter().map(|record| record.counter).collect();
        self.unsent(name, &counters);
        unkeyed
            .into_iter()
            .map(|record| Settled::Refused {
                field: name.to_owned(),
                counter: record.counter,
                code: Code::refusing(&record.refusal),
                shown: record.shown,
                mutation: record.mutation,
            })
            .collect()
    }

    /// docs/spec/sync/link.yaml, Folded
    fn unsent(&mut self, name: &str, counters: &BTreeSet<i64>) {
        for counter in counters {
            self.flip(name, *counter);
        }
        self.order
            .retain(|_, (field, counter)| field != name || !counters.contains(counter));
        self.cost
            .retain(|(field, counter), _| field != name || !counters.contains(counter));
    }

    /// docs/spec/fields/merge.yaml, Assigned
    pub fn respelled(&mut self, refused: Vec<(String, i64)>) {
        let mut by: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
        for (name, counter) in refused {
            by.entry(name).or_default().insert(counter);
        }
        for (name, counters) in by {
            mark(&mut self.dirty, &name);
            self.unsent(&name, &counters);
        }
    }

    /// docs/spec/fields/log.yaml, Flipped
    fn marked(&mut self, fields: &mut Fields, markers: &[Marker], ts: u64) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        for marker in markers {
            // docs/spec/fields/log.yaml, Flipped; docs/spec/sync/reclaim.yaml, Fresh
            let ours = marker.writer == self.writer
                || self.retired.contains(&marker.writer)
                || fields.get(&marker.field).is_some_and(|held| {
                    marker
                        .flipped
                        .iter()
                        .any(|(counter, _)| held.writer_of(*counter) == Some(marker.writer))
                });
            if !ours {
                continue;
            }
            mark(&mut self.dirty, &marker.field);
            let Some(holding) = self.fields.get_mut(&marker.field) else {
                continue;
            };
            for (counter, code) in &marker.flipped {
                let dot = Dot::own(*counter);
                let judged = holding
                    .pending
                    .get(&dot)
                    .is_some_and(|pending| pending.writer == marker.writer && pending.judged(ts));
                if judged {
                    holding.pending.remove(&dot);
                    settled.extend(refused(fields, &marker.field, *counter, *code)?);
                } else if !holding.pending.contains_key(&dot)
                    && field(fields, &marker.field)?.record(*counter).is_some()
                    && (marker.writer == self.writer
                        || field(fields, &marker.field)?.writer_of(*counter) == Some(marker.writer))
                {
                    holding.flips.insert(*counter, (*code, marker.id));
                }
            }
            if !self.flipping(marker.id) {
                self.revised.insert(marker.id);
            }
        }
        Ok(settled)
    }

    /// docs/spec/fields/log.yaml, Flipped
    fn flip(&mut self, name: &str, counter: i64) -> Option<Code> {
        let (code, id) = self.fields.get_mut(name)?.flips.remove(&counter)?;
        if !self.flipping(id) {
            self.revised.insert(id);
        }
        Some(code)
    }

    /// docs/spec/sync/link.yaml, Folded
    fn flipping(&self, id: u64) -> bool {
        self.fields
            .values()
            .inspect(|_| crate::visit(1))
            .any(|holding| holding.flips.values().any(|(_, marker)| *marker == id))
    }

    fn holding(&mut self, name: &str) -> Out<&mut Hold> {
        mark(&mut self.dirty, name);
        self.fields.get_mut(name).ok_or_else(|| broken("field"))
    }

    /// docs/spec/sync/link.yaml, Folded
    pub fn transition(&mut self, fields: &mut Fields, transition: Transition) -> Out<Vec<Settled>> {
        self.seen += 1;
        let at = self.seen;
        let ts = transition.ts;
        let touched = Self::touched(&transition);
        let mut settled = self.marked(fields, &transition.markers, ts)?;
        for (writer, name, status, admission) in &transition.status {
            mark(&mut self.dirty, name);
            self.admit(fields, name, *writer, *admission);
            let chunked = transition.chunks.iter().any(|(chunked, _)| chunked == name);
            let Some(holding) = self.fields.get_mut(name) else {
                continue;
            };
            if holding.rooms.unnamed.contains(writer)
                && let Some(index) = admission.index
            {
                field(fields, name)?.index(storage::held::ROOMED, *writer, index)?;
                holding.rooms.unnamed.remove(writer);
            }
            if holding.naming.contains(writer) {
                let held = field(fields, name)?;
                match admission.index {
                    Some(index) => held.named_as(*writer, index)?,
                    None => held.unlisted(*writer),
                }
                let unnamed: BTreeSet<Writer> = held.owners().unnamed_writers().collect();
                holding.naming.retain(|writer| unnamed.contains(writer));
            }
            if chunked || holding.deferred.is_some() {
                holding.statused.push((*writer, *status, *admission));
                continue;
            }
            placed_status(
                holding,
                field(fields, name)?,
                (*writer, status.as_ref(), *admission),
                (at, ts),
            )?;
        }
        for (name, page) in &transition.pages {
            mark(&mut self.dirty, name);
            let Some(holding) = self.fields.get_mut(name) else {
                continue;
            };
            if holding.page != Some(*page) {
                holding.paged = at;
            }
            holding.page = Some(*page);
        }
        for (name, digest, value) in transition.rows {
            let Some(holding) = self.fields.get_mut(&name) else {
                continue;
            };
            let origin = field(fields, &name)?.origin();
            holding.row = origin
                .filter(|origin| *origin != digest)
                .map(|_| (digest, value, None));
        }
        for name in &transition.refused {
            mark(&mut self.dirty, name);
            if let Some(holding) = self.fields.get_mut(name) {
                holding.refused = true;
            }
        }
        settled.extend(self.release(fields)?);
        for (name, chunks) in transition.chunks {
            mark(&mut self.dirty, &name);
            if self.fields.contains_key(&name) {
                settled.extend(self.arrive(fields, (&name, chunks), (ts, at))?);
            }
        }
        for name in &transition.current {
            if let Some(holding) = self.fields.get_mut(name)
                && holding.answered.is_some()
                && holding.deferred.is_none()
                && !holding.ask
                && holding.chunked != at
            {
                holding.chunked = at;
                holding.fresh = holding.fresh.max(ts);
                mark(&mut self.dirty, name);
            }
        }
        for name in &touched {
            let Some(holding) = self.fields.get_mut(name) else {
                continue;
            };
            rebirth(holding, field(fields, name)?, name)?;
            let pending = holding.pending.len();
            settled.extend(forget_folded(name, holding, field(fields, name)?)?);
            if holding.pending.len() != pending {
                mark(&mut self.dirty, name);
            }
        }
        Ok(settled)
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn wanted(&self) -> Wanted {
        let mut wanted = Wanted::default();
        let mut writers = BTreeSet::new();
        if self.occupied() {
            writers.insert(self.writer);
        }
        for name in self.fields.keys() {
            let wants = self.wants(name);
            if let Some(version) = wants.chunks {
                wanted.chunks.push((name.clone(), version));
            }
            for (writer, record) in wants.status {
                writers.insert(writer);
                wanted.status.push((writer, name.clone(), record));
            }
        }
        wanted.markers = writers.into_iter().collect();
        wanted
    }

    /// docs/spec/sync/driver.yaml, Follow
    #[must_use]
    pub fn control(&self, name: &str) -> Option<Option<Version>> {
        self.fields
            .get(name)
            .and_then(|holding| holding.answered.map(|(control, _)| control))
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn wants(&self, name: &str) -> Wants {
        let Some(holding) = self.fields.get(name) else {
            return Wants::default();
        };
        let behind = holding.answered.is_some() && !Self::agrees(holding);
        let first = holding.answered.is_none();
        let waits = holding
            .pending
            .values()
            .any(|pending| pending.folded.is_some() || pending.writer == self.writer)
            || holding.rooms.telling();
        let chunks = (behind || first || waits || holding.ask)
            .then(|| holding.answered.and_then(|(control, _)| control));
        let mut status: BTreeMap<Writer, Option<u64>> = BTreeMap::new();
        for pending in holding.pending.values() {
            if pending.writer != self.writer {
                status.entry(pending.writer).or_default();
            }
        }
        for writer in holding.naming.iter().chain(&holding.rooms.unnamed) {
            let record = status.entry(*writer).or_default();
            *record = Some(record.unwrap_or(0));
        }
        Wants { chunks, status }
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    #[must_use]
    pub fn lags(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(|holding| {
            !holding.refused
                && holding
                    .pending
                    .iter()
                    .any(|(dot, pending)| dot.owned().is_some() && !pending.retracted)
        })
    }

    /// docs/spec/sync/status.yaml, Idle; docs/spec/fields/base.yaml, Trailed
    #[must_use]
    pub fn trails(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(|holding| {
            !holding.refused
                && holding.answered.is_some()
                && !Self::agrees(holding)
                && holding.paged > holding.chunked
        })
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub fn lag_moved(&mut self) -> Vec<String> {
        if let (Some(mut moved), Some(dirty)) = (self.moved.replace(BTreeSet::new()), &self.dirty) {
            moved.extend(dirty.iter().cloned());
            return moved.into_iter().collect();
        }
        self.lagged.clear();
        self.fields.keys().cloned().collect()
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub fn fell(&mut self, names: Vec<String>) {
        let Some(moved) = self.moved.as_mut() else {
            return;
        };
        for name in names {
            if self.lagged.contains(&name) {
                moved.insert(name);
            }
        }
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub fn lag(&mut self, name: &str, lagging: bool) {
        if lagging {
            if !self.lagged.contains(name) {
                self.lagged.insert(name.to_owned());
            }
        } else {
            self.lagged.remove(name);
        }
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    #[must_use]
    pub fn lagging(&self) -> usize {
        self.lagged.len()
    }

    /// docs/spec/sync/hosted.yaml, Resolved; docs/spec/fields/base.yaml, Trailed
    #[must_use]
    pub fn trailing(&self) -> bool {
        self.lagged.iter().any(|name| self.trails(name))
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn occupied(&self) -> bool {
        !self.fields.is_empty()
    }

    /// docs/spec/sync/link.yaml, Folded
    pub fn changed(&mut self) -> Option<Vec<String>> {
        let dirty = self.dirty.replace(BTreeSet::new());
        match (&mut self.moved, &dirty) {
            (Some(moved), Some(dirty)) => moved.extend(dirty.iter().cloned()),
            _ => self.moved = None,
        }
        dirty.map(|dirty| dirty.into_iter().collect())
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn rotate(&mut self, fresh: Writer, released: Vec<(String, i64)>) {
        for (name, counter) in released {
            self.flip(&name, counter);
        }
        self.parts.clear();
        self.retired.push(self.writer);
        self.writer = fresh;
        self.dirty = None;
    }
}

/// docs/spec/sync/link.yaml, Called
fn send_some(field: &mut Field, counters: &BTreeSet<i64>) -> Vec<(i64, Vec<Edited>)> {
    let mut out = Vec::new();
    for counter in counters {
        if field
            .record(*counter)
            .is_some_and(|record| record.stage.phase() == Phase::Minted)
            && let Some(rows) = field.rows(*counter)
        {
            field.sent(*counter);
            out.push((*counter, rows));
        }
    }
    out
}

/// docs/spec/fields/log.yaml, Unlanded, Raw; docs/spec/sync/reclaim.yaml, Ahead
fn land(
    holding: &mut Hold,
    field: &mut Field,
    chunks: Chunks,
    current: Option<Writer>,
) -> Out<Vec<Unkeyed>> {
    let mut unkeyed = Vec::new();
    match chunks {
        Chunks::Unstarted { page, .. } => {
            holding.answered = Some((None, page));
        }
        Chunks::Started {
            control,
            seed,
            seeded,
            page,
            writer,
            own,
            landing,
            ..
        } => {
            let framed = match holding.answered {
                Some((Some(at), _)) => (at != control).then_some(Pair {
                    control: Some(at),
                    ..Pair::default()
                }),
                _ => field
                    .origin()
                    .filter(|origin| *origin != page.digest)
                    .map(|seed| Pair {
                        seed: Some(seed),
                        ..Pair::default()
                    }),
            };
            let foreign = field.foreign(seed) || holding.seeded != Seeded::Landed(seeded);
            holding.seeded = Seeded::Landed(seeded);
            let asked = own.filter(|_| Some(writer) == current);
            let retired = field
                .owners()
                .retired
                .iter()
                .any(|retired| retired.writer == writer);
            if let (Some(index), true) = (asked, retired) {
                field.named_as(writer, index)?;
            }
            let own = asked.filter(|_| !retired).or_else(|| field.own());
            let raw = match landing {
                Delivery::Chunks { raw: Some(raw), .. } => Some(raw),
                Delivery::Chunks {
                    containers,
                    docs,
                    maps,
                    raw: None,
                } => {
                    unkeyed = match field {
                        Field::Text(chars) => {
                            land_text(chars, own, (containers, &docs), maps, foreign)?;
                            Vec::new()
                        }
                        Field::Kinds(held) => {
                            land_containers(held, own, (containers, docs), maps, (seed, foreign))?
                        }
                    };
                    None
                }
                Delivery::Folds(folds) => {
                    for kept in folds {
                        unkeyed.extend(follow(field, own, &kept, (seed, foreign))?);
                    }
                    None
                }
            };
            if retired {
                field.whole();
            }
            let head = if raw.is_none() {
                Some(control)
            } else {
                holding.answered.and_then(|(control, _)| control)
            };
            field.raw_as(raw);
            field.started();
            if let Some(framed) = framed {
                holding.framed = field.frame(holding.framed, framed);
            }
            holding.answered = Some((head, page));
        }
    }
    Ok(unkeyed)
}

/// docs/spec/fields/log.yaml, Unlanded
fn rebirth(holding: &mut Hold, field: &mut Field, name: &str) -> Out<()> {
    let (Some((None, answered)), Some(origin)) = (holding.answered, field.origin()) else {
        return Ok(());
    };
    if origin == answered.digest {
        holding.row = None;
        return Ok(());
    }
    if field.pending() {
        return Ok(());
    }
    let Some((digest, value, bare)) = holding
        .row
        .take_if(|(digest, _, _)| *digest == answered.digest)
    else {
        return Ok(());
    };
    let own = field.own();
    match field {
        Field::Text(chars) => {
            let (Value::String(text), None) = (&value, &chars.raw) else {
                return Ok(());
            };
            seed_text(chars, own, text, digest)?;
        }
        Field::Kinds(containers) => containers.rebirth(&value, name, (own, bare))?,
    }
    Ok(())
}

/// docs/spec/fields/log.yaml, Unlanded, Born, Prepared
fn bare(
    holding: &mut Hold,
    field: &mut Field,
    name: &str,
    (writer, ts): (Writer, u64),
    (digest, bare): (u128, Option<u32>),
) -> Out<(Vec<Settled>, Vec<Unkeyed>)> {
    let done: Vec<Dot> = holding
        .pending
        .iter()
        .filter(|(_, pending)| {
            pending.writer == writer
                && pending.folded.is_none()
                && !pending.retracted
                && pending.judged(ts)
        })
        .map(|(dot, _)| *dot)
        .collect();
    let last = done.iter().filter_map(|dot| dot.owned()).max();
    let bare = match (&*field, bare.zip(last)) {
        (Field::Kinds(containers), Some((index, last))) => Some((containers.held_of(last), index)),
        _ => None,
    };
    let left = match last.map(|counter| field.image(counter)).transpose()? {
        Some(mut left) => {
            if let (Field::Kinds(containers), Some(bare)) = (&*field, bare) {
                containers.spell(&mut left, bare);
            }
            let mut hasher = value::Hasher::new(value::Domain::PLAIN);
            hasher.value(&left);
            let first = hasher.finish().first_chunk().copied().unwrap_or_default();
            Some((u128::from_be_bytes(first), left))
        }
        None => None,
    };
    let seeded = left
        .as_ref()
        .is_some_and(|(rendered, _)| *rendered != digest && field.origin() == Some(digest));
    let mut settled = Vec::with_capacity(done.len());
    let mut refused = Vec::new();
    for dot in done {
        holding.pending.remove(&dot);
        if let Some(counter) = dot.owned() {
            if seeded {
                refused.push(counter);
            } else {
                field.fold(counter)?;
            }
            settled.push(Settled::Folded {
                field: name.to_owned(),
                counter,
            });
        }
    }
    field.refuse(&refused)?;
    let Some((rendered, left)) = left else {
        return Ok((settled, Vec::new()));
    };
    if field.origin() == Some(digest) {
        return Ok((settled, Vec::new()));
    }
    let own = field.own();
    if rendered != digest {
        let pending = field.pending();
        return match (field, bare) {
            (Field::Kinds(containers), Some(bare)) if pending => {
                let unkeyed = containers.reborn_spelled(name, (own, bare))?;
                Ok((settled, unkeyed))
            }
            _ => Ok((settled, Vec::new())),
        };
    }
    if !field.pending() {
        holding.row = Some((digest, left, bare));
        return Ok((settled, Vec::new()));
    }
    let unkeyed = match field {
        Field::Text(chars) => {
            let (Value::String(text), None) = (&left, &chars.raw) else {
                return Ok((settled, Vec::new()));
            };
            seed_text(chars, own, text, digest)?;
            Vec::new()
        }
        Field::Kinds(containers) => containers.reborn(&left, name, (own, bare))?,
    };
    Ok((settled, unkeyed))
}

/// docs/spec/fields/log.yaml, Follow
fn follow(
    field: &mut Field,
    own: Option<u32>,
    kept: &Kept,
    (seed, foreign): (u128, bool),
) -> Out<Vec<Unkeyed>> {
    let mut next = kept.next;
    let records = &kept.followed.records;
    let unkeyed = match field {
        Field::Text(chars) => {
            let (router, chunks, maps) = chars.replay(records, (&mut next, kept.counter))?;
            if foreign {
                chars.realign(&router, &chunks)?;
            }
            if next != kept.next {
                return Err(broken("a followed fold that numbered a document"));
            }
            lay_text(chars, own, router, &chunks, maps)?;
            Vec::new()
        }
        Field::Kinds(containers) => {
            let heads = containers.replay(records, (&mut next, kept.counter))?;
            if next != kept.next {
                return Err(broken("a followed fold that numbered a document"));
            }
            if containers.seeded()
                || containers
                    .origin
                    .is_some_and(|origin| origin.digest != seed)
            {
                containers.reseed(heads, own, foreign)?
            } else {
                containers.jump(heads, own)?;
                Vec::new()
            }
        }
    };
    Ok(unkeyed)
}

/// docs/spec/sync/link.yaml, Folded
fn landing(
    holding: &mut Hold,
    field: &mut Field,
    chunks: Chunks,
    current: Option<Writer>,
    (ts, at): (u64, u64),
) -> Out<Vec<Unkeyed>> {
    if holding.landed.is_some_and(|(_, landed, _)| ts < landed) {
        return Ok(Vec::new());
    }
    let read = match &chunks {
        Chunks::Started { writer, status, .. } => Some((*writer, *status)),
        Chunks::Unstarted { .. } => None,
    };
    if let Chunks::Started { members, .. } = &chunks {
        for named in members {
            let writers: BTreeSet<Writer> = holding
                .pending
                .values()
                .map(|pending| pending.writer)
                .filter(|writer| Hex::encode(&writer.0) == named.writer)
                .collect();
            for writer in writers {
                placed_status(
                    holding,
                    field,
                    (writer, named.status.as_ref(), named.admission),
                    (at, ts),
                )?;
            }
        }
    }
    let unkeyed = land(holding, field, chunks, current)?;
    holding.ask = false;
    holding.refused = false;
    holding.chunked = at;
    holding.fresh = holding.fresh.max(ts);
    if let Some((writer, status)) = read {
        holding.landed = Some((writer, ts, status));
        for (dot, pending) in &mut holding.pending {
            if pending.writer == writer
                && pending.folded.is_none()
                && pending.judged(ts)
                && folds(status.as_ref(), dot.counter)
            {
                pending.folded = Some(at);
            }
        }
    }
    Ok(unkeyed)
}

/// docs/spec/sync/peers.yaml, Released
fn statused(holding: &mut Hold, held: &mut Field, (at, ts): (u64, u64)) -> Out<()> {
    for (writer, status, admission) in std::mem::take(&mut holding.statused) {
        placed_status(
            holding,
            held,
            (writer, status.as_ref(), admission),
            (at, ts),
        )?;
    }
    Ok(())
}

/// docs/spec/sync/reclaim.yaml, Owners
fn placed_status(
    holding: &mut Hold,
    held: &mut Field,
    (writer, status, admission): (Writer, Option<&Status>, Admission),
    (at, ts): (u64, u64),
) -> Out<()> {
    if let Some(next) = admission.next {
        placed_status(
            holding,
            held,
            (
                next.writer,
                next.status.as_ref(),
                Admission {
                    ready: next.ready,
                    index: next.index,
                    next: None,
                    sealed: false,
                },
            ),
            (at, ts),
        )?;
    }
    if let Some(index) = admission.index
        && held
            .owners()
            .retired
            .iter()
            .any(|retired| retired.writer == writer)
    {
        held.named_as(writer, index)?;
    }
    for (dot, pending) in &mut holding.pending {
        if pending.writer != writer || pending.folded.is_some() {
            continue;
        }
        if pending.judged(ts) && folds(status, dot.counter) {
            pending.folded = Some(at);
        }
    }
    Ok(())
}

/// docs/spec/sync/link.yaml, Folded
fn folds(status: Option<&Status>, counter: i64) -> bool {
    status.is_none_or(|status| {
        counter < status.counter || status.through.is_some_and(|through| counter <= through)
    })
}

/// docs/spec/sync/link.yaml, Folded
fn forget_folded(name: &str, holding: &mut Hold, held: &mut Field) -> Out<Vec<Settled>> {
    let done: Vec<Dot> = holding
        .pending
        .iter()
        .filter(|(_, pending)| {
            !pending.retracted
                && pending
                    .folded
                    .is_some_and(|folded| folded <= holding.chunked)
        })
        .map(|(dot, _)| *dot)
        .collect();
    let own: Vec<i64> = done.iter().filter_map(|dot| dot.owned()).collect();
    if let Some(chars) = held.chars_mut().filter(|_| !own.is_empty()) {
        chars.unlanded(&own)?;
        unhead_unfolded(chars, &own)?;
    }
    let mut settled = Vec::with_capacity(own.len());
    for dot in done {
        holding.pending.remove(&dot);
        held.forget(dot)?;
        if let Some(counter) = dot.owned() {
            settled.push(Settled::Folded {
                field: name.to_owned(),
                counter,
            });
        }
    }
    forget_left(holding, held)?;
    Ok(settled)
}

/// docs/spec/sync/peers.yaml, Ranked, Released
fn forget_left(holding: &mut Hold, held: &mut Field) -> Out<()> {
    for dot in holding.rooms.leaving(holding.fresh, holding.refused) {
        held.forget(dot)?;
    }
    Ok(())
}

/// docs/spec/fields/log.yaml, Unlanded, Born
fn land_text(
    field: &mut Chars,
    own: Option<u32>,
    (containers, docs): (Vec<Shape>, &[(u32, Vec<u8>)]),
    maps: Vec<Map>,
    foreign: bool,
) -> Out<()> {
    let [root] =
        <[Shape; 1]>::try_from(containers).map_err(|_| broken("a text answered as containers"))?;
    let mut chunks = Vec::with_capacity(docs.len());
    for (inc, bytes) in docs {
        chunks.push(Chunk::decode(bytes, *inc).map_err(|_| broken("a chunk"))?);
    }
    if foreign {
        field.realign(&root.router, &chunks)?;
    }
    lay_text(field, own, root.router, &chunks, maps)
}

/// docs/spec/fields/log.yaml, Born
fn seed_text(field: &mut Chars, own: Option<u32>, text: &str, digest: u128) -> Out<()> {
    let (router, chunks, maps) = Chars::first(text, &storage::held::BOUND)?;
    field.realign(&router, &chunks)?;
    lay_text(field, own, router, &chunks, maps)?;
    field.origin = Some(digest);
    Ok(())
}

/// docs/spec/fields/log.yaml, Unlanded, Born
fn lay_text(
    field: &mut Chars,
    own: Option<u32>,
    router: Router,
    chunks: &[Chunk],
    maps: Vec<Map>,
) -> Out<()> {
    {
        {
            field.name_ties(chunks)?;
            field.apply(&[], maps, router.clone(), own)?;
            let mut ops = Vec::new();
            for chunk in chunks {
                let mut had: Vec<(Run, i64)> = Vec::new();
                let mut shows: HashMap<(Run, i64), char> = HashMap::new();
                for (handle, run, off, len) in field.view.of(chunk.inc)? {
                    let text = field.view.text(handle, len);
                    for (k, c) in (0..len).zip(text.chars()) {
                        let (piece, _) = field.view.piece(handle + k)?;
                        if piece.state() == State::Head {
                            let key = (Run::clone(&run), off + i64::from(k));
                            shows.insert(key.clone(), c);
                            had.push(key);
                        }
                    }
                }
                let mut keys: HashSet<(Run, i64)> = HashSet::new();
                let mut inserts = Vec::new();
                for seg in &chunk.text.segs {
                    for (k, c) in seg.text.chars().enumerate() {
                        let off = seg.off + i64::try_from(k).map_err(|_| broken("offset"))?;
                        let key = (Run::clone(&seg.run), off);
                        // docs/spec/fields/log.yaml, Unlanded, Born
                        let stands = match field.view.held(&seg.run, off)? {
                            Some(keyed) if keyed.state == State::Head => {
                                shows.get(&key) == Some(&c)
                            }
                            Some(keyed) => keyed.state != State::Own,
                            None => false,
                        };
                        keys.insert(key);
                        if !stands {
                            inserts.push((Run::clone(&seg.run), off, c));
                        }
                    }
                }
                let deletes = cut(had.into_iter().filter(|key| !keys.contains(key)));
                if !deletes.is_empty() {
                    ops.push(Op::Delete { spans: deletes });
                }
                for (run, off, c) in inserts {
                    ops.push(Op::Insert {
                        spans: vec![Span { run, off, len: 1 }],
                        text: c.to_string(),
                    });
                }
            }
            if !ops.is_empty() {
                let index = own.unwrap_or(0);
                field.apply(&[(index, None, ops.as_slice())], Vec::new(), router, own)?;
            }
        }
    }
    Ok(())
}

/// docs/spec/sync/link.yaml, Folded
#[must_use]
pub fn cut(cells: impl IntoIterator<Item = (Run, i64)>) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for (run, off) in cells {
        match spans.last_mut() {
            Some(last)
                if last.run == run
                    && last.off + i64::try_from(last.len).unwrap_or(i64::MAX) == off =>
            {
                last.len += 1;
            }
            _ => spans.push(Span { run, off, len: 1 }),
        }
    }
    spans
}

/// docs/spec/fields/log.yaml, Unlanded, Repointed
fn land_containers(
    field: &mut Containers,
    own: Option<u32>,
    (containers, docs): (Vec<Shape>, Vec<(u32, Vec<u8>)>),
    maps: Vec<Map>,
    (seed, foreign): (u128, bool),
) -> Out<Vec<Unkeyed>> {
    let mut heads: Vec<(Vec<String>, Content, Head)> = Vec::with_capacity(containers.len());
    for shape in containers {
        let Some(content) = field.content_at(&shape.address) else {
            continue;
        };
        let mut head = Head {
            router: shape.router,
            ..Head::default()
        };
        if let Some(shelves) = &shape.shelves {
            let mut reader = Reader::new(shelves);
            match content {
                Content::List | Content::Tree => {
                    head.index = Index::read(&mut reader).map_err(|_| broken("an index"))?;
                }
                Content::Keyed => {
                    head.directory =
                        Directory::read(&mut reader).map_err(|_| broken("a directory"))?;
                }
                Content::Marks => {
                    head.valued =
                        Valued::read(&mut reader).map_err(|_| broken("a value directory"))?;
                }
                Content::Text => {}
            }
        }
        heads.push((shape.address, content, head));
    }
    let valued: HashMap<Inc, usize> = heads
        .iter()
        .enumerate()
        .flat_map(|(at, (_, _, head))| {
            head.valued
                .shelves
                .iter()
                .map(move |shelf| (shelf.number, at))
        })
        .collect();
    for (number, bytes) in docs {
        let placed = heads
            .iter_mut()
            .enumerate()
            .find_map(|(at, (_, content, head))| {
                if head.router.holds(number) {
                    let chunk = if matches!(content, Content::List | Content::Tree) {
                        Chunk::decode_list(&bytes, number)
                    } else {
                        Chunk::decode(&bytes, number)
                    };
                    return Some(chunk.map(|chunk| head.chunks.push(chunk)));
                }
                if head.index.get(number).is_some() {
                    return Some(Ids::decode(&bytes, number).map(|ids| head.ids.push(ids)));
                }
                if head.directory.get(number).is_some() {
                    return Some(Slots::decode(&bytes, number).map(|slots| head.slots.push(slots)));
                }
                if valued.get(&number) == Some(&at) {
                    return Some(
                        Values::decode(&bytes, number).map(|values| head.values.push(values)),
                    );
                }
                None
            });
        placed
            .ok_or_else(|| broken("a document no container names"))?
            .map_err(|_| broken("a document"))?;
    }
    place(field, &mut heads, maps)?;
    let heads = heads
        .into_iter()
        .map(|(address, _, head)| (address, head))
        .collect();
    if foreign || field.seeded() || field.origin.is_some_and(|origin| origin.digest != seed) {
        return Ok(field.reseed(heads, own, foreign)?);
    }
    field.jump(heads, own)?;
    Ok(Vec::new())
}

/// docs/spec/fields/log.yaml, Repointed
fn place(
    field: &Containers,
    heads: &mut [(Vec<String>, Content, Head)],
    maps: Vec<Map>,
) -> Out<()> {
    if maps.is_empty() {
        return Ok(());
    }
    let mut owners: HashMap<Inc, usize> = HashMap::new();
    for (at, held) in &field.containers {
        owners.extend(
            held.head
                .router
                .entries()
                .iter()
                .map(|entry| (entry.inc, *at)),
        );
    }
    for (address, _, head) in heads.iter() {
        if let Some(at) = field.slot(address) {
            for entry in head.router.entries() {
                owners.entry(entry.inc).or_insert(at);
            }
        }
    }
    let placed: Vec<Option<usize>> = {
        let made: HashMap<Inc, &Map> = maps.iter().map(|map| (map.inc, map)).collect();
        maps.iter()
            .map(|map| owner(&mut owners, &made, map.inc))
            .collect()
    };
    for (map, at) in maps.into_iter().zip(placed) {
        let head = at
            .and_then(|at| field.containers.get(&at))
            .map(|held| &held.address)
            .and_then(|address| heads.iter_mut().find(|(held, _, _)| held == address))
            .ok_or_else(|| broken("a re-key map no container's router reaches"))?;
        head.2.maps.push(map);
    }
    Ok(())
}

/// docs/spec/fields/log.yaml, Repointed
fn owner(owners: &mut HashMap<Inc, usize>, made: &HashMap<Inc, &Map>, inc: Inc) -> Option<usize> {
    if let Some(at) = owners.get(&inc) {
        return Some(*at);
    }
    let map = made.get(&inc)?;
    let at = map.entries.iter().find_map(|entry| {
        (entry.inc != inc)
            .then(|| owner(owners, made, entry.inc))
            .flatten()
    })?;
    owners.insert(inc, at);
    Some(at)
}

/// docs/spec/sync/link.yaml, Folded
fn unhead_unfolded(field: &mut Chars, done: &[i64]) -> Out<()> {
    let mut spans = Vec::new();
    for counter in done {
        let Some(record) = field.records.get(counter) else {
            continue;
        };
        for insert in record.inserts() {
            for k in 0..insert.len {
                let Ok((piece, item)) = field.view.piece(insert.handle + k) else {
                    continue;
                };
                if piece.state() != State::Own {
                    continue;
                }
                if let Some((run, off)) = field.view.key(piece) {
                    spans.push(Span {
                        run: Run::clone(run),
                        off: off + i64::from(item),
                        len: 1,
                    });
                }
            }
        }
    }
    if spans.is_empty() {
        return Ok(());
    }
    let own = field.own.unwrap_or(0);
    let router = field.view.router.clone();
    let ops = [Op::Delete { spans }];
    field.apply(
        &[(own, None, ops.as_slice())],
        Vec::new(),
        router,
        field.own,
    )?;
    Ok(())
}
