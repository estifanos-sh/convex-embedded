//! docs/spec/sync/remote.yaml, Opened, Watched, Staged

use crate::store::Access::Partition;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::num::NonZeroU64;
use std::ops::Bound;
use std::sync::Arc;

use super::ledger::{CURSOR, Endpoint, Ledger, List, Obligation, Place};
use super::prints::Prints;
use super::{
    RemoteSubscription,
    backlog::Backlog,
    front::Front,
    ops::Waiter,
    pages::{self, Effect, Event, Names, Seen},
    scope::{Key, Scope},
    session::Session,
    subscription::{PendingRemoteWrite, PullLane, RemoteWrite, Settle, WriteQueue},
    waits::{Check, Confirm, Due, Home, Index, Look, Waits, Watch},
    woken::Woken,
};
use storage::Namer;

use crate::{
    QueryRefusal, RemoteError, RemoteMutationCause, RemoteResult, RemoteTick,
    page::{Named, Open, PageAnswer, Text},
    pull,
    sync::{FunctionResult, QueryId, SubscriberId, SyncClient, Timestamp, Value},
};

/// docs/spec/sync/remote.yaml, Watched
type Answers = (
    Vec<(PageAnswer, HeldPage)>,
    Vec<(Arc<str>, SubscriberId, Option<u64>)>,
);
const PAGE_KEY: &str = "page:";
/// docs/spec/sync/remote.yaml, Restored
const SUPERSEDE_KEY: &str = "supersede:";
/// docs/spec/sync/remote.yaml, Staged
pub(crate) const FENCE: &str = PAGE_KEY;
/// docs/spec/sync/remote.yaml, Refusals
const ORPHAN_KEY: &str = "orphan:";
/// docs/spec/fields/feeds.yaml, Tail
const TAIL_KEY: &str = "tail:";
/// docs/spec/sync/remote.yaml, Positioned
const SEGMENT: usize = 4;
const FIRST: &str = "0000";

/// docs/spec/queries/watches.yaml, Refused
#[derive(Clone)]
struct Refused {
    message: String,
    code: Option<String>,
    refusal: Option<String>,
    data: Option<Value>,
    at: Option<Timestamp>,
}

impl Refused {
    /// docs/spec/sync/remote.yaml, Refusals
    fn answered(
        refused: &str,
        (code, refusal, data): (Option<String>, Option<String>, Option<Value>),
        at: Option<Timestamp>,
    ) -> Self {
        if code.is_none() && data.is_none() {
            let endpoint = storage::WIRE_READ_MODULE;
            let cause: Self = RemoteError::Protocol(format!("{endpoint} refused: {refused}"))
                .cause()
                .into();
            return Self { at, ..cause };
        }
        Self {
            message: crate::tick::bounded_cause(refused),
            code,
            refusal,
            data,
            at,
        }
    }

    /// docs/spec/queries/pagination.yaml, Scoped
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn cursor() -> Self {
        Self {
            message: "InvalidCursor: Tried to run a query starting from a cursor, but it looks like this cursor is from a different query.".to_owned(),
            code: None,
            refusal: None,
            data: None,
            at: None,
        }
    }

    fn same(&self, other: &Self) -> bool {
        (&self.message, &self.code, &self.refusal, &self.data)
            == (&other.message, &other.code, &other.refusal, &other.data)
    }
}

impl From<RemoteMutationCause> for Refused {
    fn from(cause: RemoteMutationCause) -> Self {
        Self {
            message: cause.message,
            code: cause.code,
            refusal: None,
            data: None,
            at: None,
        }
    }
}

/// docs/spec/sync/pages.yaml, Watch
#[derive(Debug)]
pub(super) struct PageWatch {
    subscriber_id: SubscriberId,
    /// docs/spec/sync/remote.yaml, Watched
    pub(super) span: value::Digest,
    /// docs/spec/sync/remote.yaml, Watched
    taken: Option<NonZeroU64>,
    /// docs/spec/sync/hosted.yaml, Printed
    printed: Option<Box<[String]>>,
    first: First,
    /// docs/spec/sync/pages.yaml, Abreast
    named: Option<Arc<Named>>,
    /// docs/spec/sync/pages.yaml, Restated
    subscription: crate::Subscribed,
    pub(super) look: Look,
    /// docs/spec/sync/pages.yaml, Restated
    pub(super) restated: bool,
}

/// docs/spec/sync/hosted.yaml, Printed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    Taken,
    Run,
    Change,
}

impl PageWatch {
    fn spans(&self, held: &HeldPage) -> bool {
        self.span == Self::span(held)
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn span(held: &HeldPage) -> value::Digest {
        let mut hash = value::Hasher::new(value::Domain::VALUE);
        match &held.seam {
            Some(seam) => hash.fixed(&[1]).value(seam),
            None => hash.fixed(&[0]),
        };
        hash.fixed(&[u8::from(held.owed)]);
        hash.finish()
    }
}

/// docs/spec/sync/remote.yaml, Restored
#[derive(Debug)]
#[must_use]
pub(crate) struct HeldPage {
    /// docs/spec/sync/remote.yaml, Restored
    query: Arc<RemoteSubscription>,
    /// docs/spec/sync/remote.yaml, Positioned
    own_args: Option<Box<Value>>,
    /// docs/spec/sync/remote.yaml, Opened
    pub scope: Key,
    /// docs/spec/sync/remote.yaml, Positioned
    pub position: Box<str>,
    end: Option<Box<End>>,
    /// docs/spec/sync/pages.yaml, Lent
    bounds: Box<[End]>,
    /// docs/spec/sync/pages.yaml, Lent
    loan: Option<Arc<str>>,
    /// docs/spec/sync/pages.yaml, Fingerprint
    prints: Prints,
    part: Option<Box<str>>,
    /// docs/spec/sync/pages.yaml, Owed
    owed: bool,
    again: Option<Box<Again>>,
    /// docs/spec/fields/feeds.yaml, Durable
    handed: Option<i64>,
    stage: Staged,
    /// docs/spec/sync/remote.yaml, Restored
    landed: bool,
    /// docs/spec/queries/watches.yaml, Late
    pace: Pace,
    /// docs/spec/sync/peers.yaml, Switched
    switch: Switch,
    /// docs/spec/sync/remote.yaml, Opened
    currency: Currency,
    seam: Option<Value>,
    /// docs/spec/queries/pagination.yaml, Journal
    journal: Option<Box<str>>,
    /// docs/spec/sync/remote.yaml, Stepped
    waits: Waits,
}

/// docs/spec/sync/peers.yaml, Switched
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Switch {
    #[default]
    Owed,
    Taken,
    Landed,
}

impl Switch {
    const fn take(&mut self) {
        if matches!(self, Self::Owed) {
            *self = Self::Taken;
        }
    }

    const fn commit(&mut self) {
        if matches!(self, Self::Taken) {
            *self = Self::Landed;
        }
    }

    /// docs/spec/sync/peers.yaml, Switched
    const fn stand(&mut self) -> bool {
        let owed = matches!(self, Self::Owed);
        if owed {
            *self = Self::Landed;
        }
        owed
    }
}

/// docs/spec/queries/watches.yaml, Late
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Pace {
    #[default]
    Current,
    Behind,
}

/// docs/spec/fields/log.yaml, Reread
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Again {
    rows: BTreeMap<String, BTreeSet<String>>,
}

impl Again {
    fn names(&self, table: &str, id: &str) -> bool {
        self.rows.get(table).is_some_and(|ids| ids.contains(id))
    }
}

/// docs/spec/sync/remote.yaml, Positioned
#[derive(Debug, Clone, PartialEq, Eq)]
struct End {
    cursor: String,
    /// docs/spec/sync/remote.yaml, Restarted
    last: Option<String>,
}

impl End {
    fn of(result: &pull::PullResult) -> Option<Self> {
        Self::skeleton(Some(&result.skeleton))
    }

    /// docs/spec/sync/pages.yaml, Lent
    fn bounds(result: &pull::PullResult) -> Box<[Self]> {
        let skeleton = &result.skeleton;
        let done = skeleton.get("isDone") == Some(&Value::Boolean(true));
        let cursor = |name| Self::cursor(skeleton.get(name)?.as_str()?);
        cursor("splitCursor")
            .into_iter()
            .chain(done.then(|| cursor("continueCursor")).flatten())
            .collect()
    }

    fn skeleton(skeleton: Option<&Value>) -> Option<Self> {
        let skeleton = skeleton?;
        if skeleton.get("isDone") != Some(&Value::Boolean(false)) {
            return None;
        }
        Self::cursor(skeleton.get("continueCursor")?.as_str()?)
    }

    fn cursor(text: &str) -> Option<Self> {
        let body = storage::json::object(text).ok()?;
        let Value::String(cursor) = storage::json::value(body.get("e")?.get()).ok()? else {
            return None;
        };
        let last = body.get("k").and_then(|key| Self::row(key.get()));
        Some(Self { cursor, last })
    }

    /// docs/spec/sync/remote.yaml, Positioned
    fn places(&self) -> impl Iterator<Item = Endpoint> + use<'_> {
        let last = self.last.clone().map(Endpoint::Last);
        std::iter::once(Endpoint::End(self.cursor.clone())).chain(last)
    }

    /// docs/spec/sync/pages.yaml, Stand
    fn row(key: &str) -> Option<String> {
        let key = storage::json::array(key).ok()?;
        let field = storage::json::array(key.last()?.get()).ok()?;
        match storage::json::value(field.first()?.get()).ok()? {
            Value::String(row) => Some(row),
            _ => None,
        }
    }
}

/// docs/spec/sync/remote.yaml, Positioned
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Answer {
    #[default]
    Asked,
    Answered,
}

/// docs/spec/sync/pages.yaml, Applied
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Currency {
    /// docs/spec/sync/remote.yaml, Watched
    Unread,
    /// docs/spec/sync/remote.yaml, Watched
    Behind(Timestamp),
    /// docs/spec/sync/remote.yaml, Watched
    Current(Option<Timestamp>),
}

impl Currency {
    const fn read(self) -> Option<Timestamp> {
        match self {
            Self::Unread => None,
            Self::Behind(at) => Some(at),
            Self::Current(at) => at,
        }
    }

    const fn current(self) -> bool {
        matches!(self, Self::Current(_))
    }

    /// docs/spec/sync/remote.yaml, Staged
    const fn read_at(self, at: Timestamp) -> Self {
        match self {
            Self::Unread | Self::Behind(_) => Self::Behind(at),
            Self::Current(_) => Self::Current(Some(at)),
        }
    }

    /// docs/spec/sync/remote.yaml, Watched
    const fn applied(self) -> Self {
        match self {
            Self::Unread => Self::Current(None),
            Self::Behind(at) => Self::Current(Some(at)),
            Self::Current(at) => Self::Current(at),
        }
    }

    /// docs/spec/sync/remote.yaml, Watched
    const fn unapplied(self) -> Self {
        match self {
            Self::Unread | Self::Current(None) => Self::Unread,
            Self::Behind(at) | Self::Current(Some(at)) => Self::Behind(at),
        }
    }
}

/// docs/spec/sync/pages.yaml, Untaken
#[derive(Debug, Default)]
enum Staged {
    #[default]
    Asked,
    Settled,
    Answered {
        answer: Answer,
        before: Option<Box<HeldPage>>,
    },
    Queued {
        answer: Answer,
        generation: u64,
        before: Option<Box<HeldPage>>,
    },
}

impl Staged {
    const fn settled(answer: Answer) -> Self {
        match answer {
            Answer::Asked => Self::Asked,
            Answer::Answered => Self::Settled,
        }
    }

    const fn answer(&self) -> Answer {
        match self {
            Self::Asked => Answer::Asked,
            Self::Settled => Answer::Answered,
            Self::Answered { answer, .. } | Self::Queued { answer, .. } => *answer,
        }
    }

    const fn answered(&self) -> bool {
        matches!(self.answer(), Answer::Answered)
    }

    const fn waits(&self) -> bool {
        !matches!(self, Self::Asked | Self::Settled)
    }

    fn before(&self) -> Option<&HeldPage> {
        match self {
            Self::Asked | Self::Settled => None,
            Self::Answered { before, .. } | Self::Queued { before, .. } => before.as_deref(),
        }
    }

    fn before_mut(&mut self) -> Option<&mut HeldPage> {
        match self {
            Self::Asked | Self::Settled => None,
            Self::Answered { before, .. } | Self::Queued { before, .. } => before.as_deref_mut(),
        }
    }

    /// docs/spec/sync/remote.yaml, Staged
    fn hold(&mut self) {
        *self = match std::mem::take(self) {
            Self::Asked | Self::Settled => Self::Settled,
            Self::Answered { before, .. } => Self::Answered {
                answer: Answer::Answered,
                before,
            },
            Self::Queued {
                generation, before, ..
            } => Self::Queued {
                answer: Answer::Answered,
                generation,
                before,
            },
        };
    }

    /// docs/spec/sync/remote.yaml, Staged
    fn stage(&mut self, answer: Answer) -> Option<Box<HeldPage>> {
        std::mem::replace(
            self,
            Self::Answered {
                answer,
                before: None,
            },
        )
        .into_before()
    }

    fn end(&mut self, generation: u64) -> Option<Self> {
        let settled = Self::settled(self.answer());
        match std::mem::replace(self, settled) {
            ended @ Self::Queued {
                generation: queued, ..
            } if queued == generation => Some(ended),
            stage => {
                *self = stage;
                None
            }
        }
    }

    fn fork(&self, names: &mut dyn Namer) -> Self {
        let fork = |before: &Option<Box<HeldPage>>, names: &mut dyn Namer| {
            before.as_deref().map(|before| Box::new(before.fork(names)))
        };
        match self {
            Self::Asked => Self::Asked,
            Self::Settled => Self::Settled,
            Self::Answered { answer, before } => Self::Answered {
                answer: *answer,
                before: fork(before, names),
            },
            Self::Queued {
                answer,
                generation,
                before,
            } => Self::Queued {
                answer: *answer,
                generation: *generation,
                before: fork(before, names),
            },
        }
    }

    /// docs/spec/sync/pages.yaml, Untaken, Fingerprint
    fn keep(&mut self, names: &mut dyn Namer, before: Option<HeldPage>) {
        let released = match self {
            Self::Answered { before: kept, .. } => std::mem::replace(kept, before.map(Box::new)),
            _ => before.map(Box::new),
        };
        if let Some(released) = released {
            released.release(names);
        }
    }

    fn into_before(self) -> Option<Box<HeldPage>> {
        match self {
            Self::Asked | Self::Settled => None,
            Self::Answered { before, .. } | Self::Queued { before, .. } => before,
        }
    }

    fn queue(&mut self, generation: u64) {
        *self = match std::mem::take(self) {
            stage @ (Self::Asked | Self::Settled) => stage,
            Self::Answered { answer, before } | Self::Queued { answer, before, .. } => {
                Self::Queued {
                    answer,
                    generation,
                    before,
                }
            }
        };
    }
}

struct Stash {
    page_id: String,
    scope: Key,
    page: pull::PullPage,
    kept: bool,
    part: Option<pull::PullResult>,
    /// docs/spec/sync/pages.yaml, Unchanged
    members: storage::Membership,
}

impl HeldPage {
    /// docs/spec/sync/remote.yaml, Opened
    fn stored(
        names: &mut dyn Namer,
        page: storage::RemoteHeldPage,
        prints: &[storage::RemotePrint],
        scope: Key,
    ) -> Self {
        Self {
            query: Arc::new(RemoteSubscription {
                pull_fn: page.function.into_boxed_str(),
                pull_args: page.args,
                result_cache_key: page.result_key.into(),
                cursor: None,
                end: None,
            }),
            own_args: None,
            scope,
            position: page.position.into_boxed_str(),
            end: page.cursor.map(|cursor| {
                Box::new(End {
                    cursor,
                    last: page.last,
                })
            }),
            bounds: Box::default(),
            loan: None,
            prints: Prints::stored(names, prints),
            part: page.part.map(String::into_boxed_str),
            owed: page.owed,
            again: None,
            handed: None,
            stage: if page.answered {
                Staged::Settled
            } else {
                Staged::Asked
            },
            landed: false,
            pace: Pace::Current,
            switch: Switch::Owed,
            currency: Currency::Unread,
            seam: page.seam,
            journal: page.journal.map(String::into_boxed_str),
            waits: Waits::default(),
        }
    }

    const fn settled(&self) -> bool {
        self.landed && matches!(self.stage, Staged::Settled)
    }

    const fn settled_current(&self) -> bool {
        self.settled() && matches!(self.pace, Pace::Current)
    }

    /// docs/spec/sync/remote.yaml, Positioned
    #[must_use]
    pub(crate) fn primary(&self) -> bool {
        self.position.is_empty()
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn opened(&self) -> Value {
        Open {
            function: self.function().to_owned(),
            args: self.args().clone(),
            scoped: Vec::new(),
            known: Vec::new(),
            named: None,
        }
        .seam()
    }

    fn function(&self) -> &str {
        &self.query.pull_fn
    }

    fn args(&self) -> &Value {
        self.own_args.as_deref().unwrap_or(&self.query.pull_args)
    }

    /// docs/spec/sync/remote.yaml, Restored
    fn result_key(&self) -> &str {
        &self.query.result_cache_key
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn rekey(&mut self, query: &Arc<RemoteSubscription>) {
        if Arc::ptr_eq(&self.query, query) {
            return;
        }
        if self.own_args.is_none() && self.query.pull_args != query.pull_args {
            self.own_args = Some(Box::new(self.query.pull_args.clone()));
        }
        self.query = Arc::clone(query);
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn asked(&self) -> Self {
        Self {
            query: Arc::clone(&self.query),
            own_args: self.own_args.clone(),
            scope: self.scope.clone(),
            position: self.position.clone(),
            end: None,
            bounds: Box::default(),
            loan: None,
            prints: Prints::default(),
            part: self.part.clone(),
            owed: false,
            again: None,
            handed: None,
            stage: Staged::Asked,
            landed: false,
            pace: Pace::Current,
            switch: self.switch,
            currency: Currency::Unread,
            seam: self.seam.clone(),
            journal: self.journal.clone(),
            waits: Waits::default(),
        }
    }

    fn answer(&mut self, names: &mut dyn Namer, result: Option<&pull::PullResult>) {
        if let Some(before) = self.stage.stage(if result.is_some() {
            Answer::Answered
        } else {
            Answer::Asked
        }) {
            before.release(names);
        }
        self.end = result.and_then(End::of).map(Box::new);
        self.bounds = result.map_or_default(End::bounds);
        self.part = result
            .and_then(|result| result.hash.as_deref())
            .map(Box::from);
    }

    /// docs/spec/sync/pages.yaml, Known
    fn lacking<'a>(
        &'a self,
        names: &'a dyn Namer,
        page: &'a pull::PullPage,
    ) -> impl Iterator<Item = [u8; 8]> + 'a {
        page.members
            .iter()
            .filter(|member| member.sent == pull::Sent::Alone)
            .filter(|member| {
                !self
                    .prints
                    .names(names, member.print, &member.table, &member.id)
            })
            .map(|member| member.print)
    }

    fn lacks(&self, names: &dyn Namer, page: &pull::PullPage) -> bool {
        self.lacking(names, page).next().is_some()
    }

    /// docs/spec/sync/pages.yaml, Known
    fn rewrote(&self, names: &dyn Namer, page: &pull::PullPage, known: &[u8]) -> bool {
        let known = known.as_chunks::<8>().0;
        let mut lacking = self.lacking(names, page).peekable();
        lacking.peek().is_some()
            && lacking.all(|print| known.binary_search(&print).is_ok() && !self.prints.holds(print))
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn take(
        &mut self,
        names: &mut dyn Namer,
        page: &mut pull::PullPage,
    ) -> Option<pull::PullResult> {
        if let Some(seam) = page.seam.take() {
            self.seam = Some(seam);
        }
        let prints = Prints::name(
            names,
            page.members
                .iter()
                .map(|member| (member.print, &*member.table, &member.id, false)),
        );
        std::mem::replace(&mut self.prints, prints).release(names);
        self.owed = false;
        self.again = None;
        self.handed = page.up_to;
        let result = page.result.take();
        self.answer(names, result.as_ref());
        result
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    fn release(self, names: &mut dyn Namer) {
        self.prints.release(names);
        if let Some(before) = self.stage.into_before() {
            before.release(names);
        }
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    fn fork(&self, names: &mut dyn Namer) -> Self {
        Self {
            end: self.end.clone(),
            bounds: self.bounds.clone(),
            loan: self.loan.clone(),
            prints: self.prints.fork(names),
            owed: self.owed,
            again: self.again.clone(),
            handed: self.handed,
            stage: self.stage.fork(names),
            landed: self.landed,
            pace: self.pace,
            currency: self.currency,
            ..self.asked()
        }
    }

    /// docs/spec/sync/pages.yaml, Unchanged
    fn unchanged(
        &self,
        names: &dyn Namer,
        prints: &Prints,
        page: &mut pull::PullPage,
        items: usize,
    ) -> RemoteResult<storage::Membership> {
        page.changes.retain(|change| {
            !self.prints.holds(change.fingerprint.print)
                || self
                    .again
                    .as_ref()
                    .is_some_and(|again| again.names(&change.row.table, &change.row.id))
        });
        self.prints.moved(names, prints, items)
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    fn printed(&self, names: &dyn Namer) -> Vec<u8> {
        self.prints
            .printed(names)
            .filter(|(_, table, id)| {
                !self
                    .again
                    .as_ref()
                    .is_some_and(|again| again.names(table, id))
            })
            .flat_map(|(print, ..)| print)
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Landed
    fn holds(&self, answer: &PageAnswer) -> bool {
        matches!(answer, PageAnswer::Rows { page, .. }
        if page.texts.is_empty()
            && page.members.len() == self.prints.len()
            && page.result.as_ref().and_then(|result| result.hash.as_deref()) == self.part.as_deref()
            && page.members.iter().all(|member| self.prints.holds(member.print)))
    }

    /// docs/spec/sync/pages.yaml, Untaken; docs/spec/queries/watches.yaml, `StoreRefused`
    fn restore(&mut self, names: &mut dyn Namer) {
        if !self.stage.waits() {
            return;
        }
        let before = self
            .stage
            .before_mut()
            .map_or_default(|before| std::mem::take(&mut before.prints));
        std::mem::replace(&mut self.prints, before).release(names);
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`
    fn kept(&self, names: &mut dyn Namer) -> Self {
        Self {
            prints: self.prints.stale(names),
            ..self.asked()
        }
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    fn unprint(&mut self, print: [u8; 8]) {
        self.prints.unprint(print);
        if let Some(before) = self.stage.before_mut() {
            before.unprint(print);
        }
    }

    /// docs/spec/sync/pages.yaml, Lent
    fn splits(&self) -> impl Iterator<Item = Endpoint> + use<'_> {
        self.bounds.iter().flat_map(End::places)
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn list(&self) -> List {
        List::of(self.function(), self.args())
    }

    /// docs/spec/sync/remote.yaml, Positioned
    fn end(&self) -> Option<(&str, Option<&str>)> {
        self.end
            .as_ref()
            .map(|end| (end.cursor.as_str(), end.last.as_deref()))
    }

    /// docs/spec/sync/remote.yaml, Strayed
    fn sent(&self) -> Option<Place> {
        let cursor = self.args().pointer(CURSOR)?.as_str()?;
        Some((self.list(), Endpoint::End(cursor.to_owned())))
    }

    /// docs/spec/sync/remote.yaml, Strayed
    fn stops(&self) -> Option<Place> {
        let stops = (
            self.list(),
            Endpoint::End(self.end.as_deref()?.cursor.clone()),
        );
        (self.sent().as_ref() != Some(&stops)).then_some(stops)
    }
}

/// docs/spec/sync/remote.yaml, Positioned
enum Start {
    First,
    After { args: Value },
    Lone { args: Value, wants: Place },
    Orphan,
}

struct Ask {
    then: Then,
    subscriber: Option<SubscriberId>,
    /// docs/spec/sync/pages.yaml, Abreast
    named: Option<Arc<Named>>,
    /// docs/spec/sync/pages.yaml, Restated
    subscription: crate::Subscribed,
}

#[derive(Default)]
struct Read {
    answers: Vec<PageAnswer>,
}

/// docs/spec/sync/remote.yaml, Positioned
enum Then {
    Open {
        open: Box<HeldPage>,
        own: bool,
    },
    /// docs/spec/sync/remote.yaml, Opened
    Rerun {
        page_id: Arc<str>,
        known: Vec<u8>,
    },
}

/// docs/spec/sync/remote.yaml, Staged
#[derive(Default)]
enum Pass {
    #[default]
    Idle,
    Reconcile(Stage),
    /// docs/spec/sync/remote.yaml, Opened
    Advance(Option<Work>),
}

impl Pass {
    /// docs/spec/sync/remote.yaml, Opened
    fn owed(&self) -> usize {
        match self {
            Self::Reconcile(Stage::Take(work)) | Self::Advance(Some(work)) => {
                usize::from(work.rerun.is_some())
            }
            Self::Idle | Self::Reconcile(Stage::Begin | Stage::Open(_)) | Self::Advance(None) => 0,
        }
    }
}

/// docs/spec/sync/remote.yaml, Opened
enum Stage {
    Begin,
    Open(Opener),
    Take(Work),
}

/// docs/spec/sync/remote.yaml, Opened
#[derive(Default)]
struct Opener {
    ready: VecDeque<Key>,
}

/// docs/spec/sync/remote.yaml, Opened
type Opened = (HeldPage, Open, Pin);

/// docs/spec/sync/remote.yaml, Opened
type Pin = Option<Box<value::Digest>>;

/// docs/spec/sync/pages.yaml, Subscribed
struct Lapse {
    subscriber: SubscriberId,
    stamp: u64,
    held: HeldPage,
    /// docs/spec/sync/pages.yaml, Abreast
    named: Option<Arc<Named>>,
}

/// docs/spec/sync/remote.yaml, Opened
#[derive(Default)]
struct Work {
    rerun: Option<Arc<str>>,
}

/// docs/spec/sync/remote.yaml, Opened
#[derive(Debug, Clone, Copy, Default)]
struct Stance {
    /// docs/spec/sync/remote.yaml, Opened
    list: List,
    /// docs/spec/sync/remote.yaml, Opened
    landed: bool,
    /// docs/spec/queries/watches.yaml, Late
    whole: bool,
    /// docs/spec/sync/remote.yaml, Opened
    pending: u32,
    /// docs/spec/sync/remote.yaml, Opened
    back: Option<Mark>,
    /// docs/spec/sync/pages.yaml, Lent
    loan: Loan,
}

/// docs/spec/sync/pages.yaml, Lent
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Loan {
    #[default]
    Borrows,
    Spent,
}

impl Stance {
    /// docs/spec/sync/remote.yaml, Opened
    fn waiting(self) -> bool {
        self.back.is_none() && !(self.landed && self.pending == 0)
    }

    /// docs/spec/sync/driver.yaml, Heard
    fn outstanding(self) -> bool {
        self.back.map_or(!self.landed, |mark| mark == Mark::Reasked)
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn refuses(self) -> bool {
        self.back.is_some()
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn opens(self) -> bool {
        !matches!(
            self.back,
            Some(Mark::Invalid | Mark::Failed | Mark::Withheld)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Landed,
    /// docs/spec/sync/remote.yaml, Refusals
    Invalid,
    /// docs/spec/sync/remote.yaml, Refusals
    Refused,
    /// docs/spec/sync/remote.yaml, Refusals
    Failed,
    /// docs/spec/sync/remote.yaml, Positioned
    Orphaned,
    /// docs/spec/sync/pages.yaml, Withheld
    Withheld,
    /// docs/spec/sync/remote.yaml, Refusals
    Reasked,
}

/// docs/spec/sync/driver.yaml, Heard
pub(crate) type Seat = Arc<(String, String)>;

/// docs/spec/sync/driver.yaml, Heard; docs/spec/sync/pages.yaml, Closed
#[derive(Debug, Default)]
pub(crate) struct Seats {
    pages: BTreeMap<Arc<str>, Vec<Seat>>,
    rows: BTreeMap<Seat, BTreeSet<Arc<str>>>,
    /// docs/spec/fields/sequencer.yaml, Lag
    turned: Vec<Seat>,
    /// docs/spec/sync/pages.yaml, Abreast
    writer: Option<sequence::Writer>,
    /// docs/spec/sync/pages.yaml, Abreast
    texts: BTreeMap<String, BTreeMap<String, Vec<Told>>>,
    /// docs/spec/sync/pages.yaml, Abreast
    renamed: BTreeSet<Arc<str>>,
    /// docs/spec/sync/pages.yaml, Restated
    retold: BTreeSet<Seat>,
    /// docs/spec/sync/pages.yaml, Abreast
    landings: u64,
    /// docs/spec/sync/pages.yaml, Abreast
    unlanded: BTreeSet<Arc<str>>,
    /// docs/spec/sync/pages.yaml, Restated
    outweighed: BTreeSet<Arc<str>>,
    /// docs/spec/sync/remote.yaml, Transited
    unanswered: BTreeSet<Arc<str>>,
}

/// docs/spec/sync/pages.yaml, Abreast
#[derive(Debug)]
struct Told {
    text: Text,
    members: Vec<String>,
    landed: u64,
}

impl Seats {
    /// docs/spec/sync/pages.yaml, Abreast
    fn seat(&mut self, page_id: &Arc<str>, mut rows: Vec<Seat>) {
        rows.sort_unstable();
        rows.dedup();
        let was = self.pages.remove(page_id).unwrap_or_default();
        for row in &rows {
            if was.binary_search(row).is_ok() {
                continue;
            }
            let pages = self.rows.entry(Arc::clone(row)).or_default();
            if pages.is_empty() {
                self.turned.push(Arc::clone(row));
            }
            pages.insert(Arc::clone(page_id));
            if self
                .texts
                .get(&row.0)
                .is_some_and(|told| told.contains_key(&row.1))
            {
                self.renamed.insert(Arc::clone(page_id));
            }
        }
        for row in was {
            if rows.binary_search(&row).is_err() {
                self.leave(row, page_id);
            }
        }
        if !rows.is_empty() {
            self.pages.insert(Arc::clone(page_id), rows);
        }
    }

    fn unseat(&mut self, page_id: &str) {
        for row in self.pages.remove(page_id).into_iter().flatten() {
            self.leave(row, page_id);
        }
        self.renamed.remove(page_id);
        self.unlanded.remove(page_id);
        self.outweighed.remove(page_id);
    }

    fn leave(&mut self, row: Seat, page_id: &str) {
        if let Some(pages) = self.rows.get_mut(&row) {
            pages.remove(page_id);
            if pages.is_empty() {
                self.rows.remove(&row);
                self.turned.push(row);
            }
        }
    }

    /// docs/spec/sync/driver.yaml, Heard; docs/spec/principles.yaml, Cost
    fn row(&self, page_id: &str, table: &str, id: &str) -> Seat {
        let seated = self.pages.get(page_id).map_or(&[][..], Vec::as_slice);
        seated
            .binary_search_by(|seat| (seat.0.as_str(), seat.1.as_str()).cmp(&(table, id)))
            .map_or_else(
                |_| Arc::new((table.to_owned(), id.to_owned())),
                |at| Arc::clone(&seated[at]),
            )
    }

    /// docs/spec/sync/driver.yaml, Heard
    #[must_use]
    pub(crate) fn holds(&self, row: &Seat) -> bool {
        self.rows.contains_key(row)
    }

    /// docs/spec/sync/driver.yaml, Heard
    pub(crate) fn turned(&mut self) -> Vec<Seat> {
        std::mem::take(&mut self.turned)
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn write(&mut self, writer: sequence::Writer) {
        if self.writer != Some(writer) {
            self.writer = Some(writer);
            self.renamed.extend(self.pages.keys().cloned());
        }
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn name(&mut self, row: &Seat, text: Text, members: Vec<String>) {
        let told = self
            .texts
            .entry(row.0.clone())
            .or_default()
            .entry(row.1.clone())
            .or_default();
        let held = told.iter_mut().find(|told| told.text.name == text.name);
        if held
            .as_ref()
            .is_some_and(|told| told.text == text && told.members == members)
        {
            return;
        }
        if held.as_ref().is_none_or(|told| told.members != members) {
            self.retold.insert(Arc::clone(row));
        }
        let moved = held.as_ref().map_or_else(
            || text.version.is_some(),
            |told| {
                (told.text.version, told.text.adopted, told.text.pair)
                    != (text.version, text.adopted, text.pair)
            },
        );
        if moved {
            self.landings += 1;
        }
        let landed = if moved { self.landings } else { 0 };
        match held {
            Some(told) => {
                if moved {
                    told.landed = landed;
                }
                told.text = text;
                told.members = members;
            }
            None => told.push(Told {
                text,
                members,
                landed,
            }),
        }
        self.renamed
            .extend(self.rows.get(row).into_iter().flatten().cloned());
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn unname(&mut self, row: &Seat, name: &str) {
        let Some(rows) = self.texts.get_mut(&row.0) else {
            return;
        };
        if let Some(told) = rows.get_mut(&row.1) {
            let named = told.len();
            told.retain(|told| *told.text.name != *name);
            if told.len() < named {
                self.renamed
                    .extend(self.rows.get(row).into_iter().flatten().cloned());
            }
            if told.is_empty() {
                rows.remove(&row.1);
            }
        }
        if rows.is_empty() {
            self.texts.remove(&row.0);
        }
    }

    /// docs/spec/sync/pages.yaml, Restated
    pub(crate) fn brought(&mut self, row: &Seat, name: &str) {
        let told = self
            .texts
            .get_mut(&row.0)
            .and_then(|rows| rows.get_mut(&row.1))
            .and_then(|told| told.iter_mut().find(|told| *told.text.name == *name));
        if let Some(told) = told {
            self.landings += 1;
            told.landed = self.landings;
        }
    }

    /// docs/spec/sync/pages.yaml, Abreast
    fn named<'a>(&self, rows: impl Iterator<Item = (&'a str, &'a str)>) -> Option<Arc<Named>> {
        let writer = self.writer?;
        let mut told: Vec<&Told> = rows
            .filter_map(|(table, row)| self.texts.get(table)?.get(row))
            .flatten()
            .collect();
        if told.is_empty() {
            return None;
        }
        told.sort_by_key(|told| told.landed);
        let mut members: Vec<String> = told
            .iter()
            .flat_map(|told| told.members.iter().cloned())
            .collect();
        members.sort_unstable();
        members.dedup();
        let texts = told.into_iter().map(|told| told.text.clone()).collect();
        let writer = value::Hex::encode(&writer.0);
        Some(Arc::new(Named::new(Some(writer), members, texts)))
    }

    /// docs/spec/sync/pages.yaml, Abreast
    fn renamed(&mut self) -> BTreeSet<Arc<str>> {
        std::mem::take(&mut self.renamed)
    }

    /// docs/spec/sync/pages.yaml, Restated
    fn retold(&mut self) -> BTreeSet<Seat> {
        std::mem::take(&mut self.retold)
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn strand(&mut self, row: &Seat) {
        for page_id in self.rows.get(row).into_iter().flatten() {
            self.unlanded.insert(Arc::clone(page_id));
            self.renamed.insert(Arc::clone(page_id));
        }
    }

    /// docs/spec/sync/pages.yaml, Restated
    pub(crate) fn outweigh(&mut self, row: &Seat) {
        for page_id in self.rows.get(row).into_iter().flatten() {
            self.outweighed.insert(Arc::clone(page_id));
            self.renamed.insert(Arc::clone(page_id));
        }
    }

    /// docs/spec/sync/remote.yaml, Transited
    #[must_use]
    pub(crate) fn stands(&self, row: &Seat) -> bool {
        self.rows.get(row).is_some_and(|pages| {
            pages.iter().all(|page_id| {
                !self.unanswered.contains(page_id) && !self.renamed.contains(page_id)
            })
        })
    }
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent lifecycle facts: restored, scoped, and what a turn owes"
)]
pub(crate) struct RowsLane {
    /// docs/spec/sync/driver.yaml, Heard
    pub(crate) seats: Seats,
    index: Index,
    /// docs/spec/sync/remote.yaml, Watched
    closing: BTreeMap<Arc<str>, Box<PageWatch>>,
    /// docs/spec/principles.yaml, Cost
    pub pages: BTreeMap<Arc<str>, Box<HeldPage>>,
    /// docs/spec/sync/peers.yaml, Landed
    roomed: Vec<(String, String, Vec<u8>)>,
    /// docs/spec/fields/feeds.yaml, Tail
    pub tails: super::tails::Tails,
    /// docs/spec/fields/feeds.yaml, Tail
    retails: BTreeSet<Arc<str>>,
    /// docs/spec/fields/feeds.yaml, Unrevoked, Durable
    pub ungranted: super::tails::Ungranted,
    /// docs/spec/sync/remote.yaml, Positioned
    entries: BTreeMap<(Key, Box<str>), Arc<str>>,
    restored: bool,
    /// docs/spec/sync/remote.yaml, Staged
    landed: usize,
    /// docs/spec/sync/remote.yaml, Opened
    standings: BTreeMap<Key, Stance>,
    /// docs/spec/sync/driver.yaml, Heard
    ledger: Ledger,
    /// docs/spec/sync/remote.yaml, Opened
    waiting: usize,
    refused: usize,
    /// docs/spec/sync/remote.yaml, Opened
    opening: BTreeSet<Key>,
    /// docs/spec/sync/remote.yaml, Opened
    pendings: BTreeSet<(String, Arc<str>)>,
    /// docs/spec/sync/remote.yaml, Opened
    scoped: bool,
    /// docs/spec/sync/remote.yaml, Restored
    subscribed: BTreeSet<Key>,
    /// docs/spec/mutations/online.yaml, Roused
    pub(super) woken: Woken,
    /// docs/spec/sync/remote.yaml, Refusals
    refusals: BTreeMap<Key, Option<Refused>>,
    /// docs/spec/sync/pages.yaml, Owed
    said: BTreeMap<Key, Refused>,
    /// docs/spec/sync/pages.yaml, Subscribed
    failing: BTreeMap<Key, Lapse>,
    /// docs/spec/sync/remote.yaml, Refusals
    stood: BTreeSet<Key>,
    /// docs/spec/sync/remote.yaml, Positioned
    ends: BTreeSet<(Place, Arc<str>)>,
    /// docs/spec/sync/pages.yaml, Lent
    splits: BTreeSet<(Place, Arc<str>)>,
    /// docs/spec/sync/remote.yaml, Strayed
    left: BTreeSet<Place>,
    strays: Vec<(Key, Place)>,
    astray: BTreeSet<Key>,
    /// docs/spec/sync/remote.yaml, Refusals
    rereading: BTreeSet<(Key, String)>,
    /// docs/spec/sync/remote.yaml, Restored
    filed: BTreeMap<Arc<str>, BTreeSet<Arc<str>>>,
    unread: BTreeSet<String>,
    /// docs/spec/sync/remote.yaml, Opened
    asking: Option<Ask>,
    ahead: BTreeMap<u64, Ask>,
    fronts: u64,
    asked: BTreeSet<Key>,
    owning: usize,
    standing: Vec<Arc<str>>,
    pass: Pass,
    owed: bool,
    /// docs/spec/sync/remote.yaml, Watched
    answered: usize,
    answered_order: BTreeSet<(Timestamp, Arc<str>)>,
    /// docs/spec/sync/remote.yaml, Opened
    reopening: bool,
    /// docs/spec/queries/watches.yaml, Settled; docs/spec/sync/pages.yaml, Watch
    pushed: Option<Timestamp>,
    /// docs/spec/sync/remote.yaml, Positioned
    backlog: Backlog,
    /// docs/spec/queries/watches.yaml, Behind
    behind: bool,
    watching: BTreeSet<(QueryId, Arc<str>)>,
    opened: BTreeMap<QueryId, (String, String)>,
    /// docs/spec/sync/hosted.yaml, Printed
    rereads: BTreeMap<QueryId, Arc<str>>,
    seen: u64,
    /// docs/spec/sync/remote.yaml, Restored
    superseded: Vec<String>,
    /// docs/spec/sync/remote.yaml, Restored
    superseding: Vec<String>,
    /// docs/spec/sync/remote.yaml, Opened
    begun: bool,
    /// docs/spec/sync/remote.yaml, Restored
    pins: BTreeMap<Key, Pin>,
    /// docs/spec/sync/remote.yaml, Restored
    repinning: BTreeSet<Key>,
    /// docs/spec/sync/remote.yaml, Opened
    front: Front,
    /// docs/spec/queries/watches.yaml, Late
    told_behind: BTreeMap<Key, Box<str>>,
    stirred_behind: BTreeSet<Key>,
    parted: Vec<((String, String), i64)>,
    valid: Option<Timestamp>,
    confirmed: Option<Timestamp>,
}

impl RowsLane {
    fn turn(&mut self, page_id: &str, step: &mut dyn FnMut(&mut Waits)) {
        let at = (Bound::Included(page_id), Bound::Included(page_id));
        if let Some((id, page)) = self.pages.range_mut::<str, _>(at).next() {
            step(&mut page.waits);
            self.index
                .file(id, &mut page.waits, &mut self.seats.unanswered);
        }
    }

    fn opened_watch(&mut self, page_id: &str, watch: Box<PageWatch>, unanswered: bool) {
        let mut watch = Some(watch);
        self.turn(page_id, &mut |waits| {
            if let Some(watch) = watch.take() {
                waits.watch = Watch::Open(watch);
            }
            waits.printed = false;
            waits.unanswered = unanswered;
        });
    }

    fn waits(&self, page_id: &str) -> Option<&Waits> {
        self.pages.get(page_id).map(|page| &page.waits)
    }

    fn watch_of(&self, page_id: &str) -> Option<&PageWatch> {
        self.waits(page_id)
            .and_then(|waits| waits.watch.held())
            .or_else(|| self.closing.get(page_id).map(|watch| &**watch))
    }

    fn sleeps(&self, page_id: &str) -> bool {
        self.waits(page_id)
            .is_some_and(|waits| matches!(waits.home, Home::Dormant { .. }))
    }

    fn lingers(&self, page_id: &str) -> bool {
        self.waits(page_id)
            .is_some_and(|waits| matches!(waits.home, Home::Lingers(_)))
    }

    fn owes_watch(&self, page_id: &str) -> bool {
        self.waits(page_id).is_some_and(|waits| waits.watch.owes())
    }

    /// docs/spec/sync/remote.yaml, Watched
    pub(crate) fn watched_page(&self, query: QueryId) -> Option<(Arc<str>, (String, String))> {
        let page_id = Self::queried(&self.watching, query).next()?;
        Some((Arc::clone(page_id), self.page_of(page_id)?))
    }

    /// docs/spec/sync/hosted.yaml, Printed
    pub(crate) fn prints(&mut self, page_id: &str, base: &SyncClient, lines: &[String]) -> bool {
        #[cfg(feature = "counters")]
        let _prints = storage::Phase::enter("rows: prints");
        let Some(page) = self.pages.get_mut(page_id) else {
            return true;
        };
        let mut waits = std::mem::take(&mut page.waits);
        let shown = Self::printed_watch(page, &mut waits, (page_id, base), lines);
        page.waits = waits;
        shown
    }

    fn printed_watch(
        held: &HeldPage,
        waits: &mut Waits,
        (page_id, base): (&str, &SyncClient),
        lines: &[String],
    ) -> bool {
        let Some(watch) = waits.watch.held_mut() else {
            return true;
        };
        let first = std::mem::replace(&mut watch.first, First::Taken);
        if first == First::Change && watch.taken.is_none() {
            return false;
        }
        if let Some(lines) = waits.reprinted.take() {
            watch.printed = Some(lines.into_boxed_slice());
        }
        let stands = match base.latest_results().get(&watch.subscriber_id) {
            Some(FunctionResult::Value(value)) if watch.spans(held) => {
                match PageAnswer::decode(value.shared(), page_id.to_owned(), held.opened()) {
                    Ok(answer @ PageAnswer::Rows { .. }) => held.holds(&answer),
                    Ok(PageAnswer::Refused { .. } | PageAnswer::Withheld { .. }) => held.owed,
                    Err(_) => false,
                }
            }
            _ => false,
        };
        let same = watch.printed.as_deref() == Some(lines);
        if !same {
            watch.printed = Some(lines.into());
        }
        let opened = first == First::Run && watch.taken.is_none();
        !(stands && (same || opened))
    }

    pub(crate) fn opens_of(&self, query: QueryId) -> Option<(String, String)> {
        self.opened.get(&query).cloned()
    }

    /// docs/spec/sync/remote.yaml, Watched
    pub(crate) fn released(&mut self, query: QueryId) {
        self.opened.remove(&query);
        self.rereads.remove(&query);
    }

    /// docs/spec/sync/hosted.yaml, Printed
    pub(crate) fn reread(&mut self, query: QueryId, lines: &[String]) {
        if let Some(page_id) = self.rereads.get(&query).map(Arc::clone) {
            self.turn(&page_id, &mut |waits| {
                waits.reprinted = Some(lines.to_vec());
            });
        }
    }

    /// docs/spec/sync/remote.yaml, Restored
    pub(crate) fn page_of(&self, page_id: &str) -> Option<(String, String)> {
        self.pages
            .get(page_id)
            .map(|page| (page.function().to_owned(), page.result_key().to_owned()))
    }

    /// docs/spec/sync/remote.yaml, Opened
    #[must_use]
    pub(crate) fn key(page_id: &str) -> String {
        format!("{PAGE_KEY}{page_id}")
    }

    /// docs/spec/sync/remote.yaml, Opened
    #[must_use]
    pub(crate) fn page_id(key: &str) -> Option<&str> {
        key.strip_prefix(PAGE_KEY)
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn page_key(&self, page_id: &str) -> Arc<str> {
        self.pages
            .get_key_value(page_id)
            .map_or_else(|| Arc::from(page_id), |(page_id, _)| Arc::clone(page_id))
    }

    /// docs/spec/sync/remote.yaml, Staged
    fn hold(&mut self, names: &mut dyn Namer, page_id: Arc<str>, mut page: HeldPage) {
        if self.pages.get(&page_id).is_some_and(|held| {
            held.result_key() != page.result_key() || held.position != page.position
        }) {
            self.lapse(&page_id);
        }
        let mut before = self.pages.remove(&page_id);
        if let Some(held) = &mut before {
            page.waits = std::mem::take(&mut held.waits);
        } else if let Some(watch) = self.closing.remove(&page_id) {
            page.waits.watch = Watch::Close(watch);
        }
        page.waits.reset = false;
        if let Some(held) = &before {
            page.landed = held.landed;
            page.currency = held.currency;
            self.unmark(&page_id, held);
            self.unfile(held.result_key(), &page_id);
        } else {
            page.currency = Currency::Unread;
            self.tally(false, page.landed);
        }
        self.filed
            .entry(Arc::clone(&page.query.result_cache_key))
            .or_default()
            .insert(Arc::clone(&page_id));
        self.opening.remove(&page.scope);
        self.ledger.leave(&page.scope);
        self.mark(&page.scope, Mark::Orphaned, false);
        self.mark(&page.scope, Mark::Withheld, false);
        self.mark(&page.scope, Mark::Reasked, false);
        if page.primary() {
            self.mark(&page.scope, Mark::Landed, page.landed);
        }
        self.entries.insert(
            (page.scope.clone(), page.position.clone()),
            Arc::clone(&page_id),
        );
        let dormant =
            !self.subscribed.contains(&page.scope) && !matches!(page.waits.home, Home::Lingers(_));
        let slept = matches!(page.waits.home, Home::Dormant { .. });
        let woke = !dormant && slept;
        if dormant {
            page.pace = Pace::Current;
            if !slept {
                page.waits.home = Home::Dormant { unread: false };
            }
            self.woken.stir();
        } else if woke {
            page.waits.home = Home::Awake;
            self.tails.relist(&page_id);
        }
        self.retails.insert(Arc::clone(&page_id));
        if !page.stage.answered() && !dormant {
            self.pendings
                .insert((page.function().to_owned(), Arc::clone(&page_id)));
            self.pend(&page.scope, true);
        }
        let list = page.list();
        let holds = self.holds(&page).is_some();
        if self.subscribed.contains(&page.scope) {
            self.ledger.send(&page.scope, page.sent());
        }
        for end in page.end.iter().flat_map(|end| end.places()) {
            let place = (list, end);
            self.reach(&place, holds);
            self.ends.insert((place, Arc::clone(&page_id)));
        }
        for split in page.splits() {
            self.splits.insert(((list, split), Arc::clone(&page_id)));
        }
        // docs/spec/sync/pages.yaml, Watch
        if dormant {
            page.waits.watch.close();
        } else {
            let answered = page.stage.answered();
            let span = PageWatch::span(&page);
            page.waits.watched(&span, answered, woke);
            if !answered {
                self.backlog.push_back(Arc::clone(&page_id));
            }
        }
        let (mut held, before) = match before {
            Some(mut held) => {
                let before = std::mem::replace(&mut *held, page);
                (held, Some(before))
            }
            None => (Box::new(page), None),
        };
        held.stage.keep(names, before);
        let scope = held.scope.clone();
        let key = Arc::clone(&page_id);
        self.pages.insert(page_id, held);
        self.turn(&key, &mut |_| {});
        self.ledger.moved(&key);
        self.reseat(names, &key);
        self.refresh_scope(&scope);
    }

    /// docs/spec/sync/driver.yaml, Heard; docs/spec/sync/pages.yaml, Closed
    fn reseat(&mut self, names: &dyn Namer, page_id: &Arc<str>) {
        let rows = match self.pages.get(page_id) {
            Some(page) if self.subscribed.contains(&page.scope) => {
                let members = page.prints.members(names);
                let mut rows = Vec::with_capacity(members.size_hint().1.unwrap_or(0));
                rows.extend(members.map(|(table, id)| self.seats.row(page_id, table, id)));
                rows
            }
            _ => Vec::new(),
        };
        self.seats.seat(page_id, rows);
    }

    /// docs/spec/sync/remote.yaml, Restored
    fn unfile(&mut self, key: &str, page_id: &str) {
        if let Some(pages) = self.filed.get_mut(key) {
            pages.remove(page_id);
            if pages.is_empty() {
                self.filed.remove(key);
                self.unread.insert(key.to_owned());
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Restored
    fn sweep(
        &mut self,
        session: &Session,
        pulls: &PullLane,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        while let Some(key) = self.unread.first() {
            if !key.is_empty() && !self.filed.contains_key(key.as_str()) && !pulls.scope.reads(key)
            {
                let files = session
                    .store
                    .step(Partition, move |store| Ok(store.result().delete(key)?))?;
                tick.stored(files);
            }
            self.unread.pop_first();
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Strayed
    fn holds(&self, page: &HeldPage) -> Option<Place> {
        page.stops()
            .filter(|_| self.subscribed.contains(&page.scope))
    }

    /// docs/spec/sync/remote.yaml, Strayed
    fn met(&self, place: &Place) -> bool {
        Self::marked(&self.ends, place.clone())
            .filter_map(|page_id| self.pages.get(page_id))
            .any(|page| {
                #[cfg(feature = "counters")]
                crate::LATER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.holds(page).is_some()
            })
    }

    /// docs/spec/sync/remote.yaml, Later
    fn reach(&mut self, place: &Place, holds: bool) {
        for key in self.ledger.reach(place, holds) {
            if self.back(&key) == Some(Mark::Orphaned) {
                self.mark(&key, Mark::Reasked, true);
            }
            self.opening.insert(key);
            self.reopening = true;
        }
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub(crate) fn rooms(&mut self) -> Vec<(String, String, Vec<u8>)> {
        std::mem::take(&mut self.roomed)
    }

    pub(crate) fn tracks(&self, page_id: &str) -> bool {
        self.pages
            .get(page_id)
            .is_some_and(|held| self.standings.contains_key(&held.scope))
    }

    fn pieces_settled(&self, key: &Key) -> bool {
        let mut any = false;
        for (_, page_id) in self.entry_pages(key) {
            any = true;
            if self.sleeps(page_id)
                || !self
                    .pages
                    .get(&**page_id)
                    .is_some_and(|page| page.settled())
            {
                return false;
            }
        }
        any
    }

    fn pieces_current(&self, key: &Key) -> bool {
        let mut any = false;
        for (_, page_id) in self.entry_pages(key) {
            any = true;
            if self.sleeps(page_id)
                || !self
                    .pages
                    .get(&**page_id)
                    .is_some_and(|page| page.settled_current())
            {
                return false;
            }
        }
        any
    }

    fn scope_whole_settled(&self, key: &Key) -> bool {
        self.subscribed.contains(key)
            && self
                .standings
                .get(key)
                .is_some_and(|standing| standing.landed && standing.back.is_none())
            && self.pieces_settled(key)
    }

    fn scope_behind(&self, key: &Key) -> bool {
        self.subscribed.contains(key)
            && self
                .standings
                .get(key)
                .is_some_and(|standing| standing.whole && standing.back.is_none())
            && !(self
                .standings
                .get(key)
                .is_some_and(|standing| standing.landed)
                && self.pieces_current(key))
    }

    fn refresh_scope(&mut self, key: &Key) {
        if self.scope_whole_settled(key)
            && let Some(standing) = self.standings.get_mut(key)
        {
            standing.whole = true;
        }
        self.stirred_behind.insert(key.clone());
    }

    /// docs/spec/queries/watches.yaml, Late
    pub(crate) fn tell(&mut self, scope: &Scope, tick: &mut RemoteTick) {
        while let Some(key) = self.stirred_behind.pop_first() {
            let wanted = self
                .scope_behind(&key)
                .then(|| scope.get(&key))
                .flatten()
                .map(|subscription| &*subscription.result_cache_key)
                .filter(|result_key| !result_key.is_empty());
            match (self.told_behind.get(&key).map(Box::as_ref), wanted) {
                (Some(told), Some(wanted)) if told == wanted => {}
                (told, wanted) => {
                    if let Some(old) = told.map(str::to_owned) {
                        self.told_behind.remove(&key);
                        tick.events.push(crate::TickEvent::PageCaught(old));
                    }
                    if let Some(new) = wanted {
                        self.told_behind.insert(key, new.into());
                        tick.events
                            .push(crate::TickEvent::PageBehind(new.to_owned()));
                    }
                }
            }
        }
    }

    /// docs/spec/queries/watches.yaml, Late
    fn behind_page(&mut self, page_id: &Arc<str>) {
        if self.sleeps(page_id) {
            return;
        }
        let Some(page) = self.pages.get_mut(&**page_id) else {
            return;
        };
        if !self.subscribed.contains(&page.scope) || page.pace == Pace::Behind {
            return;
        }
        page.pace = Pace::Behind;
        let scope = page.scope.clone();
        self.stirred_behind.insert(scope);
    }

    fn clear_behind_page(&mut self, page_id: &str) {
        let Some(page) = self.pages.get_mut(page_id) else {
            return;
        };
        if page.pace == Pace::Current {
            return;
        }
        page.pace = Pace::Current;
        let scope = page.scope.clone();
        self.refresh_scope(&scope);
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn refused_entry(&self, scope: &Key) -> bool {
        self.entry_pages(scope).any(|(_, page_id)| {
            self.waits(page_id)
                .is_some_and(|waits| waits.refusing.is_some())
        })
    }

    fn forget(&mut self, page_id: &str) -> Option<HeldPage> {
        self.seats.unseat(page_id);
        self.lapse(page_id);
        let (page_id, mut held) = self.pages.remove_entry(page_id)?;
        self.woken.stir();
        let page_id = &page_id;
        for owed in [Obligation::Page, Obligation::Named] {
            self.ledger.end(&owed(Arc::clone(page_id)));
        }
        self.tally(std::mem::take(&mut held.landed), false);
        self.recount(page_id, held.currency, Currency::Unread);
        held.currency = Currency::Unread;
        self.tails.left(page_id);
        self.retails.insert(Arc::clone(page_id));
        self.unfile(held.result_key(), page_id);
        let refused = held.waits.refusing.is_some();
        self.index
            .drop(page_id, &mut held.waits, &mut self.seats.unanswered);
        if let Some(watch) = held.waits.watch.take() {
            self.closing.insert(Arc::clone(page_id), watch);
        }
        let was = std::mem::take(&mut held.waits);
        held.waits.landing = was.landing;
        held.waits.reprinted = was.reprinted;
        self.backlog.remove(page_id);
        self.unmark(page_id, &held);
        if held.primary() {
            self.mark(&held.scope, Mark::Landed, false);
        }
        if refused && !self.refused_entry(&held.scope) {
            self.mark(&held.scope, Mark::Failed, false);
        }
        if self.entry_pages(&held.scope).next().is_none()
            && self
                .standings
                .get(&held.scope)
                .is_some_and(|standing| standing.opens())
        {
            self.opening.insert(held.scope.clone());
        }
        self.refresh_scope(&held.scope);
        Some(*held)
    }

    /// docs/spec/sync/pages.yaml, Closed
    fn lull(
        &mut self,
        session: &Session,
        names: &mut dyn Namer,
        behind: &mut super::held::Paged,
        key: &Key,
    ) -> RemoteResult<()> {
        if !self.subscribed.contains(key) {
            return Ok(());
        }
        // docs/spec/storage/durability.md, Cached
        let mut pages = Vec::new();
        for (_, page_id) in self.entry_pages(key) {
            let disclosed =
                if self.asks_again(page_id) || self.answering(session, names, page_id)? {
                    None
                } else {
                    Some(Self::disclosed(session, page_id)?)
                };
            pages.push((Arc::clone(page_id), disclosed));
        }
        self.subscribed.remove(key);
        for (page_id, disclosed) in pages {
            if let Some(page) = self.pages.get_mut(&page_id) {
                page.pace = Pace::Current;
            }
            match disclosed {
                None => self.linger(&page_id),
                Some(disclosed) => self.sleep(names, behind, &page_id, disclosed),
            }
        }
        self.stirred_behind.insert(key.clone());
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Staged
    fn land(&mut self, page_id: &str, on: bool) {
        if let Some(page) = self.pages.get_mut(page_id) {
            if on {
                page.loan = None;
            }
            let before = std::mem::replace(&mut page.landed, on);
            self.tally(before, on);
        }
    }

    /// docs/spec/sync/remote.yaml, Staged
    const fn tally(&mut self, before: bool, after: bool) {
        match (before, after) {
            (false, true) => self.landed += 1,
            (true, false) => self.landed -= 1,
            (false, false) | (true, true) => {}
        }
    }

    /// docs/spec/sync/pages.yaml, Closed; docs/spec/sync/driver.yaml, Heard
    fn sleep(
        &mut self,
        names: &mut dyn Namer,
        behind: &mut super::held::Paged,
        page_id: &Arc<str>,
        disclosed: Vec<String>,
    ) {
        if let Some(mut page) = self.forget(page_id) {
            page.landed = true;
            self.hold(names, Arc::clone(page_id), page);
            self.tails.relist(page_id);
            behind.moved.extend(disclosed);
            self.retails.insert(Arc::clone(page_id));
        }
    }

    /// docs/spec/sync/driver.yaml, Heard
    fn disclosed(session: &Session, page_id: &str) -> RemoteResult<Vec<String>> {
        let subscription = Self::key(page_id);
        session.store.step(Partition, |store| {
            Ok(store.fields().disclosed(&subscription)?)
        })
    }

    fn linger(&mut self, page_id: &Arc<str>) {
        if self
            .pages
            .get(page_id)
            .is_none_or(|page| !self.subscribed.contains(&page.scope))
        {
            self.seats.unseat(page_id);
        }
        self.turn(page_id, &mut |waits| {
            waits.home = Home::Lingers(Check::Unread);
        });
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(crate) fn dormant(&self, subscription: &str) -> bool {
        Self::page_id(subscription).is_some_and(|page_id| self.sleeps(page_id))
    }

    /// docs/spec/sync/pages.yaml, Rewritten, `CatchUp`
    pub(crate) fn unprint(&mut self, names: &mut dyn Namer, unprinted: &[(String, [u8; 8])]) {
        for (subscription, print) in unprinted {
            let Some(page_id) = Self::page_id(subscription).map(|page_id| self.page_key(page_id))
            else {
                continue;
            };
            let dormant = self.sleeps(&page_id);
            let Some(page) = self.pages.get_mut(&page_id) else {
                continue;
            };
            if dormant && !page.stage.waits() {
                std::mem::take(&mut page.prints).release(names);
                self.turn(&page_id, &mut |waits| {
                    waits.home = Home::Dormant { unread: true };
                });
            } else {
                page.unprint(*print);
            }
        }
    }

    /// docs/spec/sync/pages.yaml, `CatchUp`
    pub(crate) fn awake(&self, key: &str) -> bool {
        Self::page_id(key).is_some_and(|page_id| self.counts(page_id))
    }

    /// docs/spec/sync/peers.yaml, Switched
    fn switch(&self, key: &str) -> Option<Switch> {
        let page = self.pages.get(Self::page_id(key)?)?;
        Some(page.switch)
    }

    /// docs/spec/sync/peers.yaml, Answered
    pub(crate) fn covers(&self, key: &str) -> bool {
        self.switch(key) == Some(Switch::Landed) && !self.dormant(key)
    }

    /// docs/spec/sync/peers.yaml, Waited
    pub(crate) fn unanswered(&self, key: &str) -> bool {
        self.switch(key)
            .is_some_and(|switch| switch != Switch::Landed)
    }

    /// docs/spec/sync/peers.yaml, Waited
    pub(crate) fn owes(&self, key: &str) -> bool {
        self.unanswered(key) && !self.dormant(key)
    }

    /// docs/spec/mutations/online.yaml, Woken
    pub(crate) fn page_stand(&self, name: &str) -> storage::PageStand {
        use storage::PageStand;
        let Some(page_id) = Self::page_id(name) else {
            return PageStand::Other;
        };
        if !self.restored {
            return PageStand::Dormant;
        }
        if !self.pages.contains_key(page_id) {
            return PageStand::Other;
        }
        if self.counts(page_id) {
            PageStand::Counted
        } else if self.sleeps(page_id) {
            PageStand::Dormant
        } else {
            PageStand::Asked
        }
    }

    /// docs/spec/mutations/online.yaml, Woken
    pub(crate) fn unconfirmable(&self) -> bool {
        !self.restored
            || self.index.dormant > 0
            || !self.answered_order.is_empty()
            || self.answered != self.pages.len()
    }

    /// docs/spec/mutations/online.yaml, Roused
    pub(crate) fn wake(&mut self, pages: &[String], scope: &mut Scope) -> BTreeSet<Key> {
        let mut held = BTreeSet::new();
        for page in pages
            .iter()
            .filter_map(|name| self.pages.get(Self::page_id(name)?))
        {
            let app = scope.get(&page.scope).is_some();
            if self.woken.rouse(&page.scope, app) {
                if !app {
                    let entry = (self.entries)
                        .get(&(page.scope.clone(), Box::default()))
                        .and_then(|entry| self.pages.get(entry))
                        .unwrap_or(page);
                    scope.insert(page.scope.clone(), Arc::clone(&entry.query));
                }
                held.insert(page.scope.clone());
            }
        }
        held
    }

    /// docs/spec/queries/watches.yaml, Upgraded
    pub(crate) fn current(&self, key: &str) -> bool {
        self.filed
            .get(key)
            .is_some_and(|pages| pages.iter().all(|page_id| self.counts(page_id)))
    }

    fn counts(&self, page_id: &str) -> bool {
        !self.sleeps(page_id)
            && self
                .pages
                .get(page_id)
                .is_some_and(|page| page.currency.current())
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn mark(&mut self, key: &Key, mark: Mark, on: bool) -> bool {
        let Some(standing) = self.standings.get_mut(key) else {
            return false;
        };
        let before = *standing;
        if mark == Mark::Landed {
            standing.landed = on;
        } else if on && standing.back != Some(Mark::Invalid) {
            standing.back = Some(mark);
        } else if !on && standing.back == Some(mark) {
            standing.back = None;
        }
        let after = *standing;
        let changed = before.landed != after.landed || before.back != after.back;
        if after.landed && !before.landed {
            self.stood.insert(key.clone());
        }
        self.count(key, Some(before), Some(after));
        if before.refuses() && !after.refuses() {
            self.said.remove(key);
            self.refusals.insert(key.clone(), None);
        }
        if matches!(mark, Mark::Failed | Mark::Withheld) && on {
            self.opening.remove(key);
        }
        self.refresh_scope(key);
        changed
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn pend(&mut self, key: &Key, on: bool) {
        let Some(standing) = self.standings.get_mut(key) else {
            return;
        };
        let before = *standing;
        standing.pending = if on {
            standing.pending + 1
        } else {
            standing.pending.saturating_sub(1)
        };
        let after = *standing;
        self.count(key, Some(before), Some(after));
    }

    fn count(&mut self, key: &Key, before: Option<Stance>, after: Option<Stance>) {
        let owed = |standing: Option<Stance>| standing.is_some_and(Stance::outstanding);
        match (owed(before), owed(after)) {
            (false, true) => {
                let list = after.map_or_default(|standing| standing.list);
                self.ledger.file(Obligation::Entry(key.clone()), &|| list);
            }
            (true, false) => self.ledger.end(&Obligation::Entry(key.clone())),
            (false, false) | (true, true) => {}
        }
        for (standing, add) in [(before, false), (after, true)] {
            let Some(standing) = standing else {
                continue;
            };
            for (count, holds) in [
                (&mut self.waiting, standing.waiting()),
                (&mut self.refused, standing.back.is_some()),
            ] {
                if holds {
                    *count = if add { *count + 1 } else { *count - 1 };
                }
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Held
    pub(crate) fn rescope(
        &mut self,
        left: &BTreeSet<Key>,
        held: &BTreeSet<Key>,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
    ) -> RemoteResult<()> {
        let scope = &mut pulls.scope;
        // docs/spec/queries/pagination.yaml, Journal
        if !std::mem::replace(&mut self.scoped, true) {
            session.ops.scoped(&|key| scope.get(key).is_some());
        }
        self.unread.append(&mut scope.unread());
        for key in left {
            let standing = self.standings.remove(key);
            self.count(key, standing, None);
            self.said.remove(key);
            self.opening.remove(key);
            self.front.remove(key);
            self.ledger.leave(key);
            self.ledger.send(key, None);
            self.astray.remove(key);
            self.unreread(key);
            self.repinning.remove(key);
            session.ops.journaled(key, None);
            self.stirred_behind.insert(key.clone());
        }
        for key in left {
            self.lull(session, names, &mut pulls.paged, key)?;
        }
        for key in held {
            let Some(subscription) = scope.get(key) else {
                continue;
            };
            if !self.standings.contains_key(key) {
                self.rehold(key);
            }
            self.rejournal(session, key);
            self.rouse(session, names, key)?;
            // docs/spec/mutations/online.yaml, Roused
            if !self.woken.alone(key) && self.pins.get(key) != Some(&Self::pin(subscription)) {
                self.repinning.insert(key.clone());
            }
            let rekeyed: Vec<Arc<str>> = self
                .entry_pages(key)
                .filter(|(_, page_id)| {
                    !self.asks(page_id)
                        && self.pages.get(&**page_id).is_some_and(|page| {
                            page.result_key() != &*subscription.result_cache_key
                        })
                })
                .map(|(_, page_id)| Arc::clone(page_id))
                .collect();
            for page_id in rekeyed {
                self.ledger.moved(&page_id);
                self.backlog.push_back(page_id);
            }
            if self.standings.contains_key(key) {
                self.refresh_scope(key);
                continue;
            }
            let standing = Stance {
                list: List::of(&subscription.pull_fn, &subscription.pull_args),
                landed: self
                    .entries
                    .get(&(key.clone(), Box::default()))
                    .and_then(|page_id| self.pages.get(page_id))
                    .is_some_and(|page| page.landed),
                whole: false,
                pending: self
                    .entry_pages(key)
                    .filter(|(_, page_id)| {
                        self.pages
                            .get(&**page_id)
                            .is_some_and(|page| !page.stage.answered())
                    })
                    .fold(0, |pending, _| pending + 1),
                back: (!subscription.paged()).then_some(Mark::Invalid),
                loan: Loan::Borrows,
            };
            self.count(key, None, Some(standing));
            if standing.landed {
                self.stood.insert(key.clone());
            }
            self.standings.insert(key.clone(), standing);
            self.refresh_scope(key);
            if !standing.opens() {
                self.refusals.insert(
                    key.clone(),
                    Some(
                        RemoteError::InvalidConfig(
                            "a replicated query's page size is not a whole number of at least 1"
                                .to_owned(),
                        )
                        .cause()
                        .into(),
                    ),
                );
            } else if self.entry_pages(key).next().is_none() {
                self.opening.insert(key.clone());
                self.front.push(key);
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Held
    fn rehold(&mut self, key: &Key) {
        let pages = self
            .entry_pages(key)
            .map(|(_, page_id)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in pages {
            self.turn(&page_id, &mut |waits| {
                if matches!(waits.home, Home::Lingers(_)) {
                    waits.home = Home::Awake;
                }
            });
        }
    }

    /// docs/spec/sync/pages.yaml, `CatchUp`
    fn rouse(&mut self, session: &Session, names: &mut dyn Namer, key: &Key) -> RemoteResult<()> {
        if self.subscribed.contains(key) {
            return Ok(());
        }
        // docs/spec/storage/durability.md, Cached
        let dormant = self
            .entry_pages(key)
            .map(|(_, page_id)| Arc::clone(page_id))
            .filter(|page_id| self.sleeps(page_id))
            .collect::<Vec<_>>();
        for page_id in &dormant {
            self.reload(session, names, page_id)?;
        }
        self.subscribed.insert(key.clone());
        for page_id in dormant {
            let stage = self.pages.get_mut(&page_id).map(|page| {
                let settled = Staged::settled(page.stage.answer());
                std::mem::replace(&mut page.stage, settled)
            });
            if let Some(mut page) = self.pages.get(&page_id).map(|page| page.fork(names)) {
                if let Some(stage) = stage {
                    page.stage = stage;
                }
                self.land(&page_id, false);
                self.hold(names, page_id, page);
            }
        }
        let awake: Vec<Arc<str>> = self
            .entry_pages(key)
            .map(|(_, page_id)| Arc::clone(page_id))
            .filter(|page_id| !self.sleeps(page_id))
            .collect();
        for page_id in awake {
            self.reseat(names, &page_id);
            // docs/spec/sync/remote.yaml, Strayed
            let Some(page) = self.pages.get(&page_id) else {
                continue;
            };
            let sent = page.sent();
            let held: Vec<Place> = self
                .holds(page)
                .iter()
                .flat_map(|_| page.end.iter().flat_map(|end| end.places()))
                .map(|end| (page.list(), end))
                .collect();
            self.ledger.send(key, sent);
            for place in held {
                self.reach(&place, true);
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, `CatchUp`, Untaken
    fn reload(
        &mut self,
        session: &Session,
        names: &mut dyn Namer,
        page_id: &str,
    ) -> RemoteResult<()> {
        if self.unread_prints(page_id) {
            let prints = Self::stored_prints(session, page_id)?;
            self.load(names, page_id, &prints);
        }
        Ok(())
    }

    fn load(&mut self, names: &mut dyn Namer, page_id: &str, prints: &[storage::RemotePrint]) {
        if let Some(page) = self.pages.get_mut(page_id) {
            let stored = Prints::stored(names, prints);
            std::mem::replace(&mut page.prints, stored).release(names);
        }
        self.turn(page_id, &mut |waits| {
            if let Home::Dormant { unread } = &mut waits.home {
                *unread = false;
            }
        });
    }

    fn unread_prints(&self, page_id: &str) -> bool {
        self.waits(page_id)
            .is_some_and(|waits| matches!(waits.home, Home::Dormant { unread: true }))
    }

    fn stored_prints(
        session: &Session,
        page_id: &str,
    ) -> RemoteResult<Arc<[storage::RemotePrint]>> {
        let key = Self::key(page_id);
        session
            .store
            .step(Partition, |store| Ok(store.remote().held().prints(&key)?))
    }

    /// docs/spec/sync/peers.yaml, Scope; docs/spec/storage/durability.md, Cached
    fn projecting(
        &self,
        session: &Session,
        names: &dyn Namer,
        page_id: &str,
    ) -> RemoteResult<Vec<storage::RemotePrint>> {
        self.pages.get(page_id).map_or_else(
            || Ok(Vec::new()),
            |page| Self::projected(session, &page.prints.spell(names)?),
        )
    }

    /// docs/spec/sync/peers.yaml, Scope
    fn projected(
        session: &Session,
        prints: &[storage::RemotePrint],
    ) -> RemoteResult<Vec<storage::RemotePrint>> {
        session
            .store
            .step(Partition, |store| Ok(store.rooms().projected(prints)?))
    }

    fn unmark(&mut self, page_id: &Arc<str>, held: &HeldPage) {
        let entry = (held.scope.clone(), held.position.clone());
        if self
            .entries
            .get(&entry)
            .is_some_and(|holder| holder == page_id)
        {
            self.entries.remove(&entry);
        }
        if !held.stage.answered() {
            self.pendings
                .remove(&(held.function().to_owned(), Arc::clone(page_id)));
            self.pend(&held.scope, false);
        }
        let list = held.list();
        if let Some(stopped) = self.holds(held)
            && self.ledger.sent(&stopped).is_some()
        {
            self.left.insert(stopped);
        }
        for end in held.end.iter().flat_map(|end| end.places()) {
            self.ends.remove(&((list, end), Arc::clone(page_id)));
        }
        for split in held.splits() {
            self.splits.remove(&((list, split), Arc::clone(page_id)));
        }
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn marked<K: Ord + Clone>(
        index: &BTreeSet<(K, Arc<str>)>,
        key: K,
    ) -> impl Iterator<Item = &Arc<str>> {
        index
            .range((key.clone(), Arc::<str>::default())..)
            .take_while(move |(marked, _)| *marked == key)
            .map(|(_, page_id)| page_id)
    }

    /// docs/spec/sync/remote.yaml, Later
    fn start(&self, subscription: &RemoteSubscription) -> Start {
        let mut args = subscription.pull_args.clone();
        let list = List::of(&subscription.pull_fn, &args);
        let found = |place: Place| {
            let ends = || {
                Self::marked(&self.ends, place.clone())
                    .filter_map(|page_id| self.pages.get(page_id))
            };
            ends()
                .find(|page| self.holds(page).is_some())
                .or_else(|| ends().next())?
                .end
                .as_deref()
        };
        if let Some(cursor) = &subscription.cursor {
            let Some(row) = cursor.boundary.get("rowId").and_then(Value::as_str) else {
                return Start::Orphan;
            };
            let wants = (list, Endpoint::Last(row.to_owned()));
            let Some(end) = found(wants.clone()) else {
                return Start::Lone { args, wants };
            };
            let Some(slot) = args.pointer_mut(&cursor.path) else {
                return Start::Orphan;
            };
            *slot = Value::String(end.cursor.clone());
            return Start::After { args };
        }
        let Some(hosted) = args.pointer(CURSOR).and_then(Value::as_str) else {
            return Start::First;
        };
        let wants = (list, Endpoint::End(hosted.to_owned()));
        if found(wants.clone()).is_some() {
            Start::After { args }
        } else {
            Start::Lone { args, wants }
        }
    }

    /// docs/spec/sync/remote.yaml, Refusals
    fn failed(&self, entry: &Key) -> bool {
        self.standings
            .get(entry)
            .is_some_and(|standing| standing.back == Some(Mark::Failed))
    }

    /// docs/spec/sync/remote.yaml, Positioned
    fn entry_pages(&self, scope: &Key) -> impl Iterator<Item = (&str, &Arc<str>)> + use<'_> {
        let scope = scope.clone();
        self.entries
            .range((
                Bound::Included((scope.clone(), Box::default())),
                Bound::Unbounded,
            ))
            .take_while(move |((entry, _), _)| *entry == scope)
            .map(|((_, position), page_id)| (&**position, page_id))
    }

    /// docs/spec/sync/remote.yaml, Positioned
    fn piece(&self, scope: &Key, position: &str, index: usize) -> String {
        let after = (scope.clone(), Box::<str>::from(position));
        let following = self
            .entries
            .range((Bound::Excluded(after), Bound::Unbounded))
            .next()
            .filter(|((entry, _), _)| entry == scope)
            .map(|((_, following), _)| &**following);
        if following.is_none() && position.len() >= SEGMENT {
            let (stem, last) = position.split_at(position.len() - SEGMENT);
            let beside = usize::from_str_radix(last, 16)
                .ok()
                .map(|last| last + index)
                .filter(|beside| *beside <= 0xffff);
            if let Some(beside) = beside {
                return format!("{stem}{beside:04x}");
            }
        }
        let next = following.and_then(|following| following.strip_prefix(position));
        let zeros = next.map_or_default(|rest| {
            rest.as_bytes()
                .chunks(SEGMENT)
                .take_while(|segment| *segment == FIRST.as_bytes())
                .count()
                + 1
        });
        format!("{position}{}{index:04x}", FIRST.repeat(zeros))
    }

    /// docs/spec/sync/remote.yaml, Restored
    pub(crate) fn restore(
        &mut self,
        session: &Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
    ) -> RemoteResult<()> {
        if self.restored {
            return Ok(());
        }
        let (held, keys, pending) = session.store.step(Partition, |store| {
            let remote = store.remote();
            let fields = store.fields();
            let mut pending = BTreeSet::new();
            for follow in fields.followed()? {
                let place = (follow.table, follow.row, follow.field);
                if fields.pending(&place)? {
                    pending.extend(fields.disclosers(&place.0, &place.1)?);
                }
            }
            Ok((
                remote.held().list()?,
                remote.subscription().list()?,
                pending,
            ))
        })?;
        for page in held {
            let Some(page_id) = Self::page_id(&page.subscription) else {
                continue;
            };
            // docs/spec/sync/pages.yaml, Held
            let Some(scope) = Key::decode(&page.scope) else {
                self.superseded.push(page.subscription);
                continue;
            };
            let page_id = Arc::<str>::from(page_id);
            let subscribed = self.subscribed.contains(&scope);
            let lingers = pending.contains(&page.subscription) && !subscribed;
            if !self.standings.contains_key(&scope) && subscribed {
                self.superseded.push(page.subscription);
                continue;
            }
            self.land(&page_id, true);
            let prints = if lingers || subscribed {
                Self::stored_prints(session, &page_id)?
            } else {
                Arc::from([])
            };
            let mut page = HeldPage::stored(names, page, &prints, scope);
            page.landed = true;
            page.waits.home = if lingers {
                Home::Lingers(Check::Unread)
            } else if subscribed {
                Home::Awake
            } else {
                Home::Dormant { unread: true }
            };
            self.hold(names, page_id, page);
        }
        let superseded = self
            .superseded
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        let mut orphaned = Vec::new();
        for key in keys {
            if superseded.contains(key.as_str()) {
                continue;
            }
            match Self::page_id(&key) {
                Some(page_id) if self.pages.contains_key(page_id) => {}
                // docs/spec/sync/remote.yaml, Restored
                Some(_) => orphaned.push(key),
                None => drop(pulls.writes.stage_last(Self::delete(key))),
            }
        }
        self.superseded.extend(orphaned);
        self.supersede(pulls);
        if !self.superseded.is_empty() {
            self.owed = true;
        }
        self.restored = true;
        self.woken.stir();
        Ok(())
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`
    pub(crate) fn discard(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        page_id: &str,
    ) -> RemoteResult<()> {
        let page_id = self.page_key(page_id);
        let unit = self.discarded(session, names, pulls, &page_id)?;
        self.stray(session, names, pulls)?;
        self.stage(session, names, pulls, &mut unit.into_iter())
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`
    fn discarded(
        &mut self,
        session: &Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        page_id: &Arc<str>,
    ) -> RemoteResult<Option<Stash>> {
        let Some(held) = self.pages.get(page_id) else {
            return Ok(None);
        };
        let scope = held.scope.clone();
        if self.entry_pages(&scope).nth(1).is_none() {
            if let Some(held) = self.forget(page_id) {
                held.release(names);
            }
            self.release(names, pulls, Self::key(page_id));
            // docs/spec/sync/remote.yaml, Opened
            self.reopen(scope);
            return Ok(None);
        }
        self.keep(session, names, page_id, None)
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`; docs/spec/sync/pages.yaml, `CatchUp`
    fn keep(
        &mut self,
        session: &Session,
        names: &mut dyn Namer,
        page_id: &Arc<str>,
        part: Option<pull::PullResult>,
    ) -> RemoteResult<Option<Stash>> {
        self.reload(session, names, page_id)?;
        let Some(held) = self.pages.get_mut(page_id) else {
            return Ok(None);
        };
        held.restore(names);
        let mut held = held.kept(names);
        held.answer(names, part.as_ref());
        let scope = held.scope.clone();
        self.hold(names, Arc::clone(page_id), held);
        Ok(Some(Stash {
            page_id: page_id.to_string(),
            scope,
            page: Self::empty(None),
            kept: true,
            part,
            members: storage::Membership::Whole(Arc::from([])),
        }))
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`
    pub(crate) fn refuse(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        (pages, at, generation): (&[&str], usize, u64),
        error: &RemoteError,
    ) -> RemoteResult<()> {
        let mut unit = Vec::with_capacity(pages.len());
        for (place, page_id) in pages.iter().enumerate() {
            let page_id = self.page_key(page_id);
            self.lapse(&page_id);
            if place == at {
                unit.extend(self.refused_page(session, names, pulls, &page_id, error)?);
            } else if self.respanned(&page_id) {
                unit.extend(self.discarded(session, names, pulls, &page_id)?);
            } else {
                self.untaken(names, &page_id, generation);
            }
        }
        self.stray(session, names, pulls)?;
        self.stage(session, names, pulls, &mut unit.into_iter())
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn respanned(&self, page_id: &str) -> bool {
        self.pages.get(page_id).is_some_and(|page| {
            page.stage
                .before()
                .is_none_or(|before| before.seam != page.seam)
        })
    }

    fn refused_page(
        &mut self,
        session: &Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        page_id: &Arc<str>,
        error: &RemoteError,
    ) -> RemoteResult<Option<Stash>> {
        let Some(held) = self.pages.get(page_id) else {
            return Ok(None);
        };
        let scope = held.scope.clone();
        if held.waits.refusing.is_none()
            && self
                .rereading
                .insert((scope.clone(), String::from(&*held.position)))
        {
            return self.discarded(session, names, pulls, page_id);
        }
        let refused = (held.printed(names), held.part.as_deref().map(str::to_owned));
        self.turn(page_id, &mut |waits| {
            waits.refusing.get_or_insert_with(|| refused.clone());
        });
        if self.mark(&scope, Mark::Failed, true) {
            self.refusals.insert(scope, Some(error.cause().into()));
        }
        self.keep(session, names, page_id, Some(Self::nothing()))
    }

    /// docs/spec/sync/pages.yaml, Withheld
    fn withhold(&mut self, scope: Key, why: Refused) {
        if self.mark(&scope, Mark::Withheld, true) {
            self.refusals.insert(scope, Some(why));
        }
    }

    /// docs/spec/sync/remote.yaml, Refusals
    fn unreread(&mut self, entry: &Key) {
        let reread = self
            .rereading
            .range((entry.clone(), String::new())..)
            .take_while(|(held, _)| held == entry)
            .cloned()
            .collect::<Vec<_>>();
        for page in reread {
            self.rereading.remove(&page);
        }
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn reopen(&mut self, scope: Key) {
        if self
            .standings
            .get(&scope)
            .is_some_and(|standing| standing.opens())
            && self.entry_pages(&scope).next().is_none()
        {
            self.opening.insert(scope);
            self.reopening = true;
        }
    }

    /// docs/spec/sync/remote.yaml, Staged
    pub(crate) fn landed(
        &mut self,
        names: &mut dyn Namer,
        page_id: &Arc<str>,
        read_at: Option<Timestamp>,
        generation: u64,
    ) {
        let Some(page) = self.pages.get_mut(page_id) else {
            return;
        };
        let ended = page.stage.end(generation);
        let newest = ended.is_some();
        if newest {
            page.switch.commit();
        }
        if let Some(before) = ended.and_then(Staged::into_before) {
            before.release(names);
        }
        self.stood(page_id, read_at);
        if newest {
            self.retails.insert(Arc::clone(page_id));
        }
    }

    /// docs/spec/queries/watches.yaml, Rewritten
    pub(crate) fn rewritten(&mut self, page_id: &str) {
        let scope = self.pages.get(page_id).map(|page| page.scope.clone());
        if let Some(scope) = scope {
            self.stood.insert(scope);
        }
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn stood(&mut self, page_id: &str, read_at: Option<Timestamp>) {
        let Some((id, page)) = self.pages.get_key_value(page_id) else {
            return;
        };
        self.ledger.moved(id);
        self.ledger.end(&Obligation::Page(Arc::clone(id)));
        if self.heard(page_id) {
            self.ledger.end(&Obligation::Named(self.page_key(page_id)));
        }
        let entry = page.scope.clone();
        let scope = page.primary().then(|| page.scope.clone());
        let answered = page.stage.answered();
        if let Some(at) = read_at.filter(|_| !self.sleeps(page_id)) {
            self.answered_at(page_id, at);
        }
        // docs/spec/sync/remote.yaml, Refusals
        if self
            .waits(page_id)
            .is_none_or(|waits| waits.refusing.is_none())
        {
            if answered && let Some(page) = self.pages.get(page_id) {
                self.rereading
                    .remove(&(entry.clone(), String::from(&*page.position)));
            }
            if self.failed(&entry) && !self.refused_entry(&entry) {
                self.mark(&entry, Mark::Failed, false);
            }
        }
        if answered {
            self.clear_behind_page(page_id);
        }
        self.land(page_id, true);
        if let Some(scope) = scope {
            self.mark(&scope, Mark::Landed, true);
        }
        self.refresh_scope(&entry);
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn answered_at(&mut self, page_id: &str, at: Timestamp) {
        self.move_currency(page_id, &|currency| currency.read_at(at));
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn move_currency(&mut self, page_id: &str, step: &dyn Fn(Currency) -> Currency) {
        let Some(page) = self.pages.get_mut(page_id) else {
            return;
        };
        let before = page.currency;
        page.currency = step(before);
        let after = page.currency;
        if !before.current() && after.current() {
            self.woken.stir();
        }
        let id = self.page_key(page_id);
        self.recount(&id, before, after);
        // docs/spec/sync/pages.yaml, `CatchUp`
        if !before.current() && after.current() {
            self.tails.relist(page_id);
        }
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn recount(&mut self, page_id: &Arc<str>, before: Currency, after: Currency) {
        if before == after {
            return;
        }
        if let Currency::Behind(at) = before {
            self.answered_order.remove(&(at, Arc::clone(page_id)));
        }
        if let Currency::Behind(at) = after {
            self.answered_order.insert((at, Arc::clone(page_id)));
        }
        match (before.read(), after.read()) {
            (None, Some(_)) => self.answered += 1,
            (Some(_), None) => self.answered -= 1,
            (None, None) | (Some(_), Some(_)) => {}
        }
    }

    /// docs/spec/sync/pages.yaml, Untaken
    pub(crate) fn untaken(&mut self, names: &mut dyn Namer, page_id: &Arc<str>, generation: u64) {
        let Some(before) = self
            .pages
            .get_mut(page_id)
            .and_then(|page| page.stage.end(generation))
        else {
            return;
        };
        match before.into_before() {
            Some(before) => {
                self.hold(names, Arc::clone(page_id), *before);
                self.untake(page_id);
            }
            None => {
                if let Some(held) = self.forget(page_id) {
                    let scope = held.scope.clone();
                    // docs/spec/sync/pages.yaml, Lent
                    if held.loan.is_some()
                        && let Some(standing) = self.standings.get_mut(&scope)
                    {
                        standing.loan = Loan::Spent;
                    }
                    held.release(names);
                    self.reopen(scope);
                }
            }
        }
    }

    fn untake(&mut self, page_id: &Arc<str>) {
        self.lapse(page_id);
        if self.pages.contains_key(page_id) {
            self.behind_page(page_id);
            self.ledger.moved(page_id);
            self.backlog.push_back(Arc::clone(page_id));
        }
    }

    /// docs/spec/sync/remote.yaml, Opened
    #[must_use]
    pub(crate) fn pending(&self) -> (usize, usize) {
        (self.waiting, self.refused)
    }

    /// docs/spec/sync/remote.yaml, Watched
    #[must_use]
    pub(crate) fn owing(&self, session: &Session) -> usize {
        usize::from(self.asking.is_some())
            + self.ahead.len()
            + self.backlog.len()
            + self.pass.owed()
            + self.index.reset
            + usize::from(self.pushed > Some(session.base.version().ts))
    }

    /// docs/spec/sync/remote.yaml, Watched
    #[must_use]
    pub(crate) fn unobserved(&self, session: &Session) -> bool {
        let results = session.base.latest_results();
        !self.backlog.is_empty()
            || results
                .since(self.seen)
                .chain(results.stood().iter().copied())
                .any(|query| Self::queried(&self.watching, query).next().is_some())
            || self.index.fenced().is_some()
            || self.failing.values().any(|failing| {
                results
                    .stamp(&failing.subscriber)
                    .is_some_and(|stamp| stamp != failing.stamp)
            })
            || self
                .index
                .of(Due::Look)
                .chain(self.index.of(Due::Unseen))
                .any(|page_id| {
                    self.watch_of(page_id).is_some_and(|watch| {
                        results
                            .stamp(&watch.subscriber_id)
                            .is_some_and(|latest| NonZeroU64::new(latest) != watch.taken)
                    })
                })
    }

    pub(crate) fn clear(&mut self, session: &mut Session) {
        for watch in std::mem::take(&mut self.closing).into_values() {
            session.base.unsubscribe(watch.subscriber_id);
        }
        let pages = self.pages.keys().map(Arc::clone).collect::<Vec<_>>();
        for page_id in &pages {
            self.turn(page_id, &mut |waits| {
                if let Some(watch) = waits.watch.take() {
                    session.base.unsubscribe(watch.subscriber_id);
                    waits.unanswered = true;
                }
                waits.watch = Watch::None;
            });
        }
        self.tails.clear(session);
        self.retails.clear();
        self.ungranted.clear();
        for failing in std::mem::take(&mut self.failing).into_values() {
            session.base.unsubscribe(failing.subscriber);
        }
        let current = self
            .pages
            .iter()
            .filter(|(_, held)| held.currency.current())
            .map(|(page_id, _)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in current {
            self.move_currency(&page_id, &Currency::unapplied);
        }
        for page_id in &pages {
            self.lapse(page_id);
            self.turn(page_id, &mut |waits| {
                waits.printed = false;
                waits.reprinted = None;
                waits.landing = false;
                waits.refusing = None;
            });
        }
        self.watching.clear();
        self.opened.clear();
        self.rereads.clear();
        self.backlog.clear();
        for page_id in &pages {
            let Some(page) = self.pages.get(page_id) else {
                continue;
            };
            if self.sleeps(page_id) {
                continue;
            }
            let answered = page.stage.answered();
            self.ledger.moved(page_id);
            if answered {
                self.turn(page_id, &mut |waits| waits.watch.owe());
            } else {
                self.backlog.push_back(Arc::clone(page_id));
            }
        }
        self.pushed = None;
        for held in self.pages.values_mut() {
            held.pace = Pace::Current;
        }
        for standing in self.standings.values_mut() {
            standing.whole = false;
        }
        self.stirred_behind.extend(self.told_behind.keys().cloned());
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn asks(&self, page_id: &str) -> bool {
        matches!(
            &self.asking,
            Some(Ask { then: Then::Rerun { page_id: asked, .. }, .. }) if **asked == *page_id
        )
    }

    /// docs/spec/sync/remote.yaml, Refusals
    pub(crate) fn reconnected(&mut self, scope: &Scope) {
        for held in self.pages.values_mut() {
            held.pace = Pace::Current;
            held.switch = Switch::Owed;
        }
        self.stirred_behind.extend(self.told_behind.keys().cloned());
        self.stirred_behind.extend(self.standings.keys().cloned());
        self.said.clear();
        while let Some(page_id) = self.index.first(Due::Refused) {
            self.turn(&page_id, &mut |waits| waits.refusing = None);
            self.ledger.moved(&page_id);
            self.backlog.push_back(page_id);
        }
        let mut rekeying = self
            .pages
            .iter()
            .filter(|(page_id, page)| {
                scope
                    .get(&page.scope)
                    .is_some_and(|entry| &*entry.result_cache_key != page.result_key())
                    && !self.asks(page_id)
            })
            .map(|(page_id, page)| {
                (
                    page.scope.clone(),
                    String::from(&*page.position),
                    Arc::clone(page_id),
                )
            })
            .collect::<Vec<_>>();
        rekeying.sort();
        for (_, _, page_id) in rekeying {
            self.ledger.moved(&page_id);
            self.backlog.push_back(page_id);
        }
        // docs/spec/sync/remote.yaml, Refusals
        for (key, standing) in &mut self.standings {
            if standing.back == Some(Mark::Withheld) && !self.failing.contains_key(key) {
                standing.back = Some(Mark::Reasked);
                let list = standing.list;
                self.ledger.file(Obligation::Entry(key.clone()), &|| list);
                self.opening.insert(key.clone());
                self.reopening = true;
                self.owed = true;
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Applied
    fn kept_through(&self, session: &Session, latest: Timestamp) -> Timestamp {
        self.index
            .of(Due::Restated)
            .filter(|page_id| self.unanswered_again(session, page_id))
            .filter_map(|page_id| self.pages.get(&**page_id)?.currency.read())
            .fold(latest, Timestamp::min)
    }

    /// docs/spec/sync/pages.yaml, Applied
    #[must_use]
    pub(crate) fn answered_through(
        &self,
        session: &Session,
        latest: Timestamp,
    ) -> Option<Timestamp> {
        if self.pages.is_empty() {
            return Some(latest);
        }
        let latest = self.kept_through(session, latest);
        if self.answered + self.index.dormant != self.pages.len() {
            return None;
        }
        Some(
            self.answered_order
                .first()
                .map_or(latest, |(at, _)| (*at).min(latest)),
        )
    }

    /// docs/spec/sync/remote.yaml, Opened
    pub(crate) const fn scoped(&self) -> bool {
        self.scoped
    }

    /// docs/spec/sync/pages.yaml, Quiet
    #[must_use]
    pub(crate) fn releasable(&self, session: &Session) -> bool {
        self.idle()
            && self.ahead.is_empty()
            && !self.owed
            && self.scoped
            && self.waiting == 0
            && self.opening.is_empty()
            && self.pendings.is_empty()
            && !self.reopening
            && self.repinning.is_empty()
            && self.landed == self.pages.len()
            && !self.unobserved(session)
    }

    /// docs/spec/queries/pagination.yaml, Complete
    #[must_use]
    pub(crate) fn quiet(&self, session: &Session) -> bool {
        self.releasable(session) && !self.asking_again(session)
    }

    /// docs/spec/sync/pages.yaml, Restated
    fn asking_again(&self, session: &Session) -> bool {
        self.index
            .of(Due::Restated)
            .any(|page_id| self.unanswered_again(session, page_id))
    }

    /// docs/spec/sync/pages.yaml, Swap
    fn settle(&mut self, names: &mut dyn Namer, pulls: &mut PullLane) {
        self.supersede(pulls);
        if self.superseded.is_empty() || !self.opening.is_empty() || !self.ahead.is_empty() {
            return;
        }
        for key in std::mem::take(&mut self.superseded) {
            // docs/spec/sync/remote.yaml, Opened
            if Self::page_id(&key).is_some_and(|page_id| self.pages.contains_key(page_id)) {
                continue;
            }
            self.release(names, pulls, key);
        }
    }

    /// docs/spec/sync/remote.yaml, Opened
    #[must_use]
    fn idle(&self) -> bool {
        self.asking.is_none() && matches!(self.pass, Pass::Idle)
    }

    /// docs/spec/sync/remote.yaml, Opened
    pub(crate) fn sync(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        paused: bool,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        self.owed = true;
        self.drive(session, names, pulls, paused, tick)
    }

    /// docs/spec/sync/remote.yaml, Watched
    pub(crate) fn advance(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        paused: bool,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        if self.idle() && !self.owed {
            self.pass = Pass::Advance(None);
        }
        self.restate(session, names)?;
        self.drive(session, names, pulls, paused, tick)
    }

    /// docs/spec/sync/auth/switch.yaml, Paused
    fn drive(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        paused: bool,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        self.stray(session, names, pulls)?;
        if !paused {
            self.recover(session, names, pulls, tick)?;
        }
        loop {
            // docs/spec/sync/remote.yaml, Opened
            if !(matches!(self.pass, Pass::Idle) && self.owed) {
                self.front(session, names, pulls)?;
            }
            if self.asking.is_some() || self.owning > 0 {
                break;
            }
            match std::mem::replace(&mut self.pass, Pass::Idle) {
                Pass::Idle => {
                    if !self.owed {
                        break;
                    }
                    self.restore(session, names, pulls)?;
                    self.owed = false;
                    self.repin(session, names, pulls);
                    self.stray(session, names, pulls)?;
                    self.reopening = false;
                    self.pass = Pass::Reconcile(Stage::Begin);
                }
                // docs/spec/storage/end.md, Failed
                Pass::Reconcile(mut stage) => {
                    match self.reconcile(session, names, pulls, tick, &mut stage, paused) {
                        Ok(true) => {}
                        Ok(false) => break,
                        Err(error) => {
                            self.pass = Pass::Reconcile(stage);
                            return Err(error);
                        }
                    }
                }
                Pass::Advance(work) => {
                    let mut work = if let Some(work) = work {
                        work
                    } else if paused {
                        self.advanced(session, names)?;
                        continue;
                    } else if let Some(work) = self.take(session, names, pulls, tick)? {
                        work
                    } else {
                        self.advanced(session, names)?;
                        continue;
                    };
                    match self.work(session, names, &mut work) {
                        Ok(true) => self.pass = Pass::Advance(Some(work)),
                        Ok(false) => self.advanced(session, names)?,
                        Err(error) => {
                            self.pass = Pass::Advance(Some(work));
                            return Err(error);
                        }
                    }
                }
            }
        }
        tick.refusals(self.reported(pulls));
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn advanced(&mut self, session: &mut Session, names: &mut dyn Namer) -> RemoteResult<()> {
        if self.reopening || self.settles(session) {
            self.owed = true;
        } else {
            self.watched(session, names)?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn reconcile(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
        stage: &mut Stage,
        paused: bool,
    ) -> RemoteResult<bool> {
        match stage {
            Stage::Begin => {
                self.begun = true;
                if self.pages.is_empty() && pulls.scope.is_empty() {
                    self.settle(names, pulls);
                    return Ok(true);
                }
                self.opens_all(session, names)?;
            }
            Stage::Open(opening) => {
                let opened = self.open_step(session, names, pulls, opening)?;
                if !opened || paused {
                    self.pass = Pass::Reconcile(Stage::Open(std::mem::take(opening)));
                    return Ok(!opened);
                }
                let work = self.take(session, names, pulls, tick)?;
                let looping = work.is_none();
                *stage = Stage::Take(work.unwrap_or_default());
                if looping {
                    self.looped(session, names, pulls)?;
                } else {
                    self.pass = Pass::Reconcile(std::mem::replace(stage, Stage::Begin));
                }
            }
            Stage::Take(work) => {
                if self.work(session, names, work)? {
                    self.pass = Pass::Reconcile(Stage::Take(std::mem::take(work)));
                } else {
                    self.looped(session, names, pulls)?;
                }
            }
        }
        Ok(true)
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn looped(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
    ) -> RemoteResult<()> {
        if !self.reopening && !self.settles(session) {
            // docs/spec/sync/remote.yaml, Watched
            self.watched(session, names)?;
            self.settle(names, pulls);
            return Ok(());
        }
        self.opens_all(session, names)?;
        self.reopening = false;
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn opens_all(&mut self, session: &mut Session, names: &mut dyn Namer) -> RemoteResult<()> {
        self.watched(session, names)?;
        let ready = std::mem::take(&mut self.opening).into_iter().collect();
        self.pass = Pass::Reconcile(Stage::Open(Opener { ready }));
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn open_step(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        opening: &mut Opener,
    ) -> RemoteResult<bool> {
        let mut sent = false;
        while let Some(key) = opening.ready.pop_front() {
            if self.front.holds(&key) {
                self.opening.insert(key);
                continue;
            }
            let Some(subscription) = self.openable(pulls, &key) else {
                continue;
            };
            match self.start(&subscription) {
                Start::Lone { wants, .. } => {
                    self.ledger.wait(&key, wants);
                    session.need()?;
                }
                Start::Orphan => {
                    if let Err(error) = self.abandoned(session, pulls, &key) {
                        opening.ready.push_front(key);
                        return Err(error);
                    }
                }
                start => {
                    self.started(session, names, (&key, &subscription), start, true)?;
                    sent = true;
                }
            }
        }
        if sent || !session.open() {
            return Ok(!sent);
        }
        Ok(!self.later(session, names, pulls, true)?)
    }

    /// docs/spec/sync/remote.yaml, Later
    fn settles(&self, session: &Session) -> bool {
        session.open() && self.ledger.settles()
    }

    /// docs/spec/sync/remote.yaml, Later
    fn later(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        own: bool,
    ) -> RemoteResult<bool> {
        self.reckon(session);
        self.ledger.begin();
        let mut sent = false;
        for key in self.ledger.alone() {
            if let Some(subscription) = self.openable(pulls, &key) {
                let start = self.start(&subscription);
                self.started(session, names, (&key, &subscription), start, own)?;
                sent = true;
            }
        }
        while let Some(key) = self.ledger.spent() {
            self.abandoned(session, pulls, &key)?;
            self.ledger.refuse(&key);
        }
        Ok(sent)
    }

    fn front(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
    ) -> RemoteResult<()> {
        if !self.front.waits() || !self.begun {
            return Ok(());
        }
        while let Some(key) = self.front.next() {
            let Some(subscription) = self.openable(pulls, &key) else {
                continue;
            };
            let start = match self.start(&subscription) {
                Start::Orphan => continue,
                Start::Lone { wants, .. } => {
                    self.ledger.wait(&key, wants);
                    session.need()?;
                    continue;
                }
                start => start,
            };
            self.started(session, names, (&key, &subscription), start, false)?;
        }
        if self.settles(session) {
            self.later(session, names, pulls, false)?;
        }
        Ok(())
    }

    fn started(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        (key, subscription): (&Key, &Arc<RemoteSubscription>),
        start: Start,
        own: bool,
    ) -> RemoteResult<()> {
        let opened = self.begin(names, key, subscription, start);
        self.send(session, opened, own)
    }

    fn send(
        &mut self,
        session: &mut Session,
        (held, open, pin): Opened,
        own: bool,
    ) -> RemoteResult<()> {
        self.pins.insert(held.scope.clone(), pin);
        self.asked.insert(held.scope.clone());
        self.owning += usize::from(own);
        self.fronts += 1;
        self.ask(
            session,
            &open,
            Then::Open {
                open: Box::new(held),
                own,
            },
            Some(self.fronts),
        )
    }

    /// docs/spec/sync/remote.yaml, Positioned; docs/spec/sync/pages.yaml, Lent
    fn begin(
        &mut self,
        names: &mut dyn Namer,
        key: &Key,
        subscription: &Arc<RemoteSubscription>,
        start: Start,
    ) -> Opened {
        let pin = Self::pin(subscription);
        let own_args = match start {
            Start::First | Start::Orphan => None,
            Start::After { args, .. } | Start::Lone { args, .. } => Some(args),
        };
        let held = HeldPage {
            query: Arc::clone(subscription),
            own_args: own_args.map(Box::new),
            scope: key.clone(),
            position: Box::default(),
            end: None,
            bounds: Box::default(),
            loan: None,
            prints: Prints::default(),
            part: None,
            owed: false,
            again: None,
            handed: None,
            stage: Staged::Asked,
            landed: false,
            pace: Pace::Current,
            switch: Switch::Owed,
            currency: Currency::Unread,
            seam: None,
            journal: None,
            waits: Waits::default(),
        };
        let mut held = held;
        self.ledger.send(key, held.sent());
        let spent = self
            .standings
            .get_mut(key)
            .map(|standing| std::mem::take(&mut standing.loan));
        if spent != Some(Loan::Spent)
            && let Some(lender) = self.lender(subscription)
            && let Some(lent) = self.pages.get(&lender)
        {
            held.prints = lent.prints.lent(names);
            held.loan = Some(lender);
        }
        let open = Open {
            function: held.function().to_owned(),
            args: held.args().to_owned(),
            scoped: Vec::new(),
            known: held.printed(names),
            named: self.seats.named(
                held.prints
                    .members(names)
                    .map(|(table, row)| (&**table, &**row)),
            ),
        };
        (held, open, pin)
    }

    /// docs/spec/sync/pages.yaml, Lent
    fn lender(&self, subscription: &RemoteSubscription) -> Option<Arc<str>> {
        let end = subscription.end.as_deref()?.get("boundary")?;
        let list = List::of(&subscription.pull_fn, &subscription.pull_args);
        let asked = |page_id: &Arc<str>| {
            #[cfg(feature = "counters")]
            crate::LENDERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Some((Arc::clone(page_id), self.pages.get(page_id)?))
        };
        let at = |place: Place| {
            Self::marked(&self.ends, place.clone()).chain(Self::marked(&self.splits, place))
        };
        let mut lenders = Vec::new();
        let row = match (end.get("rowId"), end.get("cursor")) {
            (Some(Value::String(row)), _) => row.clone(),
            (None, Some(Value::String(sealed))) => {
                lenders.extend(at((list, Endpoint::End(sealed.clone()))).filter_map(asked));
                lenders
                    .iter()
                    .flat_map(|(_, page)| page.bounds.iter().chain(page.end.as_deref()))
                    .find(|cursor| cursor.cursor == *sealed)?
                    .last
                    .clone()?
            }
            _ => return None,
        };
        lenders.extend(at((list, Endpoint::Last(row))).filter_map(asked));
        lenders
            .into_iter()
            .min_by(|(key, page), (other, page_other)| {
                (page.prints.len(), key).cmp(&(page_other.prints.len(), other))
            })
            .map(|(key, _)| key)
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn take(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Option<Work>> {
        // docs/spec/sync/pages.yaml, Untaken
        if pulls.writes.holds(PAGE_KEY) {
            return Ok(None);
        }
        self.sweep(session, pulls, tick)?;
        self.changed(session);
        self.stands_again(session);
        // docs/spec/storage/durability.md, Cached
        self.tail_answers(session, names, pulls, tick)?;
        let ((watched, results), fault) = self.watch_answers(session, names);
        let answered = !watched.is_empty();
        if answered {
            if let Err(error) = self.apply(session, names, pulls, watched, true, tick) {
                for (page_id, ..) in results {
                    self.unseen(&page_id);
                }
                return Err(error);
            }
            self.took(results);
        }
        self.land_held(session, names, tick)?;
        if let Some(fault) = fault {
            return Err(fault);
        }
        if answered {
            return Ok(None);
        }
        self.behind &= !self.reaches(session);
        let mut rerun = None;
        while let Some(page_id) = (rerun.is_none() && !self.behind)
            .then(|| self.backlog.pop_front())
            .flatten()
        {
            if self.pages.contains_key(&page_id) && !self.sleeps(&page_id) {
                rerun = Some(page_id);
                break;
            }
        }
        Ok(Some(Work { rerun }))
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn work(
        &mut self,
        session: &mut Session,
        names: &dyn Namer,
        work: &mut Work,
    ) -> RemoteResult<bool> {
        let Some(page_id) = work.rerun.clone() else {
            return Ok(false);
        };
        let Some(held) = self.pages.get(&page_id) else {
            return Err(RemoteError::protocol("a re-run page names no query"));
        };
        let (function, args, prints, known) = (
            held.function().to_owned(),
            held.args().clone(),
            held.prints.spell(names)?,
            held.printed(names),
        );
        let texts = self.seats.named(
            held.prints
                .members(names)
                .map(|(table, row)| (&**table, &**row)),
        );
        let scoped = Self::projected(session, &prints)?;
        let request = Open {
            function,
            args,
            scoped,
            known,
            named: texts,
        };
        let known = request.known.clone();
        self.request(session, &request, Then::Rerun { page_id, known })?;
        work.rerun = None;
        Ok(true)
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn request(&mut self, session: &mut Session, request: &Open, then: Then) -> RemoteResult<()> {
        self.ask(session, request, then, None)
    }

    fn ask(
        &mut self,
        session: &mut Session,
        request: &Open,
        then: Then,
        front: Option<u64>,
    ) -> RemoteResult<()> {
        let (path, args) = request.read()?;
        let waiter = Self::waiter(front);
        session.said()?;
        let path = path.into_udf_path();
        let args = SyncClient::serialize(args);
        // docs/spec/queries/pagination.yaml, Journal
        let subscriber = match &then {
            Then::Open { open, .. } => {
                let journal = session.ops.journal(&open.scope).map(str::to_owned);
                let subscriber = session.read_args(waiter, path, args, journal)?;
                self.opened.insert(
                    subscriber.query(),
                    (open.function().to_owned(), open.result_key().to_owned()),
                );
                subscriber
            }
            Then::Rerun { page_id, .. } => {
                let journal = self
                    .pages
                    .get(page_id)
                    .and_then(|page| session.ops.journal(&page.scope))
                    .map(str::to_owned);
                let subscriber = match journal {
                    None => session.query_args(waiter, path, args)?,
                    journal => session.read_args(waiter, path, args, journal)?,
                };
                self.rereads.insert(subscriber.query(), Arc::clone(page_id));
                subscriber
            }
        };
        let subscriber = Some(subscriber);
        let named = request.named.clone();
        self.slot(
            front,
            Ask {
                then,
                subscriber,
                named,
                subscription: crate::Subscribed::open(),
            },
        );
        Ok(())
    }

    const fn waiter(front: Option<u64>) -> Waiter {
        match front {
            Some(open) => Waiter::Open { open },
            None => Waiter::Page,
        }
    }

    fn unslot(&mut self, front: Option<u64>) -> Option<Ask> {
        match front {
            Some(open) => self.ahead.remove(&open),
            None => self.asking.take(),
        }
    }

    fn slot(&mut self, front: Option<u64>, asking: Ask) {
        match front {
            Some(open) => {
                self.ahead.insert(open, asking);
            }
            None => self.asking = Some(asking),
        }
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn opens(&self, key: &Key) -> bool {
        self.asked.contains(key)
    }

    pub(crate) fn asks_open(&self, open: u64) -> bool {
        self.ahead.contains_key(&open)
    }

    pub(crate) fn answered(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        result: &FunctionResult,
        front: Option<u64>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let Some(ask) = self.unslot(front) else {
            session.ops.stale = session.ops.stale.saturating_add(1);
            return Ok(());
        };
        let read = match result {
            FunctionResult::Value(value) => {
                let asked = (ask.named.as_deref(), ask.subscription);
                match self.prepare(session, &ask.then, asked, value.shared()) {
                    Ok(read) => Some(read),
                    Err(error) => {
                        self.slot(front, ask);
                        return Err(error);
                    }
                }
            }
            _ => None,
        };
        let Ask {
            then,
            subscriber,
            named,
            subscription,
        } = ask;
        self.unask(&then);
        let subscriber = subscriber.filter(|_| matches!(then, Then::Open { .. }));
        let Some(read) = read else {
            let standing = subscriber.map(|subscriber| {
                let stamp = session.base.latest_results().stamp(&subscriber);
                (subscriber, stamp.unwrap_or_default())
            });
            return self.read_refused(session, names, pulls, result, (then, standing, named), tick);
        };
        let taken = self.read(session, names, pulls, (then, read), subscriber, tick);
        if let Some(subscriber) = subscriber {
            self.stand(session, subscriber, (named.as_ref(), subscription));
        }
        taken
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn unask(&mut self, then: &Then) {
        let mut interactive = false;
        if let Then::Open { open, own } = then {
            self.asked.remove(&open.scope);
            self.owning -= usize::from(*own);
            interactive = !*own;
        }
        if interactive || !self.repinning.is_empty() {
            self.owed = true;
        }
    }

    /// docs/spec/sync/pages.yaml, Watch; docs/spec/fields/feeds.yaml, Tail
    fn stand(
        &mut self,
        session: &mut Session,
        subscriber: SubscriberId,
        (named, subscription): (Option<&Arc<Named>>, crate::Subscribed),
    ) {
        let stamp = session.base.latest_results().stamp(&subscriber);
        for page_id in std::mem::take(&mut self.standing) {
            let page_id = self.page_key(&page_id);
            let (Some(stamp), Some(page)) = (stamp, self.pages.get(&page_id)) else {
                continue;
            };
            if !matches!(page.waits.watch, Watch::Owed)
                || !matches!(page.seam, Some(Value::Object(_)))
            {
                continue;
            }
            let Some(subscriber_id) = session.base.share(subscriber) else {
                continue;
            };
            let watch = Box::new(PageWatch {
                subscriber_id,
                span: PageWatch::span(page),
                taken: NonZeroU64::new(stamp),
                printed: None,
                first: First::Taken,
                named: named.cloned(),
                subscription,
                look: Look::Taken,
                restated: false,
            });
            self.watching
                .insert((subscriber_id.query(), Arc::clone(&page_id)));
            self.opened_watch(&page_id, watch, false);
            self.applied(&page_id);
        }
        session.base.unsubscribe(subscriber);
    }

    /// docs/spec/sync/replication.yaml, Answers; docs/spec/sync/pages.yaml, Subscribed
    pub(crate) fn read_failed(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        result: &FunctionResult,
        (front, standing): (Option<u64>, (SubscriberId, u64)),
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let Some(Ask { then, named, .. }) = self.unslot(front) else {
            session.ops.stale = session.ops.stale.saturating_add(1);
            self.unstand(session, Some(standing));
            return Ok(());
        };
        self.unask(&then);
        let refused = (then, Some(standing), named);
        self.read_refused(session, names, pulls, result, refused, tick)
    }

    fn read_refused(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        result: &FunctionResult,
        (then, standing, texts): (Then, Option<(SubscriberId, u64)>, Option<Arc<Named>>),
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let scope = match &then {
            Then::Rerun { page_id, .. } => self.pages.get(page_id).map(|page| &page.scope),
            Then::Open { open, .. } => Some(&open.scope),
        };
        let (refused, code, refusal, data) = self.woken.read_failure(scope, result)?;
        match then {
            Then::Rerun { page_id, known } => {
                self.unstand(session, standing);
                let answer = PageAnswer::Refused {
                    page_id: page_id.to_string(),
                    refused,
                    code,
                    refusal,
                    data,
                    seam: None,
                };
                return self.rerun(
                    session,
                    names,
                    pulls,
                    (
                        &page_id,
                        &known,
                        Read {
                            answers: vec![answer],
                        },
                    ),
                    tick,
                );
            }
            // docs/spec/sync/remote.yaml, Strayed
            Then::Open { open, .. } if self.astray.remove(&open.scope) => {
                self.unstand(session, standing);
                let scope = open.scope.clone();
                open.release(names);
                self.reopen(scope);
            }
            Then::Open { open, .. } => {
                // docs/spec/sync/reset.md, Unanswered
                if code.as_deref() != Some("EMBEDDED_PROTOCOL_MISMATCH") {
                    session.ops.journaled(&open.scope, None);
                }
                let why = Refused::answered(&refused, (code, refusal, data), session.results_ts);
                self.withhold(open.scope.clone(), why.clone());
                self.said.insert(open.scope.clone(), why);
                if let Some((subscriber, stamp)) = standing {
                    self.failing.insert(
                        open.scope.clone(),
                        Lapse {
                            subscriber,
                            stamp,
                            held: *open,
                            named: texts,
                        },
                    );
                }
            }
        }
        Ok(())
    }

    fn unstand(&mut self, session: &mut Session, standing: Option<(SubscriberId, u64)>) {
        if let Some((subscriber, _)) = standing {
            self.released(subscriber.query());
            session.base.unsubscribe(subscriber);
        }
    }

    /// docs/spec/sync/pages.yaml, Subscribed
    fn recover(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        if self.failing.is_empty() {
            return Ok(());
        }
        let reaches = self.reaches(session);
        let scopes = self.failing.keys().cloned().collect::<Vec<_>>();
        for scope in scopes {
            if !self.standings.contains_key(&scope) {
                let dropped = self.failing.remove(&scope);
                self.unstand(session, dropped.map(|failing| (failing.subscriber, 0)));
                continue;
            }
            let Some(failing) = self.failing.get_mut(&scope) else {
                continue;
            };
            let results = session.base.latest_results();
            let Some(stamp) = results
                .stamp(&failing.subscriber)
                .filter(|stamp| *stamp != failing.stamp)
            else {
                continue;
            };
            match results.get(&failing.subscriber) {
                Some(FunctionResult::Value(_)) if !reaches => {}
                Some(FunctionResult::Value(_)) => {
                    let Some(Lapse {
                        subscriber,
                        held,
                        named,
                        ..
                    }) = self.failing.remove(&scope)
                    else {
                        continue;
                    };
                    let subscription = crate::Subscribed::open();
                    self.mark(&scope, Mark::Withheld, false);
                    self.released(subscriber.query());
                    self.owed = true;
                    if let Some(FunctionResult::Value(value)) = session.base.lift(subscriber) {
                        let then = Then::Open {
                            open: Box::new(held),
                            own: false,
                        };
                        let asked = (named.as_deref(), subscription);
                        let read = self.prepare(session, &then, asked, value.shared())?;
                        self.read(session, names, pulls, (then, read), Some(subscriber), tick)?;
                    }
                    self.stand(session, subscriber, (named.as_ref(), subscription));
                }
                Some(result) => {
                    let (refused, code, refusal, data) =
                        self.woken.read_failure(Some(&scope), result)?;
                    failing.stamp = stamp;
                    let why =
                        Refused::answered(&refused, (code, refusal, data), session.results_ts);
                    self.report_refused(scope, why);
                }
                None => {}
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Stateless
    fn prepare(
        &self,
        session: &mut Session,
        then: &Then,
        (named, subscription): (Option<&Named>, crate::Subscribed),
        read: &::value::Shared,
    ) -> RemoteResult<Read> {
        let (page_id, seam) = match then {
            Then::Rerun { .. } if !self.reaches(session) => return Ok(Read::default()),
            Then::Rerun { page_id, .. } => {
                let Some(held) = self.pages.get(&**page_id) else {
                    return Ok(Read::default());
                };
                (page_id.to_string(), held.opened())
            }
            Then::Open { open, .. } => (
                value::Hex::encode(&session.entropy.read()[..16]),
                open.opened(),
            ),
        };
        let answer = PageAnswer::decode(read, page_id, seam)?
            .at(session.results_ts)
            .under(named)
            .subscribed(subscription);
        Ok(Read {
            answers: vec![answer],
        })
    }

    fn read(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        (then, read): (Then, Read),
        subscriber: Option<SubscriberId>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        match then {
            Then::Open { open, .. } => {
                let owned = self.opened(names, *open, (read.answers, session.results_ts));
                // docs/spec/queries/pagination.yaml, Journal
                for (answer, held) in &owned {
                    if matches!(answer, PageAnswer::Rows { .. }) {
                        Self::journaled(session, held, subscriber);
                    }
                }
                self.standing = owned
                    .iter()
                    .map(|(answer, _)| Arc::from(answer.page_id()))
                    .collect();
                self.apply(session, names, pulls, owned, true, tick)
            }
            // docs/spec/queries/watches.yaml, Behind
            Then::Rerun { page_id, .. } if !self.reaches(session) => {
                self.behind = true;
                if self
                    .pages
                    .get(&page_id)
                    .is_some_and(|page| !page.stage.answered())
                {
                    self.backlog.push_front(page_id);
                } else {
                    self.backlog.push_back(page_id);
                }
                Ok(())
            }
            Then::Rerun { page_id, known } => {
                self.ledger.moved(&page_id);
                self.rerun(session, names, pulls, (&page_id, &known, read), tick)
            }
        }
    }

    fn opened(
        &mut self,
        names: &mut dyn Namer,
        mut held: HeldPage,
        (answers, at): (Vec<PageAnswer>, Option<Timestamp>),
    ) -> Vec<(PageAnswer, HeldPage)> {
        // docs/spec/sync/pages.yaml, Lent
        let lent = std::mem::take(&mut held.prints);
        // docs/spec/sync/remote.yaml, Strayed
        if self.astray.remove(&held.scope) {
            lent.release(names);
            self.reopen(held.scope);
            return Vec::new();
        }
        if let Some(PageAnswer::Withheld {
            refused,
            code,
            refusal,
        }) = answers.first()
        {
            lent.release(names);
            let why = Refused::answered(refused, (Some(code.clone()), refusal.clone(), None), at);
            self.withhold(held.scope, why);
            return Vec::new();
        }
        if !self.standings.contains_key(&held.scope) {
            lent.release(names);
            return Vec::new();
        }
        let mut owned = Vec::with_capacity(answers.len());
        for (index, answer) in answers.into_iter().enumerate() {
            let position = if index == 0 {
                Box::default()
            } else {
                self.piece(&held.scope, "", index).into_boxed_str()
            };
            owned.push((
                answer,
                HeldPage {
                    position,
                    prints: lent.fork(names),
                    loan: held.loan.clone(),
                    ..held.asked()
                },
            ));
        }
        lent.release(names);
        owned
    }

    /// docs/spec/sync/remote.yaml, Positioned
    fn rerun(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        (page_id, known, Read { answers }): (&str, &[u8], Read),
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        // docs/spec/sync/pages.yaml, Known
        self.reload(session, names, page_id)?;
        if let Some(page) = self.pages.get(page_id)
            && answers.iter().any(
                |answer| matches!(answer, PageAnswer::Rows { page: rows, .. } if page.rewrote(names, rows, known)),
            )
        {
            self.backlog.push_back(self.page_key(page_id));
            return Ok(());
        }
        let mut held = self.pages.get(page_id).map(|page| page.asked());
        if let Some(page) = &mut held
            && let Some(entry) = pulls.scope.get(&page.scope)
        {
            page.rekey(entry);
        }
        let parent = held
            .as_ref()
            .map_or_else(String::new, |page| String::from(&*page.position));
        let mut pieces = 0;
        let mut owned = Vec::with_capacity(answers.len());
        let mut answers = answers.into_iter().peekable();
        while let Some(answer) = answers.next() {
            if answer.page_id() != page_id
                && let Some(page) = &mut held
            {
                pieces += 1;
                page.position = self.piece(&page.scope, &parent, pieces).into_boxed_str();
            }
            let more = answers.peek().is_some_and(|next| next.page_id() != page_id);
            let Some(mut page) = (if more {
                held.as_ref().map(HeldPage::asked)
            } else {
                held.take()
            }) else {
                return Ok(());
            };
            // docs/spec/sync/pages.yaml, Held
            if answer.page_id() != page_id && !self.standings.contains_key(&page.scope) {
                continue;
            }
            if answer.page_id() != page_id && self.lingers(page_id) {
                page.waits.home = Home::Lingers(Check::Unread);
            }
            owned.push((answer, page));
        }
        self.apply(session, names, pulls, owned, false, tick)?;
        self.covered(session, page_id);
        Ok(())
    }

    /// docs/spec/sync/driver.yaml, Heard; docs/spec/sync/pages.yaml, Known
    fn covered(&mut self, session: &Session, page_id: &str) {
        let page_id = self.page_key(page_id);
        if self
            .watch_of(&page_id)
            .is_some_and(|watch| watch.look == Look::Unseen)
            || !self.reaches(session)
        {
            return;
        }
        let Some(subscriber) = self.watch_of(&page_id).map(|watch| watch.subscriber_id) else {
            return;
        };
        let results = session.base.latest_results();
        if let Some(latest) = results.stamp(&subscriber).filter(|at| *at <= self.seen) {
            self.took(vec![(page_id, subscriber, Some(latest))]);
        }
    }

    /// docs/spec/sync/remote.yaml, Refusals
    pub(crate) fn landings(&mut self, scope: &Scope) -> Vec<String> {
        let mut deferred = BTreeSet::new();
        let mut ready = Vec::new();
        for key in std::mem::take(&mut self.stood) {
            let Some(standing) = self.standings.get(&key) else {
                continue;
            };
            if !standing.landed {
                continue;
            }
            if standing.back.is_none() && (!standing.whole || !self.pieces_settled(&key)) {
                deferred.insert(key);
                continue;
            }
            if let Some(entry) = scope.get(&key) {
                ready.push(entry.result_cache_key.to_string());
            }
        }
        self.stood = deferred;
        ready
    }

    /// docs/spec/sync/remote.yaml, Refusals
    fn reported(&mut self, pulls: &PullLane) -> Vec<QueryRefusal> {
        std::mem::take(&mut self.refusals)
            .into_iter()
            .filter_map(|(key, why)| {
                let result_cache_key = pulls.scope.get(&key)?.result_cache_key.to_string();
                Some(match why {
                    None => QueryRefusal {
                        result_cache_key,
                        message: None,
                        code: None,
                        refusal: None,
                        data: None,
                        at: None,
                    },
                    Some(Refused {
                        message,
                        code,
                        refusal,
                        data,
                        at,
                    }) => QueryRefusal {
                        result_cache_key,
                        message: Some(message),
                        code,
                        refusal,
                        data,
                        at: at.map(i64::from),
                    },
                })
            })
            .collect()
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn repin(&mut self, session: &mut Session, names: &mut dyn Namer, pulls: &PullLane) {
        let mut opening = Vec::new();
        for key in std::mem::take(&mut self.repinning) {
            let Some(subscription) = pulls.scope.get(&key) else {
                continue;
            };
            if self.entry_pages(&key).next().is_none() {
                // docs/spec/queries/pagination.yaml, Repin
                if self.opens(&key) {
                    opening.push(key);
                }
                continue;
            }
            let wanted = Self::pin(subscription);
            let end = subscription.end.as_deref();
            let held = match self.pins.get(&key) {
                Some(pin) => *pin == wanted || (end.is_some() && self.ends_at(&key, end)),
                None => match end {
                    Some(_) => self.ends_at(&key, end),
                    // docs/spec/queries/pagination.yaml, Journal
                    None => self.done(&key) || session.ops.journal(&key).is_some(),
                },
            };
            if held {
                self.pins.insert(key, wanted);
                continue;
            }
            self.unhold(session, names, &key);
        }
        self.repinning.extend(opening);
    }

    /// docs/spec/sync/remote.yaml, Opened, Strayed
    fn unhold(&mut self, session: &mut Session, names: &mut dyn Namer, key: &Key) {
        self.unreread(key);
        session.ops.journaled(key, None);
        let pages = self
            .entry_pages(key)
            .map(|(_, page_id)| Arc::clone(page_id))
            .collect::<Vec<_>>();
        for page_id in pages {
            if let Some(page) = self.forget(&page_id) {
                page.release(names);
            }
            self.superseding.push(Self::key(&page_id));
            self.superseded.push(Self::key(&page_id));
        }
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn pin(subscription: &RemoteSubscription) -> Pin {
        subscription.pin().map(Box::new)
    }

    /// docs/spec/queries/pagination.yaml, Journal
    fn done(&self, key: &Key) -> bool {
        self.entry_pages(key)
            .filter_map(|(_, page_id)| self.pages.get(&**page_id))
            .last()
            .is_none_or(|last| last.end().is_none())
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn ends_at(&self, key: &Key, pin: Option<&Value>) -> bool {
        let Some(pin) = pin else {
            return true;
        };
        let Some(last) = self
            .entry_pages(key)
            .filter_map(|(_, page_id)| self.pages.get(&**page_id))
            .last()
        else {
            return false;
        };
        let boundary = pin.get("boundary");
        let sealed = boundary
            .and_then(|boundary| boundary.get("cursor"))
            .and_then(Value::as_str);
        let row = boundary
            .and_then(|boundary| boundary.get("rowId"))
            .and_then(Value::as_str);
        match (last.end(), sealed, row) {
            (None, None, None) => last.stage.answered(),
            (Some((cursor, _)), Some(pinned), _) => cursor == pinned,
            (Some((_, Some(row))), None, Some(pinned)) => row == pinned,
            _ => false,
        }
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn watched(&mut self, session: &mut Session, names: &mut dyn Namer) -> RemoteResult<bool> {
        let mut changed = !self.retails.is_empty();
        self.retailed(session, names)?;
        let mut ended = self
            .index
            .of(Due::Close)
            .filter(|page_id| !self.owes_watch(page_id))
            .chain(self.closing.keys())
            .map(Arc::clone)
            .collect::<Vec<_>>();
        ended.sort_unstable();
        for page_id in ended {
            changed |= self.unwatch(session, &page_id).is_some();
            self.turn(&page_id, &mut |waits| waits.reprinted = None);
        }
        if !self.index.any(Due::Owed) {
            if changed {
                session.need()?;
            }
            return Ok(changed);
        }
        while let Some(page_id) = self.index.first(Due::Owed) {
            let scoped = self.projecting(session, names, &page_id)?;
            let mut replaced = None;
            if matches!(
                self.waits(&page_id).map(|waits| &waits.watch),
                Some(Watch::Renew(_))
            ) {
                replaced = self.unwatch(session, &page_id);
            } else {
                self.turn(&page_id, &mut |waits| waits.reprinted = None);
            }
            self.watch(
                session,
                names,
                (page_id, scoped),
                (replaced.is_some(), None),
                replaced,
                false,
            )?;
        }
        session.need()?;
        Ok(true)
    }

    fn membership(
        &self,
        names: &dyn Namer,
        (page_id, printed): (&str, bool),
        (held, part): (&HeldPage, Option<&pull::PullResult>),
        page: &mut pull::PullPage,
    ) -> RemoteResult<storage::Membership> {
        #[cfg(feature = "counters")]
        let _unchanged = storage::Phase::enter("rows: unchanged");
        match self.pages.get(page_id).filter(|_| printed) {
            Some(before) => before.unchanged(
                names,
                &held.prints,
                page,
                part.map_or_default(|part| part.items),
            ),
            None => Ok(storage::Membership::Whole(held.prints.spell(names)?)),
        }
    }

    fn taken(
        &mut self,
        session: &mut Session,
        held: &HeldPage,
        page_id: &str,
        page: &pull::PullPage,
    ) {
        if let Some(watch) = self.watch_of(page_id) {
            Self::journaled(session, held, Some(watch.subscriber_id));
        }
        self.roomed.extend(page.changes.iter().filter_map(|change| {
            let units = change.units.clone()?;
            Some((
                change.row.table.to_string(),
                change.row.id.to_string(),
                units.into(),
            ))
        }));
    }

    /// docs/spec/fields/feeds.yaml, Tail
    fn retailed(&mut self, session: &mut Session, names: &dyn Namer) -> RemoteResult<()> {
        while let Some(page_id) = self.retails.first().cloned() {
            match self.pages.get(&page_id) {
                Some(page) if !self.sleeps(&page_id) => {
                    self.tails
                        .tail(session, &page_id, &page.prints.spell(names)?)?;
                }
                _ => self.tails.close(session, &page_id),
            }
            self.retails.remove(&page_id);
        }
        Ok(())
    }

    /// docs/spec/fields/feeds.yaml, Tail, Walked, Unrevoked
    fn tail_answers(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        self.tails.answer(session, tick)?;
        while let Some(refused) = self.tails.refused.front() {
            let (cap, up_to) = &refused.grant;
            let unprinted = session.store.step(Partition, |store| {
                Ok(store
                    .fields()
                    .ungrant(&refused.place, Some((cap, *up_to)))?)
            })?;
            let Some(refused) = self.tails.refused.pop_front() else {
                break;
            };
            tick.notice(RemoteMutationCause::new(
                Some("EMBEDDED_INVALID_ARGUMENT"),
                refused.refusal,
            ));
            self.unprint(names, &unprinted);
            self.retails.extend(self.tails.naming(&refused.place));
            self.ungranted.insert(refused.place, refused.grant);
        }
        while let Some((page_id, tails)) = self.tails.landed.pop_front() {
            let (tails, again) = self.tails.taken(&page_id, tails);
            if tails.is_empty() {
                continue;
            }
            let key = format!("{TAIL_KEY}{page_id}");
            let (mut write, _) = PullLane::prepare_page(
                session,
                Self::empty(None),
                &key,
                storage::Membership::Whole(Arc::from([])),
            )?;
            write.kept = true;
            write.tails = tails;
            self.queue(
                names,
                pulls,
                PendingRemoteWrite {
                    subscription: key,
                    write: RemoteWrite::Tail {
                        page_id,
                        write: Box::new(write),
                        again,
                    },
                },
            );
        }
        Ok(())
    }

    /// docs/spec/fields/feeds.yaml, Walked
    pub(crate) fn tail_landed(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        page_id: Arc<str>,
        again: &BTreeSet<String>,
    ) -> RemoteResult<()> {
        if !again.is_empty() {
            self.tails.close(session, &page_id);
            self.retails.insert(page_id);
        }
        self.retailed(session, names)
    }

    #[cfg(feature = "counters")]
    pub(crate) fn stall(&self, session: &Session) -> String {
        self.pages
            .iter()
            .map(|(page, held)| {
                let watch = held.waits.watch.held();
                format!(
                    concat!(
                        "{} fresh={} live={} part={} dormant={} subscribed={} watched={} ",
                        "answered={} names={} lingering={} unwatched={} ",
                        "unheld={} named={:?}"
                    ),
                    page,
                    held.stage.waits(),
                    held.waits.confirm.lives(),
                    held.part.as_deref().unwrap_or("-"),
                    self.sleeps(page),
                    self.subscribed.contains(&held.scope),
                    watch.is_some(),
                    watch.is_some_and(|watch| session
                        .base
                        .latest_results()
                        .stamp(&watch.subscriber_id)
                        .is_some()),
                    watch.is_some_and(|watch| watch.spans(held)),
                    self.lingers(page),
                    held.waits.watch.owes(),
                    matches!(held.waits.watch, Watch::Renew(_) | Watch::Close(_)),
                    self.tails.named(page),
                )
            })
            .chain(std::iter::once(format!("tails: {}", self.tails.seen())))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// docs/spec/sync/pages.yaml, Closed
    fn answering(&self, session: &Session, names: &dyn Namer, page_id: &str) -> RemoteResult<bool> {
        match self.pages.get(page_id) {
            Some(page) => {
                Ok(!Self::pending_fields(session, &page.prints.spell(names)?)?.is_empty())
            }
            None => Ok(false),
        }
    }

    fn pending_fields(
        session: &Session,
        prints: &[storage::RemotePrint],
    ) -> RemoteResult<BTreeSet<String>> {
        let rows = prints
            .iter()
            .map(|print| (&*print.table, &*print.id))
            .collect::<Vec<_>>();
        session.store.step(Partition, |store| {
            Ok(store
                .fields()
                .follows(&rows)?
                .into_iter()
                .filter(|field| field.pending)
                .map(|field| field.reference)
                .collect())
        })
    }

    /// docs/spec/fields/feeds.yaml, Tail; docs/spec/sync/pages.yaml, Closed
    pub(crate) fn followed(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        keys: &[String],
    ) -> RemoteResult<()> {
        let mut any = false;
        for key in keys {
            let Some(page_id) = Self::page_id(key).map(|id| self.page_key(id)) else {
                continue;
            };
            if !self.pages.contains_key(&page_id) {
                continue;
            }
            if self.sleeps(&page_id) {
                if self.unread_prints(&page_id) {
                    let prints = Self::stored_prints(session, &page_id)?;
                    if Self::pending_fields(session, &prints)?.is_empty() {
                        continue;
                    }
                    self.load(names, &page_id, &prints);
                } else if !self.answering(session, names, &page_id)? {
                    continue;
                }
                self.rouse_page(&page_id);
                self.turn(&page_id, &mut |waits| waits.watch.owe());
            }
            self.retails.insert(page_id);
            any = true;
        }
        if any {
            self.watched(session, names)?;
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Closed
    fn rouse_page(&mut self, page_id: &Arc<str>) {
        self.ledger.moved(page_id);
        self.linger(page_id);
    }

    /// docs/spec/sync/driver.yaml, Heard; docs/spec/sync/pages.yaml, Closed
    pub(crate) fn rouse_row(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        (table, row): (&str, &str),
    ) -> RemoteResult<u64> {
        let (unprinted, hosted, disclosers) = session.store.step(Partition, |store| {
            let fields = store.fields();
            Ok((
                fields.unprint(table, row)?,
                fields.hosted(table, row)?,
                fields.disclosers(table, row)?,
            ))
        })?;
        self.unprint(names, &unprinted);
        let mut asks = Vec::with_capacity(disclosers.len());
        for key in disclosers {
            let Some(page_id) = Self::page_id(&key).map(|id| self.page_key(id)) else {
                continue;
            };
            if !self.pages.contains_key(&page_id) {
                continue;
            }
            if self.sleeps(&page_id) {
                self.reload(session, names, &page_id)?;
                self.rouse_page(&page_id);
                self.retails.insert(Arc::clone(&page_id));
            }
            let again = Obligation::Named(page_id);
            self.ledger.end(&again);
            self.ledger.file(again, &List::default);
            asks.push((key, vec![(table.to_owned(), hosted.clone())]));
        }
        self.again(session, names, asks)?;
        self.reckon(session);
        Ok(self.ledger.newest())
    }

    /// docs/spec/sync/driver.yaml, Heard
    pub(crate) fn reckon(&mut self, session: &Session) {
        while let Some(page_id) = self.ledger.next() {
            let page = self.pages.get(&page_id).filter(|_| !self.sleeps(&page_id));
            let owes = page.is_some_and(|page| page.stage.waits() || self.due(session, &page_id));
            if !owes || self.heard(&page_id) {
                self.ledger.end(&Obligation::Named(Arc::clone(&page_id)));
            }
            let landing = Obligation::Page(page_id);
            if let Some(page) = page.filter(|_| owes) {
                self.ledger.file(landing, &|| page.list());
            } else {
                self.ledger.end(&landing);
            }
        }
    }

    /// docs/spec/sync/driver.yaml, Heard; docs/spec/sync/pages.yaml, Untaken
    pub(crate) fn newest(&self, session: &Session) -> Option<u64> {
        (self.seen == session.base.latest_results().latest()).then(|| self.ledger.newest())
    }

    /// docs/spec/sync/driver.yaml, Heard
    pub(crate) fn answered_by(&self, through: u64) -> bool {
        self.ledger.answered(through)
    }

    /// docs/spec/fields/log.yaml, Unshown
    pub(crate) fn heard_by(&self, through: u64) -> bool {
        self.ledger.heard(through)
    }

    /// docs/spec/fields/log.yaml, Unshown
    fn heard(&self, page_id: &str) -> bool {
        let page = self.pages.get(page_id);
        page.is_some_and(|page| !page.stage.waits())
            && !self.owes_watch(page_id)
            && (self.watch_of(page_id)).is_some_and(|watch| watch.taken.is_some())
    }

    /// docs/spec/sync/driver.yaml, Heard
    fn due(&self, session: &Session, page_id: &str) -> bool {
        self.waits(page_id).is_some_and(|waits| {
            waits.reset || waits.watch.owes() || matches!(waits.watch, Watch::Close(_))
        }) || self.backlog.holds(page_id)
            || self.asks(page_id)
            || self.watch_of(page_id).is_some_and(|watch| {
                let latest = session.base.latest_results().stamp(&watch.subscriber_id);
                latest.is_none() || latest.and_then(NonZeroU64::new) != watch.taken
            })
    }

    fn asks_again(&self, page_id: &str) -> bool {
        self.pages
            .get(page_id)
            .is_some_and(|page| page.again.is_some())
    }

    /// docs/spec/sync/pages.yaml, Closed
    fn unkept(
        &mut self,
        session: &Session,
        names: &dyn Namer,
        ready: &mut BTreeSet<Arc<str>>,
    ) -> RemoteResult<()> {
        let unsettled: Vec<_> = self.index.of(Due::Unsettled).map(Arc::clone).collect();
        for page_id in unsettled {
            let Some(page) = self.pages.get(&page_id) else {
                continue;
            };
            if page.again.is_some()
                || (matches!(page.seam, Some(Value::Object(_))) && page.waits.watch.owes())
            {
                continue;
            }
            let pending = Self::pending_fields(session, &page.prints.spell(names)?)?;
            if pending.is_empty() {
                ready.insert(page_id);
            } else {
                let mut pending = Some(pending);
                self.turn(&page_id, &mut |waits| {
                    if let Some(pending) = pending.take() {
                        waits.home = Home::Lingers(Check::Listed(pending));
                    }
                });
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Closed
    pub(crate) fn unlinger(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        behind: &mut super::held::Paged,
        moved: &[(String, String, String)],
    ) -> RemoteResult<()> {
        for page in self.tails.renamed() {
            if self.lingers(&page) {
                self.turn(&page, &mut |waits| {
                    waits.home = Home::Lingers(Check::Unread);
                });
            }
        }
        let asked = moved
            .iter()
            .filter(|place| self.tails.naming_place(place).is_some())
            .collect::<Vec<_>>();
        let mut ready = BTreeSet::new();
        if !asked.is_empty() {
            let pending = session.store.step(Partition, |store| {
                let fields = store.fields();
                let mut pending = Vec::with_capacity(asked.len());
                for place in &asked {
                    pending.push(fields.pending(place)?);
                }
                Ok(pending)
            })?;
            for (place, owes) in asked.into_iter().zip(pending) {
                let Some((reference, pages)) = self.tails.naming_place(place) else {
                    continue;
                };
                for page in pages {
                    let Some(Home::Lingers(Check::Listed(pending))) =
                        self.pages.get_mut(page).map(|page| &mut page.waits.home)
                    else {
                        continue;
                    };
                    if owes {
                        pending.insert(reference.to_owned());
                    } else {
                        pending.remove(reference);
                        if pending.is_empty() {
                            ready.insert(Arc::clone(page));
                        }
                    }
                }
            }
        }
        self.unkept(session, names, &mut ready)?;
        let mut slept = false;
        for page_id in ready {
            if self.waits(&page_id).is_none_or(|waits| match &waits.home {
                Home::Lingers(Check::Listed(pending)) => !pending.is_empty(),
                Home::Lingers(Check::Unread) => false,
                Home::Awake | Home::Dormant { .. } => true,
            }) {
                continue;
            }
            // docs/spec/sync/driver.yaml, Heard
            if self.asks_again(&page_id) {
                self.turn(&page_id, &mut |waits| {
                    waits.home = Home::Lingers(Check::Unread);
                });
                continue;
            }
            let disclosed = Self::disclosed(session, &page_id)?;
            self.sleep(names, behind, &page_id, disclosed);
            slept = true;
        }
        if slept {
            self.watched(session, names)?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Reread
    pub(crate) fn owed_field(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        place: &(String, String, String),
    ) -> RemoteResult<()> {
        let pages = self.tails.naming(place);
        if pages.is_empty() {
            return Ok(());
        }
        self.retails.extend(pages);
        self.watched(session, names)?;
        Ok(())
    }

    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) fn unpark(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
    ) -> RemoteResult<()> {
        let pages = self.tails.unpark();
        if pages.is_empty() {
            return Ok(());
        }
        for page_id in &pages {
            self.tails.close(session, page_id);
        }
        self.retails.extend(pages);
        self.watched(session, names)?;
        Ok(())
    }

    /// docs/spec/fields/feeds.yaml, Unrevoked, Durable
    pub(crate) fn reask(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
    ) -> RemoteResult<()> {
        if self.ungranted.is_empty() {
            return Ok(());
        }
        let rows = session.store.step(Partition, |store| {
            let fields = store.fields();
            let mut rows: BTreeMap<(String, String), i64> = BTreeMap::new();
            for ((table, row, field), grant) in &self.ungranted {
                if fields
                    .read_grant(table, row, field)?
                    .is_none_or(|held| held == *grant)
                {
                    rows.entry((table.clone(), row.clone()))
                        .and_modify(|oldest| *oldest = grant.1.min(*oldest))
                        .or_insert(grant.1);
                }
            }
            Ok(rows)
        })?;
        for (table, row) in rows.keys() {
            let unprinted = session
                .store
                .step(Partition, |store| Ok(store.fields().unprint(table, row)?))?;
            self.unprint(names, &unprinted);
        }
        let asks = session.store.step(Partition, |store| {
            let fields = store.fields();
            let mut asks: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
            for ((table, row), oldest) in &rows {
                let newest = fields
                    .disclosers(table, row)?
                    .into_iter()
                    .filter(|key| self.awake(key))
                    .filter_map(|key| {
                        let handed = self.pages.get(Self::page_id(&key)?)?.handed?;
                        Some((handed, key))
                    })
                    .max();
                if let Some((handed, key)) = newest
                    && handed > *oldest
                {
                    asks.entry(key)
                        .or_default()
                        .push((table.clone(), fields.hosted(table, row)?));
                }
            }
            Ok(asks)
        })?;
        self.ungranted.clear();
        self.again(session, names, asks.into_iter().collect())
    }

    /// docs/spec/fields/log.yaml, Reread
    pub(crate) fn again(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        asks: Vec<(String, Vec<(String, String)>)>,
    ) -> RemoteResult<()> {
        let mut asked = false;
        for (key, rows) in asks {
            let page_id = Self::page_id(&key).and_then(|id| self.pages.get_key_value(id));
            let Some(page_id) = page_id.map(|(page_id, _)| Arc::clone(page_id)) else {
                continue;
            };
            let Some(page) = self.pages.get_mut(&page_id) else {
                continue;
            };
            let again = page.again.get_or_insert_default();
            for (table, row) in rows {
                again.rows.entry(table).or_default().insert(row);
            }
            self.turn(&page_id, &mut |waits| waits.watch.owe());
            self.ledger.moved(&page_id);
            asked = true;
        }
        if asked {
            self.watched(session, names)?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn unwatch(&mut self, session: &mut Session, page_id: &Arc<str>) -> Option<Box<PageWatch>> {
        let watch = self.unsubscribe(session, page_id)?;
        self.move_currency(page_id, &Currency::unapplied);
        Some(watch)
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn unsubscribe(&mut self, session: &mut Session, page_id: &Arc<str>) -> Option<Box<PageWatch>> {
        let watch = if let Some(watch) = self.closing.remove(page_id) {
            watch
        } else {
            let watch = self.pages.get_mut(page_id)?.waits.watch.take()?;
            self.turn(page_id, &mut |waits| {
                waits.unanswered = true;
                waits.confirm = waits.confirm.unwatched();
            });
            watch
        };
        self.ledger.moved(page_id);
        session.base.unsubscribe(watch.subscriber_id);
        self.watching
            .remove(&(watch.subscriber_id.query(), Arc::clone(page_id)));
        Some(watch)
    }

    /// docs/spec/sync/hosted.yaml, Printed; docs/spec/queries/pagination.yaml, Journal
    fn watch(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        (page_id, scoped): (Arc<str>, Vec<storage::RemotePrint>),
        (replaced, journal): (bool, Option<String>),
        before: Option<Box<PageWatch>>,
        renamed: bool,
    ) -> RemoteResult<()> {
        let Some(page) = self.pages.get(&page_id) else {
            return Ok(());
        };
        let open = Open {
            function: page.function().to_owned(),
            args: page.args().clone(),
            scoped,
            known: page.printed(names),
            named: self.seats.named(
                page.prints
                    .members(names)
                    .map(|(table, row)| (&**table, &**row)),
            ),
        };
        let (path, args) = open.read()?;
        let landed = (page.primary() && journal.is_none())
            .then(|| session.ops.journal(&page.scope))
            .flatten()
            .map(str::to_owned);
        let journal = journal.or(landed);
        let subscriber_id = session.page_read(path, args, journal)?;
        let Some(page) = self.pages.get_mut(&page_id) else {
            return Ok(());
        };
        let span = PageWatch::span(page);
        let printed_now = page.waits.printed;
        let restated = before.as_ref().is_some_and(|watch| watch.restated) || renamed;
        let watch = Box::new(PageWatch {
            subscriber_id,
            span,
            taken: None,
            first: if printed_now || replaced {
                First::Run
            } else {
                First::Taken
            },
            printed: before.and_then(|watch| watch.printed),
            named: open.named,
            subscription: crate::Subscribed::open(),
            look: Look::Unseen,
            restated,
        });
        self.watching
            .insert((watch.subscriber_id.query(), Arc::clone(&page_id)));
        self.ledger.moved(&page_id);
        self.opened_watch(&page_id, watch, true);
        Ok(())
    }

    fn queried(
        watching: &BTreeSet<(QueryId, Arc<str>)>,
        query: QueryId,
    ) -> impl Iterator<Item = &Arc<str>> {
        watching
            .range((Bound::Included((query, Arc::default())), Bound::Unbounded))
            .take_while(move |(at, _)| *at == query)
            .map(|(_, page_id)| page_id)
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn changed(&mut self, session: &Session) {
        let results = session.base.latest_results();
        for query in results.since(self.seen) {
            for page_id in Self::queried(&self.watching, query) {
                self.ledger.moved(page_id);
                let at = (Bound::Included(&**page_id), Bound::Included(&**page_id));
                if let Some((id, page)) = self.pages.range_mut::<str, _>(at).next() {
                    if let Some(watch) = page.waits.watch.held_mut() {
                        watch.look = Look::Unseen;
                    }
                    self.index
                        .file(id, &mut page.waits, &mut self.seats.unanswered);
                }
            }
            self.tails.changed(query);
        }
        self.seen = results.latest();
    }

    /// docs/spec/sync/peers.yaml, Switched; docs/spec/sync/link.yaml, Results
    fn stands_again(&mut self, session: &mut Session) {
        for query in session.base.take_stood() {
            for page_id in Self::queried(&self.watching, query) {
                let at = (Bound::Included(&**page_id), Bound::Included(&**page_id));
                let Some((id, page)) = self.pages.range_mut::<str, _>(at).next() else {
                    continue;
                };
                let Some(watch) = page.waits.watch.held() else {
                    continue;
                };
                let stamp = session.base.latest_results().stamp(&watch.subscriber_id);
                if watch.spans(page)
                    && stamp.and_then(NonZeroU64::new) == watch.taken
                    && page.switch.stand()
                {
                    page.waits.landing = true;
                    self.index
                        .file(id, &mut page.waits, &mut self.seats.unanswered);
                }
            }
        }
    }

    fn look(&mut self, page_id: &str, look: Look) {
        self.turn(page_id, &mut |waits| {
            if let Some(watch) = waits.watch.held_mut() {
                watch.look = look;
            }
        });
    }

    fn unseen(&mut self, page_id: &str) {
        self.look(page_id, Look::Unseen);
    }

    fn watch_answers(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
    ) -> (Answers, Option<RemoteError>) {
        let mut answers = (Vec::new(), Vec::new());
        // docs/spec/sync/pages.yaml, Restated
        if self.restating(session) {
            return (answers, None);
        }
        let reached = session.base.version().ts;
        let mut past = BTreeSet::new();
        while let Some((_, page_id)) = self.index.fenced().filter(|(at, _)| *at <= reached) {
            self.unseen(&page_id);
            past.insert(page_id);
        }
        let mut settled = Vec::new();
        let mut fault = None;
        while let Some(page_id) = self.index.first(Due::Look) {
            self.look(&page_id, Look::Taken);
            self.ledger.moved(&page_id);
            let fence = self.pushed.filter(|_| !past.contains(&page_id));
            if let Err(error) =
                self.watch_answer(session, names, &page_id, fence, &mut answers, &mut settled)
            {
                self.unseen(&page_id);
                fault = Some(error);
                break;
            }
        }
        for subscriber_id in settled {
            session.base.settle(subscriber_id);
        }
        (answers, fault)
    }

    /// docs/spec/sync/remote.yaml, Watched
    pub(crate) fn pushed(&mut self, at: Option<Timestamp>) {
        self.pushed = self.pushed.max(at);
    }

    /// docs/spec/queries/watches.yaml, Settled
    pub(crate) fn reaches(&self, session: &Session) -> bool {
        self.pushed.is_none_or(|at| session.base.version().ts >= at)
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn watch_answer(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        page_id: &Arc<str>,
        fence: Option<Timestamp>,
        answers: &mut Answers,
        settled: &mut Vec<SubscriberId>,
    ) -> RemoteResult<()> {
        let Some(held) = self.pages.get(&**page_id) else {
            return Ok(());
        };
        let Some(watch) = held.waits.watch.held() else {
            return Ok(());
        };
        let answered = session.base.latest_results().stamp(&watch.subscriber_id);
        let fresh = answered.filter(|latest| NonZeroU64::new(*latest) != watch.taken);
        let fenced = fence.filter(|at| session.base.version().ts < *at);
        let seen = match (watch.spans(held), fresh.is_some(), fenced.is_some()) {
            (false, ..) => Seen::Off,
            (true, false, _) => Seen::Taken,
            (true, true, true) => Seen::Fenced,
            (true, true, false) => Seen::Names,
        };
        let subscriber_id = watch.subscriber_id;
        let (state, effects) = pages::State::Answered.step(Event::See(seen));
        for effect in effects.iter() {
            match effect {
                Effect::Rewatch => {
                    if fresh.is_some() {
                        self.behind_page(page_id);
                    }
                    return self.rewatch(session, names, page_id);
                }
                Effect::Fence => {
                    self.behind_page(page_id);
                    if let Some(at) = fenced {
                        self.look(page_id, Look::Fenced(at));
                    }
                }
                _ => {}
            }
        }
        let (pages::State::Fetched, Some(latest)) = (state, fresh) else {
            return Ok(());
        };
        self.take_up(
            session,
            names,
            page_id,
            (subscriber_id, latest),
            answers,
            settled,
        )
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn take_up(
        &mut self,
        session: &mut Session,
        names: &dyn Namer,
        page_id: &Arc<str>,
        (subscriber_id, latest): (SubscriberId, u64),
        answers: &mut Answers,
        settled: &mut Vec<SubscriberId>,
    ) -> RemoteResult<()> {
        let Some(fetched) = self.fetched(session, page_id, subscriber_id)? else {
            return Ok(());
        };
        let event = match &fetched {
            PageAnswer::Rows { .. } => self.rows_named(names, page_id, &fetched),
            refused => self.refusal_named(page_id, refused),
        };
        let mut answer = Some(Box::new(fetched));
        let (_, effects) = pages::State::Fetched.step(event);
        for effect in effects.iter() {
            match effect {
                Effect::Unrefuse => self.turn(page_id, &mut |waits| waits.refusing = None),
                Effect::Took => self.took_alone(page_id, latest),
                Effect::Lapse => self.lapse(page_id),
                Effect::Rerun => {
                    self.behind_page(page_id);
                    self.backlog.push_back(Arc::clone(page_id));
                }
                Effect::Held => {
                    self.clear_behind_page(page_id);
                    // docs/spec/fields/feeds.yaml, Durable
                    if let (Some(PageAnswer::Rows { page, .. }), Some(held)) =
                        (answer.as_deref(), self.pages.get_mut(&**page_id))
                    {
                        held.handed = page.up_to;
                    }
                    self.held(session, page_id, latest);
                    if self
                        .pages
                        .get_mut(&**page_id)
                        .is_some_and(|page| page.switch.stand())
                    {
                        self.turn(page_id, &mut |waits| waits.landing = true);
                    }
                }
                Effect::Stands => {
                    self.clear_behind_page(page_id);
                    self.stands(page_id, session.results_ts);
                }
                Effect::Report => {
                    self.clear_behind_page(page_id);
                    if let Some(answer) = answer.take() {
                        self.report_again(page_id, *answer, session.results_ts);
                    }
                }
                Effect::Settle => settled.push(subscriber_id),
                Effect::Take => {
                    let (Some(answer), Some(held)) = (answer.take(), self.pages.get(&**page_id))
                    else {
                        return Ok(());
                    };
                    answers
                        .0
                        .push((answer.at(session.results_ts), held.asked()));
                    answers
                        .1
                        .push((Arc::clone(page_id), subscriber_id, Some(latest)));
                }
                Effect::Rewatch
                | Effect::Fence
                | Effect::Watch
                | Effect::Stage
                | Effect::Stood
                | Effect::Rehold
                | Effect::Discard
                | Effect::Refusal => {}
            }
        }
        Ok(())
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`; docs/spec/sync/pages.yaml, Watch
    fn rows_named(&self, held_names: &dyn Namer, page_id: &str, answer: &PageAnswer) -> Event {
        let names = if self
            .waits(page_id)
            .is_some_and(|waits| waits.refusing.is_some())
        {
            if self.refused(page_id, answer) {
                Names::Refused
            } else {
                Names::Refusal
            }
        } else if self.pages.get(page_id).is_some_and(
            |held| matches!(answer, PageAnswer::Rows { page, .. } if held.lacks(held_names, page)),
        ) {
            Names::Unheld
        } else if self
            .pages
            .get(page_id)
            .is_some_and(|held| held.holds(answer))
        {
            Names::Held
        } else {
            Names::Other
        };
        Event::Take(pages::Answer::Rows, names)
    }

    /// docs/spec/sync/pages.yaml, Owed
    fn refusal_named(&self, page_id: &str, answer: &PageAnswer) -> Event {
        let again = self
            .pages
            .get(page_id)
            .is_some_and(|held| self.refused_again(held, answer));
        Event::Take(
            pages::Answer::Refused,
            if again { Names::Held } else { Names::Other },
        )
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn rewatch(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        page_id: &Arc<str>,
    ) -> RemoteResult<()> {
        self.replace(session, names, page_id, false)
    }

    /// docs/spec/sync/remote.yaml, Watched; docs/spec/sync/pages.yaml, Abreast
    fn replace(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        page_id: &Arc<str>,
        renamed: bool,
    ) -> RemoteResult<()> {
        if self
            .waits(page_id)
            .is_some_and(|waits| waits.watch.owes() || matches!(waits.watch, Watch::Close(_)))
        {
            return Ok(());
        }
        let journal = self
            .watch_of(page_id)
            .and_then(|watch| session.base.journal(watch.subscriber_id.query()))
            .map(str::to_owned);
        let scoped = self.projecting(session, names, page_id)?;
        let watch = if renamed {
            self.unsubscribe(session, page_id)
        } else {
            self.unwatch(session, page_id)
        };
        self.watch(
            session,
            names,
            (Arc::clone(page_id), scoped),
            (watch.is_some(), journal),
            watch,
            renamed,
        )?;
        session.need()
    }

    /// docs/spec/sync/pages.yaml, Abreast
    fn restating(&mut self, session: &Session) -> bool {
        let answered = self
            .index
            .of(Due::Restated)
            .filter(|page_id| !self.unanswered_again(session, page_id))
            .map(Arc::clone)
            .collect::<Vec<_>>();
        for page_id in answered {
            self.turn(&page_id, &mut |waits| {
                if let Some(watch) = waits.watch.held_mut() {
                    watch.restated = false;
                }
            });
        }
        self.index.any(Due::Restated)
    }

    fn unanswered_again(&self, session: &Session, page_id: &str) -> bool {
        self.watch_of(page_id).is_some_and(|watch| {
            session
                .base
                .latest_results()
                .stamp(&watch.subscriber_id)
                .is_none()
        })
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn restate(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
    ) -> RemoteResult<()> {
        let retold = self.seats.retold();
        for page_id in self.seats.renamed() {
            let unlanded = self.seats.unlanded.remove(&page_id);
            let outweighed = self.seats.outweighed.remove(&page_id);
            let Some(page) = self.pages.get(&page_id) else {
                continue;
            };
            let Some(watch) = page.waits.watch.held() else {
                continue;
            };
            let now = self.seats.named(
                page.prints
                    .members(names)
                    .map(|(table, row)| (&**table, &**row)),
            );
            let served = match (&watch.named, &now) {
                (Some(asked), Some(now)) => {
                    asked == now || !unlanded && !outweighed && asked.serves(now)
                }
                (None, None) => true,
                _ => false,
            };
            // docs/spec/queries/watches.yaml, Late
            if unlanded && (!served || watch.taken.is_none()) {
                self.behind_page(&page_id);
            }
            if !served {
                // docs/spec/sync/pages.yaml, Restated
                let seated = self.seats.pages.get(&page_id);
                let rows = seated
                    .into_iter()
                    .flatten()
                    .filter(|row| retold.contains(*row));
                if let Some(page) = self.pages.get_mut(&page_id) {
                    for row in rows {
                        let again = page.again.get_or_insert_default();
                        again
                            .rows
                            .entry(row.0.clone())
                            .or_default()
                            .insert(row.1.clone());
                    }
                }
                self.replace(session, names, &page_id, !unlanded)?;
            }
        }
        Ok(())
    }

    /// docs/spec/sync/replication.yaml, Answers; docs/spec/sync/pages.yaml, Watch
    fn fetched(
        &self,
        session: &mut Session,
        page_id: &str,
        subscriber_id: SubscriberId,
    ) -> RemoteResult<Option<PageAnswer>> {
        #[cfg(feature = "counters")]
        let _fetched = storage::Phase::enter("rows: fetched");
        match session.base.latest_results().get(&subscriber_id) {
            Some(FunctionResult::Value(_)) => {}
            Some(result) => {
                let scope = self.pages.get(page_id).map(|page| &page.scope);
                let (refused, code, refusal, data) = self.woken.read_failure(scope, result)?;
                return Ok(Some(PageAnswer::Refused {
                    page_id: page_id.to_owned(),
                    refused,
                    code,
                    refusal,
                    data,
                    seam: None,
                }));
            }
            None => return Ok(None),
        }
        let Some(FunctionResult::Value(value)) = session.base.lift(subscriber_id) else {
            return Ok(None);
        };
        let Some(held) = self.pages.get(page_id) else {
            return Ok(None);
        };
        let named = self
            .watch_of(page_id)
            .and_then(|watch| watch.named.as_deref());
        let subscription = self.watch_of(page_id).map(|watch| watch.subscription);
        let answer = PageAnswer::decode(value.shared(), page_id.to_owned(), held.opened())?
            .under(named)
            .subscribed(subscription.unwrap_or_default());
        Ok(Some(match answer {
            PageAnswer::Withheld {
                refused,
                code,
                refusal,
            } => PageAnswer::Refused {
                page_id: page_id.to_owned(),
                refused,
                code: Some(code),
                refusal,
                data: None,
                seam: None,
            },
            answer => answer,
        }))
    }

    /// docs/spec/sync/peers.yaml, Switched
    fn land_held(
        &mut self,
        session: &Session,
        names: &dyn Namer,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let mut prints = Vec::new();
        for page_id in self.index.of(Due::Shown) {
            if let Some(page) = self.pages.get(&**page_id) {
                prints.extend(page.prints.spell(names)?.iter().cloned());
            }
        }
        if prints.is_empty() {
            self.shown();
            return Ok(());
        }
        let landed = session.store.step(Partition, |store| {
            let mut landed = Vec::new();
            for print in &prints {
                if !store.rooms().stands(&print.table, &print.id)? {
                    continue;
                }
                let Some(id) = value::RowId::decode(&print.id) else {
                    continue;
                };
                if let Some(document_id) = store.id().resolve(&print.table, id)?.filed() {
                    landed.push(storage::RowKey {
                        table: print.table.to_string(),
                        document_id,
                    });
                }
            }
            Ok(landed)
        })?;
        self.shown();
        tick.events
            .extend(landed.into_iter().map(crate::TickEvent::Landed));
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn shown(&mut self) {
        while let Some(page_id) = self.index.first(Due::Shown) {
            self.turn(&page_id, &mut |waits| waits.landing = false);
        }
    }

    fn held(&mut self, session: &Session, page_id: &Arc<str>, latest: u64) {
        let staged = self
            .pages
            .get(&**page_id)
            .is_some_and(|held| held.stage.waits());
        self.took_alone(page_id, latest);
        if staged {
            self.applied(page_id);
        } else {
            self.stands(page_id, session.results_ts);
        }
    }

    /// docs/spec/sync/pages.yaml, Owed
    fn refused_again(&self, held: &HeldPage, answer: &PageAnswer) -> bool {
        matches!(answer, PageAnswer::Refused { code, .. }
            if code.as_deref() != Some("EMBEDDED_PROTOCOL_MISMATCH"))
            && held.owed
            && (!held.primary() || self.back(&held.scope) == Some(Mark::Refused))
    }

    fn back(&self, key: &Key) -> Option<Mark> {
        self.standings.get(key).and_then(|standing| standing.back)
    }

    fn report_again(&mut self, page_id: &str, answer: PageAnswer, at: Option<Timestamp>) {
        let Some(scope) = self
            .pages
            .get(page_id)
            .filter(|held| held.primary())
            .map(|held| held.scope.clone())
        else {
            return;
        };
        if let PageAnswer::Refused {
            refused,
            code,
            refusal,
            data,
            ..
        } = answer
        {
            let why = Refused::answered(&refused, (code, refusal, data), at);
            self.report_refused(scope, why);
        }
    }

    fn refuses(
        &mut self,
        scope: &Key,
        refused: &str,
        typed: (Option<String>, Option<String>, Option<Value>),
        at: Option<Timestamp>,
    ) {
        if self.mark(scope, Mark::Refused, true) {
            self.said.remove(scope);
        }
        if self.back(scope) == Some(Mark::Refused) {
            let why = Refused::answered(refused, typed, at);
            self.report_refused(scope.clone(), why);
        }
    }

    fn report_refused(&mut self, scope: Key, why: Refused) {
        if !self.said.get(&scope).is_some_and(|said| said.same(&why)) {
            self.said.insert(scope.clone(), why.clone());
            self.refusals.insert(scope, Some(why));
        }
    }

    /// docs/spec/sync/remote.yaml, Refusals
    fn refused(&self, page_id: &str, answer: &PageAnswer) -> bool {
        let (Some((refused, part)), PageAnswer::Rows { page, .. }) = (
            self.waits(page_id)
                .and_then(|waits| waits.refusing.as_ref()),
            answer,
        ) else {
            return false;
        };
        let mut prints = page
            .members
            .iter()
            .map(|member| member.print)
            .collect::<Vec<_>>();
        prints.sort_unstable();
        let hash = page.result.as_ref().and_then(|result| result.hash.as_ref());
        *refused == prints.concat() && part.as_ref().is_none_or(|part| hash == Some(part))
    }

    /// docs/spec/sync/reset.md, Unanswered
    fn hold_reset(&mut self, names: &mut dyn Namer, page_id: &str, mut held: HeldPage) {
        let key = self.page_key(page_id);
        let scope = held.scope.clone();
        let owing = self.waits(&key).is_some_and(|waits| waits.reset)
            || self
                .pages
                .get(&key)
                .is_none_or(|page| !page.stage.answered());
        let mut held = match self.pages.get_mut(&key) {
            Some(page) if !owing => {
                let fork = page.fork(names);
                held.release(names);
                fork
            }
            page => {
                if let Some(page) = page {
                    std::mem::replace(&mut held.prints, std::mem::take(&mut page.prints))
                        .release(names);
                }
                held.stage.hold();
                held.owed = true;
                held
            }
        };
        held.pace = Pace::Current;
        self.hold(names, Arc::clone(&key), held);
        if owing {
            self.ledger.moved(&key);
            self.turn(&key, &mut |waits| waits.reset = true);
        }
        if let Some(standing) = self.standings.get_mut(&scope) {
            standing.whole = false;
        }
        self.stirred_behind.insert(scope);
    }

    /// docs/spec/sync/pages.yaml, Applied
    fn stands(&mut self, page_id: &Arc<str>, read_at: Option<Timestamp>) {
        self.applied(page_id);
        self.stood(page_id, read_at);
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn applied(&mut self, page_id: &Arc<str>) {
        self.turn(page_id, &mut |waits| {
            waits.confirm = waits.confirm.applied();
        });
        self.move_currency(page_id, &Currency::applied);
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn took_alone(&mut self, page_id: &str, latest: u64) {
        self.turn(page_id, &mut |waits| {
            if let Some(watch) = waits.watch.held_mut() {
                watch.taken = NonZeroU64::new(latest);
                waits.unanswered = false;
            }
        });
    }

    fn lapse(&mut self, page_id: &str) {
        if let Some(held) = self
            .pages
            .get(page_id)
            .filter(|held| held.waits.confirm.lives())
        {
            self.parted.push((
                (held.result_key().to_owned(), String::from(&*held.position)),
                self.valid.map_or(i64::MIN, i64::from),
            ));
        }
        self.turn(page_id, &mut |waits| waits.confirm = Confirm::Out);
    }

    /// docs/spec/queries/pagination.yaml, Complete
    pub(crate) fn confirm(&mut self, session: &Session, through: Timestamp) -> RemoteResult<()> {
        if (self.valid >= Some(through) && !self.index.any(Due::Entered) && self.parted.is_empty())
            || self.index.any(Due::Stalled)
            || self.asking_again(session)
            || self.unobserved(session)
        {
            return Ok(());
        }
        let mut live = BTreeSet::new();
        for page_id in self.index.of(Due::Entered) {
            let current = self
                .pages
                .get(page_id)
                .is_some_and(|held| held.currency.current())
                && !self.sleeps(page_id);
            let Some(held) = self
                .pages
                .get(page_id)
                .filter(|held| current && !held.result_key().is_empty())
            else {
                continue;
            };
            live.insert((held.result_key().to_owned(), String::from(&*held.position)));
        }
        if self.confirmed.is_none() || !live.is_empty() || !self.parted.is_empty() {
            self.confirmed_at(session, through, live)?;
        }
        self.valid = Some(through);
        while let Some(page_id) = self.index.first(Due::Entered) {
            let lives = !self.sleeps(&page_id)
                && self
                    .pages
                    .get(&page_id)
                    .is_some_and(|held| held.currency.current() && !held.result_key().is_empty());
            self.turn(&page_id, &mut |waits| {
                waits.confirm = if lives { Confirm::Lived } else { Confirm::Out };
            });
        }
        Ok(())
    }

    /// docs/spec/queries/pagination.yaml, Complete
    pub(crate) fn conclude(&mut self, session: &Session) -> RemoteResult<()> {
        match self
            .valid
            .filter(|valid| self.confirmed < Some(*valid) || !self.parted.is_empty())
        {
            Some(valid) => self.confirmed_at(session, valid, BTreeSet::new()),
            None => Ok(()),
        }
    }

    fn confirmed_at(
        &mut self,
        session: &Session,
        through: Timestamp,
        live: BTreeSet<(String, String)>,
    ) -> RemoteResult<()> {
        let left: Vec<_> = self
            .parted
            .iter()
            .filter(|(part, _)| !live.contains(part))
            .cloned()
            .collect();
        let live = live.into_iter().collect::<Vec<_>>();
        let confirmed = (session.epoch, i64::from(through));
        session.store.step(Partition, |store| {
            Ok(store.result().confirm(confirmed, &live, &left)?)
        })?;
        self.parted.clear();
        self.confirmed = Some(through);
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Watched
    fn took(&mut self, results: Vec<(Arc<str>, SubscriberId, Option<u64>)>) {
        for (page_id, subscriber_id, latest) in results {
            if self
                .watch_of(&page_id)
                .is_some_and(|watch| latest.is_none() || watch.subscriber_id == subscriber_id)
            {
                self.look(&page_id, Look::Taken);
            }
            self.ledger.moved(&page_id);
            let Some(latest) = latest else {
                self.applied(&page_id);
                continue;
            };
            if self
                .watch_of(&page_id)
                .is_some_and(|watch| watch.subscriber_id == subscriber_id)
            {
                self.took_alone(&page_id, latest);
                self.applied(&page_id);
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Refusals
    fn openable(&self, pulls: &PullLane, key: &Key) -> Option<Arc<RemoteSubscription>> {
        let subscription = pulls.scope.get(key)?;
        (self.entry_pages(key).next().is_none()
            && !self.opens(key)
            && !self.ledger.refused(key)
            && self
                .standings
                .get(key)
                .is_some_and(|standing| standing.opens()))
        .then(|| Arc::clone(subscription))
    }

    /// docs/spec/sync/remote.yaml, Refusals
    fn abandoned(
        &mut self,
        session: &Session,
        pulls: &mut PullLane,
        key: &Key,
    ) -> RemoteResult<()> {
        let marks = self
            .standings
            .get(key)
            .is_some_and(|standing| !matches!(standing.back, Some(Mark::Invalid | Mark::Orphaned)));
        if marks {
            Self::orphan(session, pulls, key)?;
            self.mark(key, Mark::Orphaned, true);
            self.refusals.insert(key.clone(), Some(Refused::cursor()));
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Strayed
    fn stray(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
    ) -> RemoteResult<()> {
        while let Some(place) = self.left.pop_first() {
            if self.met(&place) {
                continue;
            }
            let keys = self.ledger.sent(&place).cloned().unwrap_or_default();
            for key in keys {
                self.ledger.send(&key, None);
                let row = pulls
                    .scope
                    .get(&key)
                    .and_then(|subscription| subscription.cursor.as_deref())
                    .and_then(|cursor| cursor.boundary.get("rowId"))
                    .and_then(Value::as_str)
                    .map(|row| Endpoint::Last(row.to_owned()));
                let wants = (place.0, row.unwrap_or_else(|| place.1.clone()));
                self.ledger.wait(&key, wants.clone());
                self.ledger.refuse(&key);
                if self.opens(&key) {
                    self.astray.insert(key.clone());
                }
                if let Some(failing) = self.failing.remove(&key) {
                    self.unstand(session, Some((failing.subscriber, 0)));
                    failing.held.release(names);
                }
                self.unhold(session, names, &key);
                self.strays.push((key, wants));
            }
        }
        self.supersede(pulls);
        while let Some((key, wants)) = self.strays.last().cloned() {
            if self.met(&wants) {
                self.reach(&wants, true);
            } else {
                self.abandoned(session, pulls, &key)?;
            }
            self.strays.pop();
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Refusals
    fn orphan(session: &Session, pulls: &mut PullLane, scope: &Key) -> RemoteResult<()> {
        let Some(descriptor) = pulls.scope.get(scope) else {
            return Ok(());
        };
        let page = Self::empty(None);
        let key = format!("{ORPHAN_KEY}{}", scope.hex());
        let part = PullLane::result_part(descriptor, String::new(), Self::nothing(), None);
        let (mut write, _) = PullLane::prepare_page(
            session,
            page,
            &key,
            storage::Membership::Whole(Arc::from([])),
        )?;
        write.results = vec![part];
        pulls.writes.stage_last(PendingRemoteWrite {
            subscription: key,
            write: RemoteWrite::Result(Box::new(write)),
        });
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Known
    fn alone(
        &self,
        names: &dyn Namer,
        (page_id, opened): (&str, &HeldPage),
        page: &pull::PullPage,
    ) -> RemoteResult<()> {
        let lacks = self
            .pages
            .get(page_id)
            .map_or(opened, |held| &**held)
            .lacks(names, page);
        if lacks {
            Err(RemoteError::protocol(
                "a page answered a row as its member alone that the page does not hold",
            ))
        } else {
            Ok(())
        }
    }

    /// docs/spec/sync/pages.yaml, Untaken
    fn apply(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        answers: Vec<(PageAnswer, HeldPage)>,
        printed: bool,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        #[cfg(feature = "counters")]
        let _apply = storage::Phase::enter("rows: apply");
        let mut pages = Vec::with_capacity(answers.len());
        for (answer, held) in answers {
            let mut held = held;
            let page = match answer {
                PageAnswer::Rows {
                    page_id, mut page, ..
                } => {
                    if held.primary() {
                        self.mark(&held.scope, Mark::Refused, false);
                    }
                    self.reload(session, names, &page_id)?;
                    self.alone(names, (&page_id, &held), &page)?;
                    let part = held.take(names, &mut page);
                    let members = self.membership(
                        names,
                        (&page_id, printed),
                        (&held, part.as_ref()),
                        &mut page,
                    )?;
                    self.taken(session, &held, &page_id, &page);
                    Some((page_id, page, false, part, members))
                }
                PageAnswer::Refused {
                    page_id,
                    refused,
                    code,
                    refusal,
                    data,
                    seam,
                } => {
                    self.reload(session, names, &page_id)?;
                    if let Some(seam) = seam {
                        held.seam = Some(seam);
                    }
                    // docs/spec/sync/reset.md, Late
                    if code.as_deref() == Some("EMBEDDED_PROTOCOL_MISMATCH") {
                        self.hold_reset(names, &page_id, held);
                        continue;
                    }
                    self.refuses(
                        &held.scope,
                        &refused,
                        (code, refusal, data),
                        session.results_ts,
                    );
                    Self::journaled(session, &held, None);
                    // docs/spec/sync/remote.yaml, Watched; docs/spec/sync/pages.yaml, Release
                    let nothing = Self::nothing();
                    std::mem::take(&mut held.prints).release(names);
                    held.answer(names, Some(&nothing));
                    held.owed = true;
                    Some((
                        page_id,
                        Self::empty(session.results_ts),
                        false,
                        Some(nothing),
                        storage::Membership::Whole(Arc::from([])),
                    ))
                }
                PageAnswer::Withheld { .. } => None,
            };
            let Some((page_id, page, kept, part, members)) = page else {
                held.release(names);
                continue;
            };
            {
                let scope = held.scope.clone();
                let key = self.page_key(&page_id);
                self.hold(names, Arc::clone(&key), held);
                self.turn(&key, &mut |waits| waits.printed = printed);
                pages.push(Stash {
                    page_id,
                    scope,
                    page,
                    kept,
                    part,
                    members,
                });
            }
        }
        self.stray(session, names, pulls)?;
        self.sweep(session, pulls, tick)?;
        self.supersede(pulls);
        tick.pull_attempted += pages.len();
        pages.sort_by(|page, other| page.scope.cmp(&other.scope));
        while let Some(last) = pages.last() {
            let entry = pages.partition_point(|page| page.scope < last.scope);
            self.stage(session, names, pulls, &mut pages.drain(entry..).rev())?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Refusals
    fn nothing() -> pull::PullResult {
        pull::PullResult {
            skeleton: Value::Null,
            rows: Vec::new(),
            items: 0,
            hash: None,
            withheld: None,
        }
    }

    fn empty(read_at: Option<Timestamp>) -> pull::PullPage {
        pull::PullPage {
            members: Vec::new(),
            changes: Vec::new(),
            texts: Vec::new(),
            files: Vec::new(),
            result: None,
            read_at,
            up_to: None,
            seam: None,
        }
    }

    /// docs/spec/sync/remote.yaml, Opened
    fn part(
        &self,
        pulls: &PullLane,
        held: &HeldPage,
        result: Option<pull::PullResult>,
        listed: Option<String>,
    ) -> Option<storage::ResultEntry> {
        // docs/spec/sync/remote.yaml, Restored
        let restored;
        let descriptor = match pulls.scope.get(&held.scope) {
            Some(descriptor) => descriptor.as_ref(),
            None if held.result_key().is_empty() => return None,
            None => {
                let first = self
                    .entry_pages(&held.scope)
                    .next()
                    .and_then(|(_, first)| self.pages.get(&**first))
                    .map_or(held, |first| &**first);
                restored = RemoteSubscription {
                    pull_fn: held.function().into(),
                    pull_args: first.args().to_owned(),
                    result_cache_key: held.result_key().into(),
                    cursor: None,
                    end: None,
                };
                &restored
            }
        };
        // docs/spec/sync/remote.yaml, Opened
        Some(PullLane::result_part(
            descriptor,
            String::from(&*held.position),
            result.unwrap_or_else(Self::nothing),
            listed,
        ))
    }

    /// docs/spec/sync/pages.yaml, Untaken
    fn stage(
        &mut self,
        session: &mut Session,
        names: &mut dyn Namer,
        pulls: &mut PullLane,
        unit: &mut dyn ExactSizeIterator<Item = Stash>,
    ) -> RemoteResult<()> {
        let generation = pulls.writes.upcoming();
        let mut results = Vec::with_capacity(unit.len());
        let mut writes = Vec::with_capacity(unit.len());
        let mut pages = Vec::with_capacity(unit.len());
        let mut subscription = String::new();
        for Stash {
            page_id,
            page,
            kept,
            part,
            members,
            ..
        } in unit
        {
            let key = Self::key(&page_id);
            let id = self.page_key(&page_id);
            if let Some(held) = self.pages.get_mut(&id) {
                held.stage.queue(generation);
                held.switch.take();
            }
            let held = self
                .pages
                .get(&id)
                .ok_or_else(|| RemoteError::protocol("a staged page is held"))?;
            let record = Self::record(session, &page_id, held);
            let lent = held.loan.clone();
            let listed = (!page.members.is_empty()).then(|| key.clone());
            results.extend(self.part(pulls, held, part, listed));
            let read_at = page.read_at;
            pulls.paged.take(&page.changes)?;
            let carried = page.carried(!held.landed);
            let mut page = page;
            let texts = std::mem::take(&mut page.texts);
            let (mut write, pull_changes) = PullLane::prepare_page(session, page, &key, members)?;
            write.carried = carried;
            write.kept = kept;
            writes.push(storage::RemoteHeldWrite {
                lent: lent.as_deref().map(Self::key),
                page: write,
                receipt: WriteQueue::receipt(&mut session.entropy),
                record,
            });
            pages.push(Settle {
                page_id: id,
                pull_changes,
                read_at,
                kept,
                texts,
            });
            subscription = key;
        }
        let Some(last) = writes.last_mut() else {
            return Ok(());
        };
        results.reverse();
        last.page.results = results;
        self.queue(
            names,
            pulls,
            PendingRemoteWrite {
                subscription,
                write: RemoteWrite::Held { writes, pages },
            },
        );
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Staged
    fn record(session: &Session, page_id: &str, held: &HeldPage) -> storage::RemoteHeldPage {
        let journal = held.primary().then(|| {
            let landed = session.ops.journal(&held.scope);
            landed.or(held.journal.as_deref()).map(str::to_owned)
        });
        storage::RemoteHeldPage {
            subscription: Self::key(page_id),
            scope: held.scope.hex(),
            function: held.function().to_owned(),
            args: held.args().to_owned(),
            position: String::from(&*held.position),
            answered: held.stage.answered(),
            cursor: held.end.as_ref().map(|end| end.cursor.clone()),
            last: held.end.as_ref().and_then(|end| end.last.clone()),
            result_key: held.result_key().to_owned(),
            part: held.part.as_deref().map(str::to_owned),
            owed: held.owed,
            seam: held.seam.clone(),
            journal: journal.flatten(),
        }
    }

    /// docs/spec/queries/pagination.yaml, Journal
    fn rejournal(&mut self, session: &mut Session, key: &Key) {
        let Some(page) = self
            .entries
            .get(&(key.clone(), Box::default()))
            .and_then(|page_id| self.pages.get_mut(page_id))
        else {
            return;
        };
        let stored = page.journal.take();
        if session.ops.journal(key).is_none() {
            session.ops.journaled(key, stored.as_deref());
        }
    }

    /// docs/spec/queries/pagination.yaml, Journal
    fn journaled(session: &mut Session, page: &HeldPage, subscriber: Option<SubscriberId>) {
        if !page.primary() {
            return;
        }
        let journal = subscriber.and_then(|subscriber| session.base.journal(subscriber.query()));
        session.ops.journaled(&page.scope, journal);
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn retire(&mut self, names: &mut dyn Namer) {
        for page in std::mem::take(&mut self.pages).into_values() {
            page.release(names);
        }
    }

    /// docs/spec/sync/remote.yaml, Restored
    fn supersede(&mut self, pulls: &mut PullLane) {
        for key in std::mem::take(&mut self.superseding) {
            pulls.writes.stage_last(PendingRemoteWrite {
                subscription: format!("{SUPERSEDE_KEY}{key}"),
                write: RemoteWrite::Supersede { subscription: key },
            });
        }
    }

    fn release(&mut self, names: &mut dyn Namer, pulls: &mut PullLane, key: String) {
        self.queue(names, pulls, Self::delete(key));
    }

    const fn delete(subscription: String) -> PendingRemoteWrite {
        PendingRemoteWrite {
            subscription,
            write: RemoteWrite::SubscriptionDelete,
        }
    }

    /// docs/spec/sync/pages.yaml, Untaken
    fn queue(&mut self, names: &mut dyn Namer, pulls: &mut PullLane, pending: PendingRemoteWrite) {
        if let Some((
            generation,
            PendingRemoteWrite {
                write: RemoteWrite::Held { pages, .. },
                ..
            },
        )) = pulls.writes.stage_last(pending)
        {
            for page in pages {
                self.untaken(names, &page.page_id, generation);
            }
        }
    }
}
