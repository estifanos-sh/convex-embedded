//! docs/spec/sync/link.yaml, Called, Folded; docs/spec/sync/push.yaml, Serial

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::ControlFlow;
use std::rc::Rc;
use std::sync::Arc;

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
    Answered, Chars, Containers, Dot, Field, Handle, Head, Mutation, Phase, Place, State, Unkeyed,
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

/// docs/spec/fields/log.yaml, Confirmed
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Page {
    pub row: Option<Version>,
    pub digest: u128,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug)]
pub enum Chunks {
    Unstarted {
        page: Page,
        /// docs/spec/fields/log.yaml, Born
        own: Option<u32>,
        /// docs/spec/fields/log.yaml, Confirmed
        value: Option<Arc<Value>>,
    },
    Started {
        control: Version,
        /// docs/spec/fields/log.yaml, Confirmed
        seed: u128,
        /// docs/spec/fields/log.yaml, Reseeded
        seeded: Option<Version>,
        page: Page,
        /// docs/spec/sync/link.yaml, Folded
        writer: Writer,
        own: Option<u32>,
        /// docs/spec/sync/link.yaml, Folded
        members: Vec<Named>,
        /// docs/spec/sync/reclaim.yaml, Ahead
        folded: Option<i64>,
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
        /// docs/spec/fields/merge.yaml, Floor
        retired: Option<Inc>,
        /// docs/spec/fields/log.yaml, Raw
        raw: Option<Box<Value>>,
    },
    Folds(Vec<Kept>),
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug)]
pub struct Kept {
    pub counter: u32,
    pub nonce: u64,
    pub next: Inc,
    pub followed: Followed,
    /// docs/spec/fields/log.yaml, Follow
    pub entries: Vec<(Inc, u32)>,
}

impl Chunks {
    /// docs/spec/sync/pages.yaml, Abreast
    #[must_use]
    pub(crate) fn fits(
        mut self,
        (named, adopted): (Option<Version>, bool),
        (at, reseeded): (Option<Version>, bool),
    ) -> Option<Self> {
        let Self::Started {
            control, landing, ..
        } = &mut self
        else {
            return (at.is_none() || named == at).then_some(self);
        };
        if Some(*control) == at {
            if !matches!(landing, Delivery::Chunks { raw: Some(_), .. }) {
                *landing = Delivery::Folds(Vec::new());
            }
            return Some(self);
        }
        let every = named.is_none_or(|named| adopted && named != *control);
        let since = match (at, named) {
            (Some(at), Some(named)) => {
                at == named || (!reseeded && !adopted && named.counter <= at.counter)
            }
            _ => false,
        };
        (every || since).then_some(self)
    }
}

/// docs/spec/sync/peers.yaml, Indexed, Status
#[derive(Clone, Debug)]
pub struct Named {
    pub writer: String,
    pub admission: Admission,
    /// docs/spec/sync/peers.yaml, Placed
    pub folded: Option<i64>,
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
    /// docs/spec/fields/kinds.yaml, Composed
    pub docs: Vec<(u32, Vec<u8>)>,
    /// docs/spec/fields/kinds.yaml, Composed; docs/spec/fields/log.yaml, Repointed
    pub maps: Vec<Map>,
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
            Self::Invariant => value::Stated::embedded_invariant(),
            Self::Rejected => value::Stated::embedded_rejected(),
            Self::LimitExceeded => value::Stated::embedded_inadmissible_limit_exceeded(),
        }
    }
}

/// docs/spec/sync/peers.yaml, Markers, Indexed, Moved; docs/spec/sync/reclaim.yaml, Sealed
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
    pub ready: Option<u64>,
    pub index: Option<u32>,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug, Default)]
pub struct Transition {
    pub ts: u64,
    pub pages: Vec<(String, Page)>,
    /// docs/spec/fields/log.yaml, Confirmed
    pub rows: Vec<(String, u128, Value)>,
    pub chunks: Vec<(String, Chunks)>,
    /// docs/spec/sync/link.yaml, Folded
    pub status: Vec<(Writer, String, Admission)>,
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
    /// docs/spec/fields/log.yaml, Flipped
    Rekeyed,
}

/// docs/spec/fields/log.yaml, Reseeded, Flipped
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seeded {
    /// docs/spec/fields/log.yaml, Reseeded
    Landed,
    /// docs/spec/fields/log.yaml, Flipped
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
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug, Default)]
struct Tracks {
    tracked: BTreeMap<Dot, Tracked>,
    /// docs/spec/principles.yaml, Cost
    unfolded: BTreeSet<(Writer, u64, Dot)>,
    /// docs/spec/principles.yaml, Cost
    folded: BTreeSet<(u64, Dot)>,
    /// docs/spec/principles.yaml, Cost
    writers: BTreeMap<Writer, usize>,
    owned: usize,
}

const LOWEST: Dot = Dot {
    place: Place::Own,
    counter: i64::MIN,
};

const HIGHEST: Dot = Dot {
    place: Place::Member(u32::MAX),
    counter: i64::MAX,
};

impl Tracks {
    fn count(&mut self, dot: Dot, tracked: &Tracked, by: isize) {
        let writers = self.writers.entry(tracked.writer).or_default();
        *writers = writers.saturating_add_signed(by);
        if *writers == 0 {
            self.writers.remove(&tracked.writer);
        }
        if dot.owned().is_some() && !tracked.retracted {
            self.owned = self.owned.saturating_add_signed(by);
        }
    }

    fn insert(&mut self, dot: Dot, tracked: Tracked) {
        self.remove(&dot);
        self.count(dot, &tracked, 1);
        match tracked.folded {
            None => {
                self.unfolded.insert((tracked.writer, tracked.ts, dot));
            }
            Some(at) if !tracked.retracted => {
                self.folded.insert((at, dot));
            }
            Some(_) => {}
        }
        self.tracked.insert(dot, tracked);
    }

    fn remove(&mut self, dot: &Dot) -> Option<Tracked> {
        let tracked = self.tracked.remove(dot)?;
        self.count(*dot, &tracked, -1);
        match tracked.folded {
            None => {
                self.unfolded.remove(&(tracked.writer, tracked.ts, *dot));
            }
            Some(at) => {
                self.folded.remove(&(at, *dot));
            }
        }
        Some(tracked)
    }

    fn unfolded(&self, writer: Writer, through: u64) -> impl Iterator<Item = Dot> + '_ {
        self.unfolded
            .range((writer, 0, LOWEST)..=(writer, through, HIGHEST))
            .map(|(_, _, dot)| *dot)
    }

    fn done(&self, through: u64) -> impl Iterator<Item = Dot> + '_ {
        self.folded
            .range(..=(through, HIGHEST))
            .map(|(_, dot)| *dot)
    }
}

/// docs/spec/sync/link.yaml, Folded; docs/spec/principles.yaml, Cost
#[derive(Clone, Debug, Default)]
struct Awaited {
    base: Arc<Tracks>,
    staged: Option<Staged>,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Clone, Debug, Default)]
struct Staged {
    index: Tracks,
    hidden: BTreeSet<Dot>,
    /// docs/spec/principles.yaml, Cost
    gone: Tracks,
}

impl Awaited {
    fn stage(&self) -> Self {
        Self {
            base: Arc::clone(&self.base),
            staged: Some(Staged::default()),
        }
    }

    fn absorb(&mut self) {
        let Some(staged) = self.staged.take() else {
            return;
        };
        crate::visit(staged.hidden.len() + staged.index.tracked.len());
        let base = Arc::make_mut(&mut self.base);
        for dot in &staged.hidden {
            base.remove(dot);
        }
        for (dot, tracked) in staged.index.tracked {
            base.insert(dot, tracked);
        }
    }

    fn get(&self, dot: &Dot) -> Option<&Tracked> {
        match &self.staged {
            Some(staged) if staged.hidden.contains(dot) => staged.index.tracked.get(dot),
            Some(staged) => staged
                .index
                .tracked
                .get(dot)
                .or_else(|| self.base.tracked.get(dot)),
            None => self.base.tracked.get(dot),
        }
    }

    fn contains(&self, dot: &Dot) -> bool {
        self.get(dot).is_some()
    }

    fn len(&self) -> usize {
        match &self.staged {
            Some(staged) => {
                self.base.tracked.len() + staged.index.tracked.len() - staged.gone.tracked.len()
            }
            None => self.base.tracked.len(),
        }
    }

    fn remove(&mut self, dot: &Dot) -> Option<Tracked> {
        let Some(staged) = &mut self.staged else {
            return Arc::make_mut(&mut self.base).remove(dot);
        };
        if let Some(tracked) = staged.index.remove(dot) {
            return Some(tracked);
        }
        let tracked = *self.base.tracked.get(dot)?;
        if staged.hidden.insert(*dot) {
            staged.gone.insert(*dot, tracked);
            return Some(tracked);
        }
        None
    }

    fn insert(&mut self, dot: Dot, tracked: Tracked) {
        self.remove(&dot);
        match &mut self.staged {
            Some(staged) => staged.index.insert(dot, tracked),
            None => Arc::make_mut(&mut self.base).insert(dot, tracked),
        }
    }

    /// docs/spec/sync/link.yaml, Folded
    fn fold(&mut self, dot: Dot, at: u64) {
        if let Some(mut tracked) = self.get(&dot).copied()
            && tracked.folded.is_none()
        {
            tracked.folded = Some(at);
            self.insert(dot, tracked);
        }
    }

    fn holds(&self, writer: Writer) -> bool {
        let of = |index: &Tracks| index.writers.get(&writer).copied().unwrap_or(0);
        match &self.staged {
            Some(staged) => of(&self.base) + of(&staged.index) > of(&staged.gone),
            None => of(&self.base) > 0,
        }
    }

    fn writers(&self) -> Vec<Writer> {
        let mut writers: Vec<Writer> = self.base.writers.keys().copied().collect();
        if let Some(staged) = &self.staged {
            writers.extend(staged.index.writers.keys());
            writers.sort_unstable();
            writers.dedup();
        }
        crate::visit(writers.len());
        writers.retain(|writer| self.holds(*writer));
        writers
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    fn lags(&self) -> bool {
        match &self.staged {
            Some(staged) => self.base.owned + staged.index.owned > staged.gone.owned,
            None => self.base.owned > 0,
        }
    }

    fn last(&self) -> Option<Dot> {
        let base = self.base.tracked.keys().rev().find(|dot| {
            self.staged
                .as_ref()
                .is_none_or(|staged| !staged.hidden.contains(*dot))
        });
        let staged = self
            .staged
            .as_ref()
            .and_then(|staged| staged.index.tracked.keys().next_back());
        base.into_iter().chain(staged).max().copied()
    }

    fn sources(&self) -> impl Iterator<Item = (&Tracks, Option<&BTreeSet<Dot>>)> {
        std::iter::once((
            &*self.base,
            self.staged.as_ref().map(|staged| &staged.hidden),
        ))
        .chain(self.staged.as_ref().map(|staged| (&staged.index, None)))
    }

    /// docs/spec/sync/link.yaml, Folded
    fn unfolded(&self, writer: Writer, through: u64) -> Vec<(Dot, Tracked)> {
        let mut out = Vec::new();
        for (index, hidden) in self.sources() {
            for dot in index.unfolded(writer, through) {
                crate::visit(1);
                if hidden.is_some_and(|hidden| hidden.contains(&dot)) {
                    continue;
                }
                if let Some(tracked) = index.tracked.get(&dot) {
                    out.push((dot, *tracked));
                }
            }
        }
        out
    }

    fn done(&self, through: u64) -> Vec<Dot> {
        let mut out = Vec::new();
        for (index, hidden) in self.sources() {
            for dot in index.done(through) {
                crate::visit(1);
                if hidden.is_none_or(|hidden| !hidden.contains(&dot)) {
                    out.push(dot);
                }
            }
        }
        out
    }
}

/// docs/spec/principles.yaml, Cost
#[derive(Clone, Debug)]
struct Layer<K, V> {
    base: Arc<BTreeMap<K, V>>,
    over: Option<BTreeMap<K, Option<V>>>,
}

impl<K, V> Default for Layer<K, V> {
    fn default() -> Self {
        Self {
            base: Arc::default(),
            over: None,
        }
    }
}

impl<K: Ord + Clone, V: Clone> Layer<K, V> {
    fn stage(&self) -> Self {
        Self {
            base: Arc::clone(&self.base),
            over: Some(BTreeMap::new()),
        }
    }

    fn absorb(&mut self) {
        let Some(over) = self.over.take() else {
            return;
        };
        crate::visit(over.len());
        let base = Arc::make_mut(&mut self.base);
        for (key, value) in over {
            match value {
                Some(value) => base.insert(key, value),
                None => base.remove(&key),
            };
        }
    }

    fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: std::borrow::Borrow<Q>,
    {
        match self.over.as_ref().and_then(|over| over.get(key)) {
            Some(value) => value.as_ref(),
            None => self.base.get(key),
        }
    }

    fn contains_key<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: std::borrow::Borrow<Q>,
    {
        self.get(key).is_some()
    }

    fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let Some(over) = &mut self.over else {
            return Arc::make_mut(&mut self.base).get_mut(key);
        };
        if !over.contains_key(key) {
            let value = self.base.get(key)?.clone();
            over.insert(key.clone(), Some(value));
        }
        over.get_mut(key)?.as_mut()
    }

    fn insert(&mut self, key: K, value: V) -> Option<V> {
        let was = self.get(&key).cloned();
        match &mut self.over {
            Some(over) => {
                over.insert(key, Some(value));
            }
            None => {
                Arc::make_mut(&mut self.base).insert(key, value);
            }
        }
        was
    }

    fn remove<Q: Ord + ToOwned<Owned = K> + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: std::borrow::Borrow<Q>,
    {
        let was = self.get(key).cloned()?;
        match &mut self.over {
            Some(over) if self.base.contains_key(key) => {
                over.insert(key.to_owned(), None);
            }
            Some(over) => {
                over.remove(key);
            }
            None => {
                Arc::make_mut(&mut self.base).remove(key);
            }
        }
        Some(was)
    }

    fn is_empty(&self) -> bool {
        let Some(over) = &self.over else {
            return self.base.is_empty();
        };
        let (added, ended) = over.iter().fold((0, 0), |(added, ended), (key, value)| {
            match (value.is_some(), self.base.contains_key(key)) {
                (true, false) => (added + 1, ended),
                (false, true) => (added, ended + 1),
                _ => (added, ended),
            }
        });
        self.base.len() + added == ended
    }

    fn keys(&self) -> Vec<K> {
        crate::visit(self.base.len() + self.over.as_ref().map_or_default(BTreeMap::len));
        let mut keys: Vec<K> = self
            .base
            .keys()
            .filter(|key| {
                self.over
                    .as_ref()
                    .is_none_or(|over| !over.contains_key(*key))
            })
            .cloned()
            .collect();
        if let Some(over) = &self.over {
            keys.extend(
                over.iter()
                    .filter(|(_, value)| value.is_some())
                    .map(|(key, _)| key.clone()),
            );
            keys.sort_unstable();
        }
        keys
    }

    fn ended(&self) -> Vec<K> {
        self.over
            .iter()
            .flatten()
            .filter(|(key, value)| value.is_none() && self.base.contains_key(*key))
            .map(|(key, _)| key.clone())
            .collect()
    }
}

/// docs/spec/sync/link.yaml, Folded
pub type Fields = BTreeMap<String, Field>;

fn field<'f>(fields: &'f mut Fields, name: &str) -> Out<&'f mut Field> {
    fields.get_mut(name).ok_or_else(|| broken("a held field"))
}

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
pub(crate) type Rows = BTreeMap<String, (u128, Arc<Value>)>;

/// docs/spec/sync/pages.yaml, Abreast
pub(crate) struct Told {
    pub version: Option<Version>,
    pub adopted: bool,
    pub pair: Option<Page>,
    pub members: Vec<Writer>,
}

/// docs/spec/sync/link.yaml, Folded
struct Hold {
    /// docs/spec/fields/log.yaml, Raw
    answered: Option<(Option<Version>, Page)>,
    /// docs/spec/fields/log.yaml, Reseeded
    adopted: bool,
    /// docs/spec/sync/link.yaml, Folded
    page: Option<Page>,
    /// docs/spec/sync/link.yaml, Folded
    paged: u64,
    /// docs/spec/fields/log.yaml, Confirmed
    refused: bool,
    /// docs/spec/sync/link.yaml, Folded
    chunked: u64,
    /// docs/spec/sync/link.yaml, Folded
    landed: Option<(Writer, u64)>,
    pending: Awaited,
    /// docs/spec/fields/log.yaml, Issued
    issued: Layer<i64, ()>,
    /// docs/spec/sync/link.yaml, Folded
    /// docs/spec/fields/log.yaml, Confirmed
    row: Option<(u128, Arc<Value>, Option<Respelled>)>,
    /// docs/spec/fields/log.yaml, Reseeded, Flipped
    seeded: Seeded,
    /// docs/spec/sync/peers.yaml, Status
    statused: Vec<(Writer, Admission)>,
    /// docs/spec/sync/reclaim.yaml, Owners
    naming: Layer<Writer, ()>,
    /// docs/spec/sync/reclaim.yaml, Owners
    unnamed_from: u64,
    rooms: Roomed,
    /// docs/spec/sync/link.yaml, Folded
    fresh: u64,
    /// docs/spec/mutations/revisions.yaml, Patch
    framed: i64,
    /// docs/spec/sync/reclaim.yaml, Wait
    unanswered: i64,
    /// docs/spec/sync/pages.yaml, Restated
    brought: Option<Version>,
}

/// docs/spec/sync/peers.yaml, Tied, Indexed
#[derive(Clone, Debug, Default)]
struct Roomed {
    /// docs/spec/sync/link.yaml, Folded
    records: BTreeMap<Dot, (Writer, Option<u64>)>,
    /// docs/spec/sync/peers.yaml, Tied, Status
    told: BTreeSet<(u64, Dot)>,
    /// docs/spec/sync/peers.yaml, Tied, Status
    writers: BTreeMap<Writer, usize>,
    /// docs/spec/sync/peers.yaml, Tied, Status
    unnamed: Layer<Writer, ()>,
}

impl Roomed {
    /// docs/spec/sync/peers.yaml, Tied, Status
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
            self.unnamed.insert(writer, ());
        }
    }

    /// docs/spec/sync/peers.yaml, Tied, Status
    fn release(&mut self, writer: Writer) {
        if let Some(count) = self.writers.get_mut(&writer) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.writers.remove(&writer);
                self.unnamed.remove(&writer);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Tied, Status
    fn tell(&mut self, dot: Dot, ts: u64) {
        if let Some((_, told @ None)) = self.records.get_mut(&dot) {
            *told = Some(ts);
            self.told.insert((ts, dot));
        }
    }

    /// docs/spec/sync/peers.yaml, Tied, Status
    fn take(&mut self, dot: Dot) {
        if let Some((writer, told)) = self.records.remove(&dot) {
            if let Some(ts) = told {
                self.told.remove(&(ts, dot));
            }
            self.release(writer);
        }
    }

    /// docs/spec/sync/peers.yaml, Tied, Status
    fn telling(&self) -> bool {
        !self.told.is_empty()
    }
}

/// docs/spec/sync/reclaim.yaml, Wait
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admits {
    /// docs/spec/sync/reclaim.yaml, Wait
    Own,
    /// docs/spec/sync/reclaim.yaml, Ahead
    Any { folded: i64, own: Option<u32> },
    /// docs/spec/sync/reclaim.yaml, Wait
    Wait { from: i64 },
}

/// docs/spec/sync/reclaim.yaml, Owners
#[derive(Clone, Default)]
struct Passed {
    waits: BTreeMap<String, BTreeMap<Writer, i64>>,
    /// docs/spec/principles.yaml, Cost
    by: BTreeMap<Writer, BTreeSet<String>>,
    ended: BTreeSet<String>,
    grown: BTreeSet<Writer>,
}

impl Passed {
    fn file(&mut self, name: &str, writer: Writer, start: i64) {
        crate::visit(1);
        self.waits
            .entry(name.to_owned())
            .or_default()
            .insert(writer, start);
        self.by.entry(writer).or_default().insert(name.to_owned());
    }

    fn end(&mut self, name: &str) {
        let Some(filed) = self.waits.remove(name) else {
            return;
        };
        crate::visit(filed.len());
        for writer in filed.keys() {
            if let Some(names) = self.by.get_mut(writer) {
                names.remove(name);
                if names.is_empty() {
                    self.by.remove(writer);
                }
            }
        }
    }

    fn unfile(&mut self, name: &str) {
        self.end(name);
        self.ended.insert(name.to_owned());
    }

    fn take(&mut self, writer: Writer) -> Vec<(String, i64)> {
        let names = self.by.remove(&writer).unwrap_or_default();
        crate::visit(names.len());
        names
            .into_iter()
            .filter_map(|name| {
                let filed = self.waits.get_mut(&name)?;
                let start = filed.remove(&writer)?;
                if filed.is_empty() {
                    self.waits.remove(&name);
                }
                Some((name, start))
            })
            .collect()
    }

    fn of(&self, writer: Writer) -> impl Iterator<Item = (&str, i64)> {
        self.by
            .get(&writer)
            .into_iter()
            .flatten()
            .filter_map(move |name| {
                crate::visit(1);
                let start = self.waits.get(name)?.get(&writer)?;
                Some((name.as_str(), *start))
            })
    }

    fn absorb(&mut self, staged: Self) {
        for writer in staged.grown {
            self.take(writer);
        }
        for name in &staged.ended {
            self.end(name);
        }
        for (name, filed) in staged.waits {
            for (writer, start) in filed {
                self.file(&name, writer, start);
            }
        }
    }
}

/// docs/spec/sync/reclaim.yaml, Wait, Owners
#[derive(Default)]
struct Scan {
    passed: Vec<(Writer, i64)>,
    unanswered: Option<i64>,
}

/// docs/spec/sync/reclaim.yaml, Wait
#[derive(Clone)]
struct Deferred {
    chunks: Rc<Chunks>,
    ts: u64,
    /// docs/spec/sync/reclaim.yaml, Owners
    from: i64,
}

impl Hold {
    /// docs/spec/fields/log.yaml, Digested, Reseeded
    fn pair(&self, held: &Field) -> Pair {
        let (control, row) = self.answered.map_or_else(
            || (held.control(), None),
            |(control, page)| (control, page.row),
        );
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

/// docs/spec/sync/link.yaml, Counted
#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub calls: u64,
    pub fenced: u64,
    pub records: u64,
    /// docs/spec/sync/link.yaml, Counted
    pub walked: u64,
    /// docs/spec/sync/link.yaml, Counted
    pub deferred: u64,
}

pub(crate) struct Prepared {
    pub call: Call,
    flight: Flight,
}

/// docs/spec/sync/link.yaml, Called
#[derive(Clone)]
struct Flight {
    records: Vec<(u64, String, i64)>,
    verdicted: usize,
}

/// docs/spec/sync/link.yaml, Folded
#[derive(Default)]
pub struct Verdicted {
    pub settled: Vec<Settled>,
    pub shown: BTreeSet<String>,
    pub decided: Decided,
}

/// docs/spec/storage/end.md, Failed
#[derive(Default)]
pub struct Decided {
    records: usize,
    moves: Vec<Move>,
}

struct Move {
    name: String,
    counter: i64,
    becomes: Becomes,
}

enum Becomes {
    Kept(Tracked),
    Refused,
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
    flight: Option<Flight>,
    /// docs/spec/sync/link.yaml, Called
    flown: Writer,
    whole: bool,
    seen: u64,
    /// docs/spec/sync/link.yaml, Folded
    dirty: Option<BTreeSet<String>>,
    /// docs/spec/fields/sequencer.yaml, Lag
    moved: Option<BTreeSet<String>>,
    lagged: BTreeSet<String>,
    /// docs/spec/sync/link.yaml, Folded
    behind: Option<(i64, String)>,
    /// docs/spec/sync/reclaim.yaml, Wait
    pub heard: Option<(Writer, u64)>,
    /// docs/spec/sync/reclaim.yaml, Owners
    admitted: BTreeMap<Writer, u64>,
    /// docs/spec/sync/reclaim.yaml, Owners
    passed: Passed,
    /// docs/spec/sync/peers.yaml, Status
    drained: BTreeSet<String>,
    /// docs/spec/sync/pages.yaml, Applied
    retracting: BTreeSet<(u64, String, i64)>,
    /// docs/spec/sync/reclaim.yaml, Wait
    deferred: Layer<String, Deferred>,
    pub counts: Counts,
}

/// docs/spec/sync/pages.yaml, Applied
pub struct Retracted {
    through: u64,
    reborn: Vec<String>,
}

/// docs/spec/sync/link.yaml, Folded
pub struct Delta {
    edits: Held,
    left: Vec<(String, Dot)>,
    call: Called,
}

/// docs/spec/sync/link.yaml, Called
enum Called {
    Unanswered,
    Answered,
}

impl Delta {
    const fn called(edits: Held, left: Vec<(String, Dot)>, call: Called) -> Self {
        Self { edits, left, call }
    }
}

impl Held {
    #[must_use]
    pub fn new(writer: Writer) -> Self {
        Self {
            writer,
            retired: Vec::new(),
            fields: BTreeMap::new(),
            flight: None,
            flown: writer,
            whole: false,
            seen: 0,
            passed: Passed::default(),
            drained: BTreeSet::new(),
            dirty: None,
            moved: None,
            lagged: BTreeSet::new(),
            behind: None,
            heard: None,
            admitted: BTreeMap::new(),
            retracting: BTreeSet::new(),
            deferred: Layer::default(),
            counts: Counts::default(),
        }
    }

    /// docs/spec/sync/push.yaml, Lost; docs/spec/fields/log.yaml, Prepared
    #[must_use]
    pub fn resume(
        writer: Writer,
        minted: &[Resumed],
        placed: Vec<storage::PlacedHeld>,
        (left, ts): (Vec<storage::LeftHeld>, u64),
    ) -> Self {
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
                    .insert((0, record.name.clone(), record.counter));
            }
        }
        held.placed(placed);
        held.left(left, ts);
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
                adopted: false,
                page: None,
                paged: 0,
                refused: false,
                chunked: 0,
                landed: None,
                pending: Awaited::default(),
                issued: Layer::default(),
                row: None,
                seeded: Seeded::Landed,
                statused: Vec::new(),
                naming: Layer::default(),
                unnamed_from: 0,
                rooms: Roomed::default(),
                fresh: 0,
                framed: 0,
                unanswered: i64::MIN,
                brought: None,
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
    pub fn keys(&mut self, fields: &mut Fields, name: &str, counter: i64) -> Out<bool> {
        self.hold(name);
        let held = field(fields, name)?;
        let holding = self
            .fields
            .get_mut(name)
            .ok_or_else(|| broken("a held field"))?;
        let decided = self
            .deferred
            .get(name)
            .is_some_and(|Deferred { chunks, .. }| match self.heard {
                Some((front, _)) if front != self.writer => true,
                _ => matches!(&**chunks, Chunks::Started { writer, folded: Some(folded), .. }
                if *writer == self.writer
                    && self.heard.is_some_and(|(current, _)| current == *writer)
                    && counter <= *folded),
            });
        let keyed = match holding.answered {
            _ if decided => true,
            Some(_) if !held.seeded() => true,
            Some((None, page)) if Self::agrees(holding) || holding.chunked > holding.paged => {
                if held.origin() == Some(page.digest) {
                    held.stand();
                }
                true
            }
            // docs/spec/fields/log.yaml, Unlanded
            Some((Some(_), _)) => {
                holding.answered = None;
                mark(&mut self.dirty, name);
                held.seeded()
            }
            None | Some((None, _)) => held.seeded(),
        };
        Ok(keyed)
    }

    /// docs/spec/fields/log.yaml, Sown, Flipped
    #[must_use]
    pub fn sown(&self, fields: &Fields, name: &str) -> bool {
        let seeded = fields.get(name).is_some_and(|field| {
            matches!(field, Field::Text(_)) && field.origin().is_some() && field.control().is_none()
        });
        seeded
            && self.fields.get(name).is_some_and(|holding| {
                holding.answered.is_none() && holding.seeded == Seeded::Landed
            })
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
        self.deferred.keys()
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    pub fn hear(
        &self,
        fields: &mut Fields,
        heard: Option<(Writer, u64)>,
    ) -> Out<(Vec<Settled>, Delta)> {
        let names = self.deferred.keys();
        let mut edits = self.stage(names.clone(), heard);
        let settled = edits.release(fields, self, names)?;
        let left = edits.told(self, fields)?;
        Ok((settled, Delta::called(edits, left, Called::Unanswered)))
    }

    /// docs/spec/fields/log.yaml, Unshown
    pub fn unshown(&mut self, fields: &mut Fields, names: &[String]) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        for name in names {
            let counters = fields
                .get(name)
                .map_or_else(Vec::new, storage::held::Field::unsent);
            if counters.is_empty() {
                continue;
            }
            mark(&mut self.dirty, name);
            for counter in &counters {
                settled.extend(refusal(fields, name, *counter, Code::Rejected)?);
                if let Some(holding) = self.fields.get_mut(name) {
                    holding.pending.remove(&Dot::own(*counter));
                }
            }
            field(fields, name)?.refuse(&counters)?;
        }
        Ok(settled)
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
    pub fn moving(&self, transition: &Transition, heard: Option<(Writer, u64)>) -> Vec<String> {
        let mut names = Self::touched(transition);
        names.extend(self.stirring(heard));
        names.sort_unstable();
        names.dedup();
        names
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn stirred(&self, source: &Self) -> Vec<String> {
        let mut stirred = source.stirring(self.heard);
        stirred.extend(
            self.dirty
                .iter()
                .flatten()
                .filter(|name| self.deferred.contains_key(*name))
                .cloned(),
        );
        stirred.sort_unstable();
        stirred.dedup();
        stirred
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    #[must_use]
    pub fn stirring(&self, heard: Option<(Writer, u64)>) -> Vec<String> {
        match &self.dirty {
            Some(dirty) if heard == self.heard => {
                crate::visit(dirty.len());
                dirty
                    .iter()
                    .filter(|name| self.deferred.contains_key(*name))
                    .cloned()
                    .collect()
            }
            _ => self.deferred.keys(),
        }
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn touched(transition: &Transition) -> Vec<String> {
        let mut names: BTreeSet<&String> = BTreeSet::new();
        names.extend(transition.chunks.iter().map(|(name, _)| name));
        names.extend(transition.status.iter().map(|(_, name, _)| name));
        names.extend(transition.pages.iter().map(|(name, _)| name));
        names.extend(transition.current.iter());
        names.extend(transition.refused.iter());
        names.into_iter().cloned().collect()
    }

    /// docs/spec/sync/peers.yaml, Tied, Status
    #[must_use]
    pub fn placing(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(|holding| {
            holding
                .pending
                .last()
                .is_some_and(|dot| dot.owned().is_none())
                || holding.rooms.telling()
        })
    }

    /// docs/spec/sync/peers.yaml, Enrolled
    pub fn placed(&mut self, held: Vec<storage::PlacedHeld>) {
        for placed in held {
            self.hold(&placed.field);
            mark(&mut self.dirty, &placed.field);
            if let Some(holding) = self.fields.get_mut(&placed.field) {
                holding.rooms.place(placed.dot, placed.writer);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Dropped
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

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub const fn dirtied(&self) -> Option<&BTreeSet<String>> {
        self.dirty.as_ref()
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.fields.keys().cloned().collect()
    }

    #[must_use]
    pub const fn busy(&self) -> bool {
        self.flight.is_some()
    }

    /// docs/spec/sync/pages.yaml, Applied
    #[must_use]
    pub fn retracts(&self, through: u64) -> bool {
        self.retracting
            .first()
            .is_some_and(|(ts, _, _)| *ts <= through)
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn retracted(&self, through: u64) -> Vec<String> {
        let names: BTreeSet<&String> = self
            .retracting
            .iter()
            .inspect(|_| crate::visit(1))
            .take_while(|(ts, _, _)| *ts <= through)
            .map(|(_, name, _)| name)
            .collect();
        names.into_iter().cloned().collect()
    }

    /// docs/spec/fields/log.yaml, Unstarted
    pub fn retract(&self, fields: &mut Fields, through: u64) -> Out<Retracted> {
        let mut by: BTreeMap<&String, Vec<i64>> = BTreeMap::new();
        for (_, name, counter) in self
            .retracting
            .iter()
            .take_while(|(ts, _, _)| *ts <= through)
        {
            by.entry(name).or_default().push(*counter);
        }
        let mut reborn = Vec::new();
        for (name, counters) in by {
            let Some(held) = fields.get_mut(name) else {
                continue;
            };
            held.refuse(&counters)?;
            if let Some(holding) = self.fields.get(name)
                && holding.rebirth(held)?
            {
                reborn.push(name.clone());
            }
        }
        Ok(Retracted { through, reborn })
    }

    /// docs/spec/fields/log.yaml, Unstarted
    pub fn unpend(&mut self, Retracted { through, reborn }: Retracted) {
        let kept = self
            .retracting
            .split_off(&(through.saturating_add(1), String::new(), i64::MIN));
        for (_, name, counter) in std::mem::replace(&mut self.retracting, kept) {
            if let Some(holding) = self.fields.get_mut(&name) {
                holding.pending.remove(&Dot::own(counter));
            }
            mark(&mut self.dirty, &name);
        }
        for name in reborn {
            if let Some(holding) = self.fields.get_mut(&name) {
                holding.row = None;
            }
        }
    }

    /// docs/spec/sync/link.yaml, Called
    pub fn minted(
        &mut self,
        fields: &mut Fields,
        name: &str,
        counter: i64,
        cursor: &mut Option<i64>,
    ) -> Out<(Vec<Edited>, Pair, bool)> {
        self.hold(name);
        let held = field(fields, name)?;
        let (from, limit) = if let Some(last) = cursor.filter(|last| *last < counter) {
            (last + 1, 1)
        } else {
            let mut walked = 0;
            let limit = held
                .recorded()
                .inspect(|_| walked += 1)
                .filter(|record| record.stage.phase() != Phase::Sent)
                .take_while(|record| record.counter <= counter)
                .count();
            self.counts.walked += walked;
            (i64::MIN, limit)
        };
        *cursor = Some(counter);
        let writer = held.writer_of(counter).unwrap_or(self.writer);
        let pair = self.holding(name)?.pair(held);
        let minted = held.mint(from, limit, writer, pair)?;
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
        let prepared = self.prepare(fields, entries, fence)?;
        Ok(self.sent(prepared))
    }

    pub(crate) fn prepare(
        &self,
        fields: &mut Fields,
        entries: &[(String, i64)],
        fence: bool,
    ) -> Out<Prepared> {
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
        let owners = field(fields, name)?.owners();
        let Some(holding) = self.fields.get_mut(name) else {
            return Ok(());
        };
        let from = if holding.naming.is_empty() {
            0
        } else {
            holding.unnamed_from
        };
        let mut grew = false;
        for writer in owners.unnamed_from(from) {
            grew |= holding.naming.insert(writer, ()).is_none();
        }
        holding.unnamed_from = owners.ordinal();
        if grew {
            mark(&mut self.dirty, name);
        }
        Ok(())
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn admit(
        &mut self,
        fields: &Fields,
        (name, writer, admission): (&str, Writer, Admission),
        source: &Self,
    ) {
        let (Some(ready), Some(held)) = (admission.ready, fields.get(name)) else {
            return;
        };
        if held.owners().retires(writer) {
            self.admit_ready(writer, ready, source);
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn admit_ready(&mut self, writer: Writer, ready: u64, source: &Self) {
        if self.ready(writer, source).is_none_or(|held| held < ready) {
            self.grow(writer, source);
        }
        let admitted = self.admitted.entry(writer).or_default();
        *admitted = (*admitted).max(ready);
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn grow(&mut self, writer: Writer, source: &Self) {
        let mut starts = self.passed.take(writer);
        if self.passed.grown.insert(writer) {
            starts.extend(
                source
                    .passed
                    .of(writer)
                    .filter(|(name, _)| !self.passed.ended.contains(*name))
                    .map(|(name, start)| (name.to_owned(), start)),
            );
        }
        for (name, start) in starts {
            if let Some(deferred) = self.deferred.get_mut(&name) {
                deferred.from = deferred.from.min(start);
            }
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn ready(&self, writer: Writer, source: &Self) -> Option<u64> {
        self.admitted
            .get(&writer)
            .into_iter()
            .chain(source.admitted.get(&writer))
            .max()
            .copied()
    }

    /// docs/spec/sync/link.yaml, Folded
    fn admit_members(&mut self, fields: &Fields, (name, chunks): (&str, &Chunks), source: &Self) {
        let (Chunks::Started { members, .. }, Some(held)) = (chunks, fields.get(name)) else {
            return;
        };
        for named in members {
            crate::visit(1);
            let writer = Hex::decode(&named.writer)
                .and_then(|bytes| bytes.try_into().ok())
                .map(Writer);
            if let (Some(writer), Some(ready)) = (writer, named.admission.ready)
                && held.owners().retires(writer)
            {
                self.admit_ready(writer, ready, source);
            }
        }
    }

    /// docs/spec/sync/link.yaml, Called
    fn carry(
        &self,
        fields: &mut Fields,
        chosen: Vec<(u64, String, i64)>,
        fence: bool,
    ) -> Out<Prepared> {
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
        let whole = self.whole;
        Ok(Prepared {
            call: Call {
                writer,
                records,
                pairs,
                fence,
                whole,
            },
            flight: Flight {
                records: chosen,
                verdicted: 0,
            },
        })
    }

    pub(crate) fn sent(&mut self, prepared: Prepared) -> Call {
        let Prepared { call, flight } = prepared;
        self.counts.calls += 1;
        self.counts.fenced += u64::from(call.fence);
        self.counts.records += call.records.len() as u64;
        self.whole = false;
        self.flight = Some(flight);
        self.flown = call.writer;
        call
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
    pub fn verdicts(&self, fields: &mut Fields, ts: u64, verdicts: Vec<Verdict>) -> Out<Verdicted> {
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
        verdicted.decided.records = records.len();
        Ok(verdicted)
    }

    /// docs/spec/sync/link.yaml, Called, Folded; docs/spec/storage/end.md, Failed
    pub fn decide(&mut self, Decided { records, moves }: Decided) {
        if let Some(flight) = &mut self.flight {
            flight.verdicted += records;
        }
        for Move {
            name,
            counter,
            becomes,
        } in moves
        {
            if let Some(holding) = self.fields.get_mut(&name) {
                holding.issued.remove(&counter);
            }
            let Becomes::Kept(tracked) = becomes else {
                continue;
            };
            mark(&mut self.dirty, &name);
            let Some(holding) = self.fields.get_mut(&name) else {
                continue;
            };
            holding.pending.insert(Dot::own(counter), tracked);
            if tracked.retracted {
                self.retracting.insert((tracked.ts, name, counter));
            }
        }
    }

    /// docs/spec/sync/link.yaml, Called, Folded; docs/spec/fields/log.yaml, Prepared
    fn verdict(
        &self,
        fields: &mut Fields,
        ts: u64,
        (_, name, counter): &(u64, String, i64),
        verdict: Verdict,
        verdicted: &mut Verdicted,
        leaving: &mut BTreeMap<String, Vec<i64>>,
    ) -> Out<()> {
        let writer = self.flown;
        let held = || self.fields.get(name).ok_or_else(|| broken("field"));
        let becomes = match verdict {
            Verdict::NotRun => {
                field(fields, name)?.keep(*counter);
                return Ok(());
            }
            verdict @ (Verdict::Applied | Verdict::Replaced | Verdict::Reminted(_)) => {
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
                let holding = held()?;
                if verdict == Verdict::Replaced {
                    verdicted.settled.extend(replaced(fields, name, *counter)?);
                }
                field(fields, name)?.answered(*counter);
                let landed = holding.issued.contains_key(counter)
                    || holding
                        .landed
                        .is_some_and(|(asked, landed)| asked == writer && ts <= landed);
                let folded = landed.then_some(holding.chunked);
                Becomes::Kept(Tracked::own(writer, ts, folded))
            }
            Verdict::Retracted => {
                field(fields, name)?.retracted(*counter);
                held()?;
                Becomes::Kept(Tracked {
                    retracted: true,
                    ..Tracked::own(writer, ts, None)
                })
            }
            Verdict::Refused(code) => {
                Self::refuse(fields, verdicted, leaving, (name, *counter), code)?;
                Becomes::Refused
            }
        };
        verdicted.decided.moves.push(Move {
            name: name.clone(),
            counter: *counter,
            becomes,
        });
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
    #[must_use]
    pub fn calling(&self, answer: &Answer, heard: Option<(Writer, u64)>) -> Vec<String> {
        let mut names = self.flying();
        names.extend(self.stirring(heard));
        if let Answer::Ran { chunks, .. } = answer {
            names.extend(chunks.iter().map(|(name, _)| name.clone()));
        }
        names.sort_unstable();
        names.dedup();
        names
    }

    /// docs/spec/sync/link.yaml, Folded; docs/spec/storage/end.md, Failed
    pub fn answer(
        &self,
        fields: &mut Fields,
        answer: Answer,
        heard: Option<(Writer, u64)>,
    ) -> Out<(Vec<Settled>, Delta)> {
        let mut edits = self.stage(self.calling(&answer, heard), heard);
        edits.flight.clone_from(&self.flight);
        edits.flown = self.flown;
        let mut settled = if heard == self.heard {
            Vec::new()
        } else {
            edits.release(fields, self, self.deferred.keys())?
        };
        settled.extend(edits.called(fields, answer, self)?);
        let left = edits.told(self, fields)?;
        Ok((settled, Delta::called(edits, left, Called::Answered)))
    }

    /// docs/spec/sync/link.yaml, Folded
    fn called(&mut self, fields: &mut Fields, answer: Answer, source: &Self) -> Out<Vec<Settled>> {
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
                let verdicted = self.verdicts(fields, ts, verdicts)?;
                self.decide(verdicted.decided);
                settled.extend(verdicted.settled);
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
            }
            Answer::Rekeyed => {
                for (_, name, counter) in flight.iter().skip(verdicted) {
                    field(fields, name)?.release(*counter)?;
                    let holding = self.holding(name)?;
                    holding.answered = None;
                    holding.seeded = Seeded::Owed;
                    mark(&mut self.dirty, name);
                }
            }
            Answer::Kept | Answer::Reclaimed => {
                for (_, name, counter) in flight.iter().skip(verdicted) {
                    field(fields, name)?.keep(*counter);
                }
            }
            Answer::Ran { ts, chunks, .. } => {
                settled.extend(self.answered(fields, (ts, chunks), &mut done, source)?);
            }
        }
        for name in done {
            if let (Some(holding), Some(held)) = (self.fields.get_mut(&name), fields.get_mut(&name))
            {
                mark(&mut self.dirty, &name);
                settled.extend(forget_folded(&name, holding, held)?);
            }
        }
        let stirred = self.stirred(source);
        settled.extend(self.release(fields, source, stirred)?);
        Ok(settled)
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn admits(
        &self,
        name: &str,
        chunks: &Chunks,
        held: &Field,
        (source, from): (&Self, i64),
        scan: &mut Scan,
    ) -> Admits {
        let mut from = from;
        if let Chunks::Started { .. } = chunks {
            match self.retired_waits(name, held, (source, from), &mut scan.passed) {
                ControlFlow::Break(from) => return Admits::Wait { from },
                ControlFlow::Continue(passed) => from = passed,
            }
            if self.heard.is_some_and(|(front, _)| front != self.writer) {
                return Admits::Own;
            }
        }
        let Chunks::Started {
            writer,
            folded: Some(folded),
            own,
            ..
        } = chunks
        else {
            return Admits::Own;
        };
        if *writer != self.writer || self.heard.is_none_or(|(current, _)| current != *writer) {
            return Admits::Own;
        }
        let holding = self.fields.get(name);
        let start = holding.map_or(i64::MIN, |holding| holding.unanswered);
        let mut next = start;
        let mut unanswered = None;
        for record in held.recorded_from(start) {
            crate::visit(1);
            if holding.is_none_or(|holding| !holding.pending.contains(&Dot::own(record.counter))) {
                unanswered = Some(record.counter);
                break;
            }
            next = record.counter.saturating_add(1);
        }
        scan.unanswered = Some(unanswered.unwrap_or(next));
        let any = Admits::Any {
            folded: *folded,
            own: *own,
        };
        match unanswered {
            Some(oldest) if *folded >= oldest => Admits::Wait { from },
            None if *folded > held.counter() => any,
            _ if held.copy().is_some() => any,
            _ => Admits::Own,
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    fn retired_waits(
        &self,
        name: &str,
        held: &Field,
        (source, mut from): (&Self, i64),
        passed: &mut Vec<(Writer, i64)>,
    ) -> ControlFlow<i64, i64> {
        let answered = self.fields.get(name).map(|holding| &holding.pending);
        let owners = held.owners();
        while let Some(first) = held.recorded_from(from).next() {
            crate::visit(1);
            let Some(retired) = owners.of(first.counter) else {
                return ControlFlow::Continue(first.counter);
            };
            let through = retired.through;
            if retired.writer == self.writer {
                from = through.saturating_add(1);
                continue;
            }
            if let Some(ready) = self.ready(retired.writer, source) {
                for record in held
                    .recorded_from(first.counter)
                    .take_while(|record| record.counter <= through)
                {
                    crate::visit(1);
                    if record.mutation.push.is_some_and(|push| push <= ready)
                        && answered
                            .is_none_or(|answered| !answered.contains(&Dot::own(record.counter)))
                    {
                        return ControlFlow::Break(record.counter);
                    }
                }
            }
            passed.push((retired.writer, first.counter));
            from = through.saturating_add(1);
        }
        ControlFlow::Continue(from)
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn arrive(
        &mut self,
        fields: &mut Fields,
        (name, chunks, from): (&str, Rc<Chunks>, i64),
        (ts, at): (u64, u64),
        source: &Self,
    ) -> Out<Vec<Settled>> {
        let mut scan = Scan::default();
        let admits = self.admits(
            name,
            &chunks,
            field(fields, name)?,
            (source, from),
            &mut scan,
        );
        let current = (admits == Admits::Own).then_some(self.writer);
        let Some(holding) = self.fields.get_mut(name) else {
            return Ok(Vec::new());
        };
        if let Some(unanswered) = scan.unanswered {
            holding.unanswered = unanswered;
        }
        let passed = scan.passed;
        if let Admits::Wait { from } = admits {
            self.counts.deferred += 1;
            for (writer, start) in passed {
                self.passed.file(name, writer, start);
            }
            self.deferred
                .insert(name.to_owned(), Deferred { chunks, ts, from });
            return Ok(Vec::new());
        }
        if self
            .deferred
            .get(name)
            .is_some_and(|deferred| deferred.ts <= ts)
        {
            self.deferred.remove(name);
            self.passed.unfile(name);
        }
        if let Admits::Any { folded, own } = admits {
            field(fields, name)?.copied(folded, own);
        }
        let prior = self.prior(name, source);
        let Some(holding) = self.fields.get_mut(name) else {
            return Ok(Vec::new());
        };
        statused(holding, field(fields, name)?, prior, (at, ts))?;
        let chunks = Rc::unwrap_or_clone(chunks);
        let unkeyed = landing(holding, field(fields, name)?, chunks, current, (ts, at))?;
        Ok(Self::unkeyed(name, unkeyed))
    }

    /// docs/spec/sync/peers.yaml, Status
    fn prior<'s>(&mut self, name: &str, source: &'s Self) -> &'s [(Writer, Admission)] {
        if !self.drained.insert(name.to_owned()) {
            return &[];
        }
        source
            .fields
            .get(name)
            .map_or(&[], |prior| prior.statused.as_slice())
    }

    /// docs/spec/sync/reclaim.yaml, Wait
    fn release(
        &mut self,
        fields: &mut Fields,
        source: &Self,
        stirred: Vec<String>,
    ) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        if stirred.is_empty() {
            return Ok(settled);
        }
        self.seen += 1;
        let at = self.seen;
        for name in stirred {
            let Some(deferred) = self.deferred.remove(&name) else {
                continue;
            };
            mark(&mut self.dirty, &name);
            let Deferred { chunks, ts, from } = deferred;
            settled.extend(self.arrive(fields, (&name, chunks, from), (ts, at), source)?);
            if self.deferred.contains_key(&name) {
                continue;
            }
            self.passed.unfile(&name);
            if let Some(holding) = self.fields.get_mut(&name) {
                settled.extend(forget_folded(&name, holding, field(fields, &name)?)?);
            }
        }
        Ok(settled)
    }

    /// docs/spec/sync/link.yaml, Folded
    fn answered(
        &mut self,
        fields: &mut Fields,
        (ts, chunks): (u64, Vec<(String, Chunks)>),
        done: &mut BTreeSet<String>,
        source: &Self,
    ) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        if chunks.is_empty() {
            return Ok(settled);
        }
        self.seen += 1;
        let at = self.seen;
        for (name, chunks) in chunks {
            mark(&mut self.dirty, &name);
            if let (Chunks::Unstarted { page, own, .. }, Some(holding)) =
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
                settled.extend(Self::unkeyed(&name, unkeyed));
            }
            let prior = self.prior(&name, source);
            if let Some(holding) = self.fields.get_mut(&name) {
                statused(holding, field(fields, &name)?, prior, (at, ts))?;
                let unkeyed = landing(
                    holding,
                    field(fields, &name)?,
                    chunks,
                    Some(self.flown),
                    (ts, at),
                )?;
                if self
                    .deferred
                    .get(&name)
                    .is_some_and(|deferred| deferred.ts <= ts)
                {
                    self.deferred.remove(&name);
                    self.passed.unfile(&name);
                }
                settled.extend(Self::unkeyed(&name, unkeyed));
            }
            if self.fields.contains_key(&name) {
                done.insert(name);
            }
        }
        Ok(settled)
    }

    /// docs/spec/fields/log.yaml, Refused
    fn unkeyed(name: &str, unkeyed: Vec<Unkeyed>) -> Vec<Settled> {
        if unkeyed.is_empty() {
            return Vec::new();
        }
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

    /// docs/spec/fields/merge.yaml, Assigned
    pub fn respelled(&mut self, refused: Vec<(String, i64)>) {
        for (name, _) in refused {
            mark(&mut self.dirty, &name);
        }
    }

    fn holding(&mut self, name: &str) -> Out<&mut Hold> {
        mark(&mut self.dirty, name);
        self.fields.get_mut(name).ok_or_else(|| broken("field"))
    }

    /// docs/spec/sync/link.yaml, Folded
    #[cfg(feature = "counters")]
    pub fn land(&mut self, fields: &mut Fields, transition: Transition) -> Out<Vec<Settled>> {
        let (settled, delta) = self.transition(fields, transition, &Rows::new(), self.heard)?;
        self.apply(delta);
        self.changed();
        Ok(settled)
    }

    /// docs/spec/sync/link.yaml, Folded; docs/spec/storage/end.md, Failed
    fn stage(&self, names: Vec<String>, heard: Option<(Writer, u64)>) -> Self {
        let mut edits = Self::new(self.writer);
        edits.seen = self.seen;
        edits.heard = heard;
        edits.dirty = Some(BTreeSet::new());
        edits.deferred = self.deferred.stage();
        for name in names {
            let Some(old) = self.fields.get(&name) else {
                continue;
            };
            edits.fields.insert(
                name,
                Hold {
                    answered: old.answered,
                    adopted: old.adopted,
                    page: old.page,
                    paged: old.paged,
                    refused: old.refused,
                    chunked: old.chunked,
                    landed: old.landed,
                    pending: old.pending.stage(),
                    issued: old.issued.stage(),
                    row: old.row.clone(),
                    seeded: old.seeded,
                    statused: Vec::new(),
                    naming: old.naming.stage(),
                    unnamed_from: old.unnamed_from,
                    rooms: Roomed {
                        unnamed: old.rooms.unnamed.stage(),
                        ..Roomed::default()
                    },
                    fresh: old.fresh,
                    framed: old.framed,
                    unanswered: old.unanswered,
                    brought: old.brought,
                },
            );
        }
        edits
    }

    pub(crate) fn transition(
        &self,
        fields: &mut Fields,
        transition: Transition,
        rows: &Rows,
        heard: Option<(Writer, u64)>,
    ) -> Out<(Vec<Settled>, Delta)> {
        let mut edits = self.stage(self.moving(&transition, heard), heard);
        let mut left = Vec::new();
        let settled = edits.edit(fields, transition, rows, self, &mut left)?;
        Ok((settled, Delta::called(edits, left, Called::Unanswered)))
    }

    /// docs/spec/fields/held.yaml, Unborn
    pub(crate) fn unborn(delta: &Delta, fields: &Fields) -> BTreeSet<String> {
        delta
            .edits
            .fields
            .iter()
            .filter(|(name, holding)| {
                let (Some((None, page)), Some(field)) = (holding.answered, fields.get(*name))
                else {
                    return false;
                };
                !field.holding() && field.foreign(page.digest)
            })
            .map(|(name, _)| name.clone())
            .collect()
    }

    pub fn apply(&mut self, delta: Delta) {
        let Delta {
            mut edits,
            left,
            call,
        } = delta;
        if let Called::Answered = call {
            self.flight = None;
            self.whole |= edits.whole;
        }
        self.retracting.append(&mut edits.retracting);
        self.seen = edits.seen;
        self.passed.absorb(edits.passed);
        self.heard = edits.heard;
        self.counts.deferred += edits.counts.deferred;
        drop(std::mem::take(&mut self.deferred));
        edits.deferred.absorb();
        self.deferred = edits.deferred;
        for (writer, ready) in edits.admitted {
            let admitted = self.admitted.entry(writer).or_default();
            *admitted = (*admitted).max(ready);
        }
        if let (Some(dirty), Some(moved)) = (&mut self.dirty, edits.dirty) {
            dirty.extend(moved);
        }
        for (name, mut change) in edits.fields {
            if let Some(old) = self.fields.get_mut(&name) {
                crate::visit(change.statused.len());
                if !edits.drained.contains(&name) {
                    let appended = std::mem::take(&mut change.statused);
                    change.statused = std::mem::take(&mut old.statused);
                    change.statused.extend(appended);
                }
                drop(std::mem::take(&mut old.rooms.unnamed));
                drop(std::mem::take(&mut old.naming));
                drop(std::mem::take(&mut old.issued));
                change.rooms.unnamed.absorb();
                change.issued.absorb();
                change.naming.absorb();
                std::mem::swap(&mut old.rooms.unnamed, &mut change.rooms.unnamed);
                change.rooms = std::mem::take(&mut old.rooms);
                drop(std::mem::take(&mut old.pending));
                change.pending.absorb();
                *old = change;
            }
        }
        for (name, dot) in left {
            if let Some(holding) = self.fields.get_mut(&name) {
                holding.rooms.take(dot);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Status; docs/spec/sync/link.yaml, Folded
    fn statuses(
        &mut self,
        fields: &mut Fields,
        transition: &Transition,
        source: &Self,
        (at, ts): (u64, u64),
    ) -> Out<()> {
        let chunked: BTreeSet<_> = transition.chunks.iter().map(|(name, _)| name).collect();
        let mut placing: BTreeMap<&String, BTreeSet<Writer>> = BTreeMap::new();
        for (writer, name, admission) in &transition.status {
            mark(&mut self.dirty, name);
            self.admit(fields, (name, *writer, *admission), source);
            let Some(holding) = self.fields.get_mut(name) else {
                continue;
            };
            if holding.naming.contains_key(writer) {
                let held = field(fields, name)?;
                match admission.index {
                    Some(index) => held.named_as(*writer, index)?,
                    None => held.unlisted(*writer),
                }
                if !held.owners().unnamed_entry(*writer) {
                    holding.naming.remove(writer);
                }
            }
            if chunked.contains(name) || self.deferred.contains_key(name) {
                holding.statused.push((*writer, *admission));
                continue;
            }
            admit_status(
                field(fields, name)?,
                (*writer, *admission),
                placing.entry(name).or_default(),
            )?;
        }
        for (name, answered) in placing {
            if let Some(holding) = self.fields.get_mut(name) {
                fold_answered(holding, answered, (at, ts));
            }
        }
        Ok(())
    }

    fn edit(
        &mut self,
        fields: &mut Fields,
        transition: Transition,
        rows: &Rows,
        source: &Self,
        left: &mut Vec<(String, Dot)>,
    ) -> Out<Vec<Settled>> {
        self.seen += 1;
        let at = self.seen;
        let ts = transition.ts;
        let touched = Self::touched(&transition);
        let mut settled = Vec::new();
        self.statuses(fields, &transition, source, (at, ts))?;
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
            self.row(fields, &name, digest, Arc::new(value))?;
        }
        for (name, (digest, value)) in rows {
            self.row(fields, name, *digest, Arc::clone(value))?;
        }
        for name in &transition.refused {
            mark(&mut self.dirty, name);
            if let Some(holding) = self.fields.get_mut(name) {
                holding.refused = true;
            }
        }
        let stirred = self.stirred(source);
        settled.extend(self.release(fields, source, stirred)?);
        for name in self.deferred.ended() {
            if touched.binary_search(&name).is_err() {
                self.leaving(source, fields, &name, left)?;
            }
        }
        for (name, chunks) in transition.chunks {
            mark(&mut self.dirty, &name);
            if self.fields.contains_key(&name) {
                self.admit_members(fields, (&name, &chunks), source);
                let arrived = (name.as_str(), Rc::new(chunks), i64::MIN);
                settled.extend(self.arrive(fields, arrived, (ts, at), source)?);
            }
        }
        for name in &transition.current {
            if let Some(holding) = self.fields.get_mut(name)
                && holding.answered.is_some()
                && !self.deferred.contains_key(name)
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
            if issued(holding, field(fields, name)?, self.writer, (ts, at))? {
                mark(&mut self.dirty, name);
                // docs/spec/sync/reclaim.yaml, Wait
                let landed = holding.answered.and_then(|(control, _)| control);
                if self.deferred.get(name).is_some_and(|deferred| {
                    matches!(&*deferred.chunks, Chunks::Started { control, .. }
                        if landed.is_some_and(|to| control.counter <= to.counter))
                }) {
                    self.deferred.remove(name);
                    self.passed.unfile(name);
                }
            }
            let pending = holding.pending.len();
            settled.extend(forget_folded(name, holding, field(fields, name)?)?);
            if holding.pending.len() != pending {
                mark(&mut self.dirty, name);
            }
            self.leaving(source, fields, name, left)?;
        }
        Ok(settled)
    }

    fn row(&mut self, fields: &mut Fields, name: &str, digest: u128, value: Arc<Value>) -> Out<()> {
        if let Some(holding) = self.fields.get_mut(name) {
            holding.row = field(fields, name)?
                .origin()
                .filter(|origin| *origin != digest)
                .map(|_| (digest, value, None));
        }
        Ok(())
    }

    fn leaving(
        &self,
        source: &Self,
        fields: &mut Fields,
        name: &str,
        left: &mut Vec<(String, Dot)>,
    ) -> Out<()> {
        let (Some(old), Some(next)) = (source.fields.get(name), self.fields.get(name)) else {
            return Ok(());
        };
        for (_, dot) in old
            .rooms
            .told
            .iter()
            .take_while(|(ts, _)| next.refused || *ts <= next.fresh)
        {
            field(fields, name)?.forget(*dot)?;
            left.push((name.to_owned(), *dot));
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Status
    fn told(&self, source: &Self, fields: &mut Fields) -> Out<Vec<(String, Dot)>> {
        let mut left = Vec::new();
        for name in self.dirty.iter().flatten() {
            self.leaving(source, fields, name, &mut left)?;
        }
        Ok(left)
    }

    /// docs/spec/sync/pages.yaml, Abreast
    #[must_use]
    pub fn stands(&self, name: &str) -> (Option<Version>, bool) {
        self.fields.get(name).map_or((None, false), |holding| {
            let control = holding.answered.and_then(|(control, _)| control);
            (control, holding.adopted)
        })
    }

    /// docs/spec/sync/pages.yaml, Abreast
    #[must_use]
    pub(crate) fn tells(&self, name: &str) -> Option<Told> {
        let holding = self.fields.get(name)?;
        let mut members = holding.pending.writers();
        members.extend(holding.rooms.writers.keys());
        members.sort_unstable();
        members.dedup();
        members.retain(|writer| *writer != self.writer);
        let (version, page) = holding.answered.unzip();
        Some(Told {
            version: version.flatten(),
            adopted: holding.adopted,
            pair: page.filter(|_| members.is_empty()),
            members,
        })
    }

    /// docs/spec/sync/link.yaml, Folded
    #[must_use]
    pub fn wants(&self, name: &str) -> Wants {
        let Some(holding) = self.fields.get(name) else {
            return Wants::default();
        };
        let mut status: BTreeMap<Writer, Option<u64>> = BTreeMap::new();
        for writer in holding.pending.writers() {
            if writer != self.writer {
                status.entry(writer).or_default();
            }
        }
        for writer in holding.naming.keys() {
            let record = status.entry(writer).or_default();
            *record = Some(record.unwrap_or(0));
        }
        Wants { status }
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    #[must_use]
    pub fn lags(&self, name: &str) -> bool {
        self.fields
            .get(name)
            .is_some_and(|holding| !holding.refused && holding.pending.lags())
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
    pub fn unlag(&mut self) {
        self.moved = None;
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

    /// docs/spec/sync/driver.yaml, Heard
    pub(crate) fn turned(&mut self, name: String) {
        if let Some(moved) = self.moved.as_mut() {
            moved.insert(name);
        }
    }

    /// docs/spec/sync/hosted.yaml, Resolved; docs/spec/fields/base.yaml, Trailed
    #[must_use]
    pub fn trailing(&self, followed: &dyn Fn(&str) -> bool) -> bool {
        self.lagged
            .iter()
            .any(|name| self.trails(name) && followed(name))
    }

    /// docs/spec/sync/link.yaml, Folded
    pub(crate) fn changed(&mut self) {
        let dirty = self.dirty.replace(BTreeSet::new());
        match (&mut self.moved, &dirty) {
            (Some(moved), Some(dirty)) => moved.extend(dirty.iter().cloned()),
            _ => self.moved = None,
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners
    pub fn rotate(&mut self, fresh: Writer) {
        self.retired.push(self.writer);
        self.writer = fresh;
        self.dirty = None;
    }
}

/// docs/spec/sync/link.yaml, Called
fn send_some(field: &mut Field, counters: &BTreeSet<i64>) -> Vec<(i64, Vec<Edited>)> {
    let mut out = Vec::new();
    let through = counters.last().copied().unwrap_or(i64::MIN);
    for counter in counters {
        if field
            .record(*counter)
            .is_some_and(|record| record.stage.phase() == Phase::Minted)
            && let Some(rows) = field.rows(*counter)
        {
            field.sent(*counter, through);
            out.push((*counter, rows));
        }
    }
    out
}

/// docs/spec/fields/log.yaml, Rekeyed, Raw; docs/spec/sync/reclaim.yaml, Ahead
fn land(
    holding: &mut Hold,
    field: &mut Field,
    chunks: Chunks,
    current: Option<Writer>,
) -> Out<Vec<Unkeyed>> {
    let mut unkeyed = Vec::new();
    match chunks {
        Chunks::Unstarted { page, value, .. } => unstarted(holding, field, page, value),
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
            let foreign = foreign(holding, field, seed, seeded);
            holding.seeded = Seeded::Landed;
            let asked = own.filter(|_| Some(writer) == current);
            let retired = field.owners().retires(writer);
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
                    retired,
                    raw: None,
                } => {
                    unkeyed = match field {
                        Field::Text(chars) => {
                            land_text(chars, own, (containers, &docs), maps, (foreign, seeded))?;
                            chars.retire(retired)?;
                            Vec::new()
                        }
                        Field::Kinds(kinds) => land_containers(
                            kinds,
                            own,
                            (containers, docs),
                            maps,
                            (seed, foreign, seeded),
                        )?,
                    };
                    None
                }
                Delivery::Folds(folds) => {
                    unkeyed = follow(field, own, &folds, (seed, foreign, seeded))?;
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
            if raw.is_none() {
                holding.brought = Some(control);
            }
            field.raw_as(raw);
            field.started();
            if let Some(head) = head {
                field.stood(head);
            }
            if let Some(framed) = framed {
                holding.framed = field.frame(holding.framed, framed);
            }
            holding.answered = Some((head, page));
            holding.adopted = head == Some(control) && seeded == Some(control);
        }
    }
    Ok(unkeyed)
}

/// docs/spec/fields/log.yaml, Reseeded
fn foreign(holding: &Hold, field: &Field, seed: u128, seeded: Option<Version>) -> bool {
    let stood = Pair {
        control: field.control(),
        row: None,
        seed: field.origin(),
    };
    field.foreign(seed) || holding.seeded == Seeded::Owed || stood.replaced(seeded)
}

impl Held {
    /// docs/spec/sync/pages.yaml, Restated
    pub(crate) fn outweighs(&self, fields: &Fields, name: &str, chunks: &Chunks) -> Out<bool> {
        let Chunks::Started {
            seed,
            seeded,
            landing:
                Delivery::Chunks {
                    containers,
                    docs,
                    raw: None,
                    ..
                },
            ..
        } = chunks
        else {
            return Ok(false);
        };
        let (Some(holding), Some(field)) = (self.fields.get(name), fields.get(name)) else {
            return Ok(false);
        };
        let brought = holding
            .brought
            .filter(|_| !foreign(holding, field, *seed, *seeded));
        let mut weighed = Weighed::default();
        let mut heads = Vec::with_capacity(containers.len());
        for shape in containers {
            let content = match field {
                Field::Text(_) => Some(Content::Text),
                Field::Kinds(kinds) => kinds.content_at(&shape.address),
            };
            let Some(content) = content else {
                continue;
            };
            let mut head = Head::default();
            shelved(content, shape.shelves.as_deref(), &mut head)?;
            for (number, bytes) in &shape.docs {
                weighed.weigh(brought, shelf(&shape.router, &head, *number), bytes);
            }
            heads.push((&shape.router, head));
        }
        for (number, bytes) in docs {
            let laid = heads
                .iter()
                .find_map(|(router, head)| shelf(router, head, *number));
            weighed.weigh(brought, laid, bytes);
        }
        crate::weighed(weighed.held, weighed.lacked);
        Ok(weighed.held > weighed.lacked)
    }
}

/// docs/spec/sync/pages.yaml, Restated
#[derive(Default)]
struct Weighed {
    held: usize,
    lacked: usize,
}

impl Weighed {
    fn weigh(&mut self, brought: Option<Version>, laid: Option<(Shelf, u32)>, document: &[u8]) {
        match (brought, laid) {
            (Some(brought), Some((_, written))) if u64::from(written) <= brought.counter => {
                self.held += document.len();
            }
            _ => self.lacked += document.len(),
        }
    }
}

/// docs/spec/sync/pages.yaml, Restated
fn written(router: &Router, inc: Inc) -> Option<u32> {
    let rank = router.rank(inc).ok()?;
    router.entries().get(rank).map(|entry| entry.version)
}

/// docs/spec/fields/log.yaml, Unstarted
fn unstarted(holding: &mut Hold, field: &Field, page: Page, value: Option<Arc<Value>>) {
    // docs/spec/fields/sealed.yaml, Unindexed
    if let Some(value) = value.filter(|value| !matches!(**value, Value::Bytes(_)))
        && field.origin().is_some_and(|origin| origin != page.digest)
    {
        holding.row = Some((page.digest, value, None));
    }
    holding.answered = Some((None, page));
    holding.adopted = false;
}

impl Hold {
    /// docs/spec/fields/log.yaml, Confirmed
    fn rebirth(&self, field: &mut Field) -> Out<bool> {
        let (Some((None, answered)), Some(origin)) = (self.answered, field.origin()) else {
            return Ok(false);
        };
        if origin == answered.digest {
            return Ok(true);
        }
        if field.pending() {
            return Ok(false);
        }
        let Some((digest, value, bare)) = self
            .row
            .as_ref()
            .filter(|(digest, _, _)| *digest == answered.digest)
        else {
            return Ok(false);
        };
        let own = field.own();
        match field {
            Field::Text(chars) => {
                let (Value::String(text), None) = (&**value, &chars.raw) else {
                    return Ok(true);
                };
                seed_text(chars, own, text, *digest)?;
            }
            Field::Kinds(containers) => containers.rebirth(value, (own, *bare))?,
        }
        Ok(true)
    }
}

/// docs/spec/fields/log.yaml, Unstarted, Born, Prepared
fn bare(
    holding: &mut Hold,
    field: &mut Field,
    name: &str,
    (writer, ts): (Writer, u64),
    (digest, bare): (u128, Option<u32>),
) -> Out<(Vec<Settled>, Vec<Unkeyed>)> {
    let done: Vec<Dot> = holding
        .pending
        .unfolded(writer, ts)
        .into_iter()
        .filter(|(_, pending)| !pending.retracted)
        .map(|(dot, _)| dot)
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
                let unkeyed = containers.reborn_spelled((own, bare))?;
                Ok((settled, unkeyed))
            }
            _ => Ok((settled, Vec::new())),
        };
    }
    if !field.pending() {
        holding.row = Some((digest, Arc::new(left), bare));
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
        Field::Kinds(containers) => containers.reborn(&left, (own, bare))?,
    };
    Ok((settled, unkeyed))
}

/// docs/spec/fields/log.yaml, Follow
fn follow(
    field: &mut Field,
    own: Option<u32>,
    folds: &[Kept],
    (seed, foreign, seeded): (u128, bool, Option<Version>),
) -> Out<Vec<Unkeyed>> {
    if let Field::Text(chars) = &mut *field
        && !foreign
    {
        let folds: Vec<Answered<'_>> = folds
            .iter()
            .map(|kept| Answered {
                records: &kept.followed.records,
                entries: &kept.entries,
                version: kept.counter,
            })
            .collect();
        chars.followed(&folds, own)?;
        return Ok(Vec::new());
    }
    let mut unkeyed = Vec::new();
    for kept in folds {
        unkeyed.extend(replayed(field, own, kept, (seed, foreign, seeded))?);
    }
    Ok(unkeyed)
}

/// docs/spec/fields/log.yaml, Follow
fn replayed(
    field: &mut Field,
    own: Option<u32>,
    kept: &Kept,
    (seed, foreign, seeded): (u128, bool, Option<Version>),
) -> Out<Vec<Unkeyed>> {
    let mut next = kept.next;
    let records = &kept.followed.records;
    let unkeyed = match field {
        Field::Text(chars) => {
            let (router, chunks, maps) = chars.replay(records, (&mut next, kept.counter))?;
            if next != kept.next {
                return Err(broken("a followed fold that numbered a document"));
            }
            chars.realign(&router, &chunks, seeded)?;
            lay_text(chars, own, router, &chunks, maps)?;
            Vec::new()
        }
        Field::Kinds(containers) => {
            let heads = containers.replay(records, (&mut next, kept.counter))?;
            if next != kept.next {
                return Err(broken("a followed fold that numbered a document"));
            }
            let carried = containers.carries(records.iter().map(|record| record.writer));
            if containers.seeded()
                || containers
                    .origin
                    .is_some_and(|origin| origin.digest != seed)
            {
                containers.reseed(heads, own, (foreign, seeded, carried))?
            } else {
                containers.jump(heads, own, carried)?;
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
    if holding.landed.is_some_and(|(_, landed)| ts < landed) {
        return Ok(Vec::new());
    }
    let read = match &chunks {
        Chunks::Started { writer, .. } => Some(*writer),
        Chunks::Unstarted { .. } => None,
    };
    if let Chunks::Started { members, .. } = &chunks {
        let mut answered = BTreeSet::new();
        for named in members {
            let Some(writer) = Hex::array(&named.writer).map(Writer) else {
                continue;
            };
            if holding.pending.holds(writer) {
                admit_status(field, (writer, named.admission), &mut answered)?;
            }
            // docs/spec/sync/peers.yaml, Tied
            if holding.rooms.unnamed.contains_key(&writer)
                && let Some(index) = named.admission.index
            {
                field.index(storage::held::ROOMED, writer, index)?;
                holding.rooms.unnamed.remove(&writer);
            }
        }
        fold_answered(holding, answered, (at, ts));
    }
    let fed: Vec<(Writer, i64)> = match &chunks {
        Chunks::Started { members, .. } => members
            .iter()
            .filter_map(|named| Some((Writer(Hex::array(&named.writer)?), named.folded?)))
            .collect(),
        Chunks::Unstarted { .. } => Vec::new(),
    };
    let landed = land(holding, field, chunks, current)?;
    for (writer, counter) in fed {
        field.fed(writer, counter);
    }
    holding.refused = false;
    holding.chunked = at;
    holding.fresh = holding.fresh.max(ts);
    if let Some(writer) = read {
        holding.landed = Some((writer, ts));
        fold_answered(holding, BTreeSet::from([writer]), (at, ts));
    }
    Ok(landed)
}

/// docs/spec/fields/log.yaml, Issued
fn issued(
    holding: &mut Hold,
    field: &mut Field,
    writer: Writer,
    (ts, at): (u64, u64),
) -> Out<bool> {
    let (Some((Some(from), answered)), Some(page)) = (holding.answered, holding.page) else {
        return Ok(false);
    };
    let (Some(to), Seeded::Landed, None) = (page.row, holding.seeded, &holding.row) else {
        return Ok(false);
    };
    let Field::Text(chars) = &mut *field else {
        return Ok(false);
    };
    let (pending, issued) = (&holding.pending, &holding.issued);
    let folded = |counter: i64| {
        issued.contains_key(&counter)
            || pending
                .get(&Dot::own(counter))
                .is_some_and(|tracked| tracked.folded.is_some())
    };
    if answered == page {
        return Ok(false);
    }
    let landed = chars.issued((from, to), writer, &folded)?;
    if landed.is_empty() {
        return Ok(false);
    }
    field.stood(to);
    let framed = Pair {
        control: Some(from),
        ..Pair::default()
    };
    holding.framed = field.frame(holding.framed, framed);
    holding.answered = Some((Some(to), page));
    holding.adopted = false;
    holding.chunked = at;
    holding.fresh = holding.fresh.max(ts);
    for counter in landed {
        let dot = Dot::own(counter);
        if holding.pending.contains(&dot) {
            holding.pending.fold(dot, at);
        } else {
            holding.issued.insert(counter, ());
        }
    }
    Ok(true)
}

/// docs/spec/sync/peers.yaml, Status
fn statused(
    holding: &mut Hold,
    held: &mut Field,
    prior: &[(Writer, Admission)],
    (at, ts): (u64, u64),
) -> Out<()> {
    crate::visit(prior.len() + holding.statused.len());
    let staged = std::mem::take(&mut holding.statused);
    let mut answered = BTreeSet::new();
    for each in prior.iter().copied().chain(staged) {
        admit_status(held, each, &mut answered)?;
    }
    fold_answered(holding, answered, (at, ts));
    Ok(())
}

/// docs/spec/sync/reclaim.yaml, Owners
fn admit_status(
    held: &mut Field,
    (writer, admission): (Writer, Admission),
    answered: &mut BTreeSet<Writer>,
) -> Out<()> {
    if let Some(next) = admission.next {
        admit_status(
            held,
            (
                next.writer,
                Admission {
                    ready: next.ready,
                    index: next.index,
                    next: None,
                    sealed: false,
                },
            ),
            answered,
        )?;
    }
    if let Some(index) = admission.index
        && held.owners().retires(writer)
    {
        held.named_as(writer, index)?;
    }
    answered.insert(writer);
    Ok(())
}

/// docs/spec/sync/link.yaml, Folded
fn fold_answered(holding: &mut Hold, answered: BTreeSet<Writer>, (at, ts): (u64, u64)) {
    for writer in answered {
        for (dot, _) in holding.pending.unfolded(writer, ts) {
            holding.pending.fold(dot, at);
        }
    }
}

/// docs/spec/sync/link.yaml, Folded; docs/spec/fields/log.yaml, Unstarted
fn forget_folded(name: &str, holding: &mut Hold, held: &mut Field) -> Out<Vec<Settled>> {
    let done = holding.pending.done(holding.chunked);
    let own: Vec<i64> = done.iter().filter_map(|dot| dot.owned()).collect();
    if let Some(chars) = held.chars_mut().filter(|_| !own.is_empty()) {
        chars.unlanded(&own)?;
        chars.unhead_folded(&own)?;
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
    if holding.rebirth(held)? {
        holding.row = None;
    }
    Ok(settled)
}

/// docs/spec/fields/log.yaml, Rekeyed, Born
fn land_text(
    field: &mut Chars,
    own: Option<u32>,
    (containers, docs): (Vec<Shape>, &[(u32, Vec<u8>)]),
    maps: Vec<Map>,
    (foreign, seeded): (bool, Option<Version>),
) -> Out<()> {
    let [root] =
        <[Shape; 1]>::try_from(containers).map_err(|_| broken("a text answered as containers"))?;
    let mut chunks = Vec::with_capacity(docs.len());
    for (inc, bytes) in docs {
        chunks.push(Chunk::decode(bytes, *inc).map_err(|_| broken("a chunk"))?);
    }
    if foreign || field.unmapped(&root.router, &maps) {
        field.realign(&root.router, &chunks, seeded)?;
    }
    lay_text(field, own, root.router, &chunks, maps)
}

/// docs/spec/fields/log.yaml, Born
fn seed_text(field: &mut Chars, own: Option<u32>, text: &str, digest: u128) -> Out<()> {
    let (router, chunks, maps) = Chars::first(text, &storage::held::BOUND)?;
    field.realign(&router, &chunks, None)?;
    lay_text(field, own, router, &chunks, maps)?;
    field.origin = Some(digest);
    Ok(())
}

/// docs/spec/fields/log.yaml, Rekeyed, Born
fn lay_text(
    field: &mut Chars,
    own: Option<u32>,
    router: Router,
    chunks: &[Chunk],
    maps: Vec<Map>,
) -> Out<()> {
    let born = field.sequence == 0;
    field.name_ties(chunks)?;
    field.apply(&[], maps, router.clone(), own)?;
    let mut ops = Vec::new();
    for chunk in chunks {
        relay(field, chunk, &mut ops)?;
    }
    if ops.is_empty() {
        return Ok(());
    }
    if born {
        // docs/spec/fields/base.yaml, Landed
        let index = own.unwrap_or(0);
        field.apply(&[(index, None, ops.as_slice())], Vec::new(), router, own)?;
    } else {
        field.relayed(ops, router)?;
    }
    Ok(())
}

/// docs/spec/fields/log.yaml, Mapped, Born
fn relay(field: &mut Chars, chunk: &Chunk, ops: &mut Vec<Op>) -> Out<()> {
    let mut runs: HashMap<Run, u32> = HashMap::new();
    let mut held: Vec<(u32, i64, u32, State, Handle)> = Vec::new();
    let mut heads: Vec<(u32, Run, i64, u32)> = Vec::new();
    for (handle, run, off, len) in field.view.of(chunk.inc)? {
        let state = field.view.piece(handle)?.0.state();
        let next = u32::try_from(runs.len()).map_err(|_| broken("runs"))?;
        let group = *runs.entry(Run::clone(&run)).or_insert(next);
        if state == State::Head {
            heads.push((group, run, off, len));
        }
        held.push((group, off, len, state, handle));
    }
    held.sort_unstable_by_key(|(group, off, ..)| (*group, *off));
    let view = &field.view;
    let mut landed: Vec<(u32, i64, i64)> = Vec::new();
    let mut inserts: Vec<(Span, String)> = Vec::new();
    for seg in &chunk.text.segs {
        let group = runs.get(&seg.run).copied();
        let pieces = group.map_or(&[][..], |group| {
            let from = held.partition_point(|piece| piece.0 < group);
            let to = held.partition_point(|piece| piece.0 <= group);
            held.get(from..to).unwrap_or_default()
        });
        let mut at = pieces.partition_point(|(_, off, len, ..)| off + i64::from(*len) <= seg.off);
        let mut shown: Option<(usize, i64, std::str::Chars<'_>)> = None;
        let mut off = seg.off;
        for c in seg.text.chars() {
            while pieces
                .get(at)
                .is_some_and(|(_, first, len, ..)| first + i64::from(*len) <= off)
            {
                at += 1;
            }
            // docs/spec/fields/log.yaml, Mapped, Born
            let stands = match pieces.get(at) {
                Some(&(_, first, len, state, handle)) if first <= off => match state {
                    State::Head => {
                        if shown
                            .as_ref()
                            .is_none_or(|(was, next, _)| *was != at || *next != off)
                        {
                            let k = u32::try_from(off - first).map_err(|_| broken("offset"))?;
                            let (piece, item) = view.piece(handle)?;
                            shown = Some((at, off, piece.chars(item + k, len - k).chars()));
                        }
                        shown.as_mut().and_then(|(_, next, chars)| {
                            *next += 1;
                            chars.next()
                        }) == Some(c)
                    }
                    state => state != State::Own,
                },
                _ => false,
            };
            if !stands {
                match inserts.last_mut() {
                    Some((span, text))
                        if span.run == seg.run
                            && span.off + i64::try_from(span.len).unwrap_or(i64::MAX) == off =>
                    {
                        span.len += 1;
                        text.push(c);
                    }
                    _ => inserts.push((
                        Span {
                            run: Run::clone(&seg.run),
                            off,
                            len: 1,
                        },
                        c.to_string(),
                    )),
                }
            }
            off += 1;
        }
        if let Some(group) = group {
            landed.push((group, seg.off, off));
        }
    }
    landed.sort_unstable();
    let deletes = dropped(heads, &landed)?;
    if !deletes.is_empty() {
        ops.push(Op::Delete { spans: deletes });
    }
    for (span, text) in inserts {
        ops.push(Op::Insert {
            spans: vec![span],
            text,
        });
    }
    Ok(())
}

/// docs/spec/sync/link.yaml, Folded
fn dropped(heads: Vec<(u32, Run, i64, u32)>, landed: &[(u32, i64, i64)]) -> Out<Vec<Span>> {
    let mut deletes: Vec<Span> = Vec::new();
    for (group, run, first, len) in heads {
        let from = landed.partition_point(|span| span.0 < group);
        let to = landed.partition_point(|span| span.0 <= group);
        let spans = landed.get(from..to).unwrap_or_default();
        let end = first + i64::from(len);
        let mut at = spans.partition_point(|(_, _, until)| *until <= first);
        let mut off = first;
        while off < end {
            let (_, from, until) = spans.get(at).copied().unwrap_or((group, end, end));
            let gone = from.clamp(off, end);
            if gone > off {
                let n = u32::try_from(gone - off).map_err(|_| broken("length"))?;
                match deletes.last_mut() {
                    Some(last)
                        if last.run == run
                            && last.off + i64::try_from(last.len).unwrap_or(i64::MAX) == off =>
                    {
                        last.len += n as usize;
                    }
                    _ => deletes.push(Span {
                        run: Run::clone(&run),
                        off,
                        len: n as usize,
                    }),
                }
            }
            off = until.max(gone);
            at += 1;
        }
    }
    Ok(deletes)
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

/// docs/spec/fields/log.yaml, Rekeyed, Repointed
fn land_containers(
    field: &mut Containers,
    own: Option<u32>,
    (containers, docs): (Vec<Shape>, Vec<(u32, Vec<u8>)>),
    maps: Vec<Map>,
    (seed, foreign, seeded): (u128, bool, Option<Version>),
) -> Out<Vec<Unkeyed>> {
    let mut heads: Vec<(Vec<String>, Content, Head)> = Vec::with_capacity(containers.len());
    let mut owned = Vec::new();
    for shape in containers {
        let Some(content) = field.content_at(&shape.address) else {
            continue;
        };
        let mut head = Head {
            router: shape.router,
            maps: shape.maps,
            ..Head::default()
        };
        shelved(content, shape.shelves.as_deref(), &mut head)?;
        owned.push((heads.len(), shape.docs));
        heads.push((shape.address, content, head));
    }
    for (at, docs) in owned {
        for (number, bytes) in docs {
            heads
                .get_mut(at)
                .and_then(|(_, content, head)| laid(*content, head, number, &bytes))
                .ok_or_else(|| broken("a document its container does not name"))?
                .map_err(|_| broken("a document"))?;
        }
    }
    for (number, bytes) in docs {
        heads
            .iter_mut()
            .find_map(|(_, content, head)| laid(*content, head, number, &bytes))
            .ok_or_else(|| broken("a document no container names"))?
            .map_err(|_| broken("a document"))?;
    }
    place(field, &mut heads, maps)?;
    let heads = heads
        .into_iter()
        .map(|(address, _, head)| (address, head))
        .collect();
    if foreign || field.seeded() || field.origin.is_some_and(|origin| origin.digest != seed) {
        return Ok(field.reseed(heads, own, (foreign, seeded, true))?);
    }
    field.jump(heads, own, true)?;
    Ok(Vec::new())
}

/// docs/spec/fields/kinds.yaml, Composed
fn shelved(content: Content, shelves: Option<&[u8]>, head: &mut Head) -> Out<()> {
    let Some(shelves) = shelves else {
        return Ok(());
    };
    let mut reader = Reader::new(shelves);
    match content {
        Content::List | Content::Tree => {
            head.index = Index::read(&mut reader).map_err(|_| broken("an index"))?;
        }
        Content::Keyed => {
            head.directory = Directory::read(&mut reader).map_err(|_| broken("a directory"))?;
        }
        Content::Marks => {
            head.valued = Valued::read(&mut reader).map_err(|_| broken("a value directory"))?;
        }
        Content::Text => {}
    }
    Ok(())
}

/// docs/spec/fields/kinds.yaml, Composed
#[derive(Clone, Copy)]
enum Shelf {
    Chunk,
    Ids,
    Slots,
    Values,
}

/// docs/spec/fields/kinds.yaml, Composed
fn shelf(router: &Router, head: &Head, number: Inc) -> Option<(Shelf, u32)> {
    if let Some(written) = written(router, number) {
        return Some((Shelf::Chunk, written));
    }
    if let Some(shelf) = head.index.get(number) {
        return Some((Shelf::Ids, shelf.version));
    }
    if let Some(shelf) = head.directory.get(number) {
        return Some((Shelf::Slots, shelf.version));
    }
    let mut valued = head.valued.shelves.iter();
    valued
        .find(|shelf| shelf.number == number)
        .map(|shelf| (Shelf::Values, shelf.version))
}

/// docs/spec/fields/kinds.yaml, Composed
fn laid(
    content: Content,
    head: &mut Head,
    number: Inc,
    bytes: &[u8],
) -> Option<Result<(), value::Refusal>> {
    let (shelf, _) = shelf(&head.router, head, number)?;
    Some(match shelf {
        Shelf::Chunk if matches!(content, Content::List | Content::Tree) => {
            Chunk::decode_list(bytes, number).map(|chunk| head.chunks.push(chunk))
        }
        Shelf::Chunk => Chunk::decode(bytes, number).map(|chunk| head.chunks.push(chunk)),
        Shelf::Ids => Ids::decode(bytes, number).map(|ids| head.ids.push(ids)),
        Shelf::Slots => Slots::decode(bytes, number).map(|slots| head.slots.push(slots)),
        Shelf::Values => Values::decode(bytes, number).map(|values| head.values.push(values)),
    })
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
