//! docs/spec/queries/watches.yaml, Publish, Landed, Holds, Stood, Rebuilt, Unreturned

mod filed;
mod hidden;
mod intervals;
mod readers;
mod records;

use crate::handlers::system_row;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use storage::surface::{Changed as _, ChangedRow as _, System};

use binding::{CallRequest, CoreAnswer, WatchChange, WatchedDoc};
use storage::page::{Answer, Body, Landed, Member, Paged, Request};
use storage::{Changed, CommitSeq, EmbeddedStore, Released};
use value::{QueryKey, Value};

use crate::broken::Broken;
use crate::fan::FIRST;
use crate::handlers::cursor::{self, Cursor};
use crate::handlers::meter::Walked;
use crate::handlers::{Done, Ends, Pins, ReadSet, Reads, Split, device_url, gone};
use crate::outbox::Outbox;
use crate::sealer::{Sealer, Unread};
use crate::watch::Routed;

use self::filed::{Filed, Key};
use self::hidden::Hidden;
use self::readers::{Reader, Readers};

/// docs/spec/runtime/kernel.yaml, Watched
pub(crate) type Watch = Reader;

/// docs/spec/queries/watches.yaml, Publish
struct FunctionResult {
    answer: CoreAnswer,
}

impl FunctionResult {
    const fn returned(&self) -> bool {
        matches!(self.answer, CoreAnswer::Returned { .. })
    }
}

/// docs/spec/queries/watches.yaml, Publish
enum State {
    /// docs/spec/queries/watches.yaml, Online; docs/spec/runtime/kernel.yaml, Admitted
    Unanswered {
        last: Option<(Arc<Answer>, Option<Run>)>,
        /// docs/spec/queries/watches.yaml, Rebuilt
        owes: bool,
    },
    /// docs/spec/queries/watches.yaml, Online
    Local {
        result: Arc<FunctionResult>,
        /// docs/spec/queries/watches.yaml, Rebuilt
        owes: bool,
    },
    /// docs/spec/queries/watches.yaml, Holds, Stood
    Landed {
        copy: Arc<Answer>,
        basis: Basis,
        run: Option<Run>,
        /// docs/spec/queries/watches.yaml, Holds, Late
        ahead: bool,
        /// docs/spec/queries/watches.yaml, Rebuilt
        owes: Option<Over>,
    },
    /// docs/spec/queries/watches.yaml, Late
    Late {
        copy: Arc<Answer>,
        /// docs/spec/queries/watches.yaml, Holds
        ahead: bool,
    },
    /// docs/spec/files/reads.yaml, Uninstalled
    Uninstalled {
        copy: Arc<Answer>,
        /// docs/spec/queries/watches.yaml, Holds
        ahead: bool,
        /// docs/spec/files/reads.yaml, Uninstalled
        stored: bool,
    },
}

impl State {
    /// docs/spec/queries/watches.yaml, Holds
    const fn ahead(&self) -> bool {
        match self {
            Self::Landed { ahead, .. }
            | Self::Late { ahead, .. }
            | Self::Uninstalled { ahead, .. } => *ahead,
            Self::Unanswered { .. } | Self::Local { .. } => false,
        }
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    const fn owes_store(&self) -> bool {
        match self {
            Self::Unanswered { owes, .. } | Self::Local { owes, .. } => *owes,
            Self::Landed { .. } | Self::Late { .. } | Self::Uninstalled { .. } => false,
        }
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    fn pop(&mut self) -> Option<Over> {
        match self {
            Self::Unanswered { owes, .. } | Self::Local { owes, .. } => {
                std::mem::take(owes).then_some(Over::Store)
            }
            Self::Landed { owes, .. } => owes.take(),
            Self::Late { .. } | Self::Uninstalled { .. } => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    fn take(&mut self) -> Option<(Arc<Answer>, Option<Run>)> {
        match self {
            Self::Unanswered { last, .. } => last.take(),
            Self::Local { .. }
            | Self::Landed { .. }
            | Self::Late { .. }
            | Self::Uninstalled { .. } => None,
        }
    }
}

/// docs/spec/queries/watches.yaml, Publish
enum Shown {
    Run(CoreAnswer),
    Copy(Arc<Answer>),
}

/// docs/spec/queries/watches.yaml, Rebuilt
enum Basis {
    Unrun,
    Reads(Arc<Walked>),
    /// docs/spec/queries/watches.yaml, Unreturned
    Barred,
    /// docs/spec/queries/watches.yaml, Landed, Learned
    Awaited,
}

type Sinks<'s> = (&'s mut Outbox, &'s mut Broken, &'s mut Sealer);

/// docs/spec/queries/watches.yaml, Stood
struct Run {
    result: Arc<FunctionResult>,
    through: CommitSeq,
    /// docs/spec/mutations/revisions.yaml, Own
    own: bool,
}

/// docs/spec/queries/watches.yaml, Rebuilt
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Over {
    /// docs/spec/queries/watches.yaml, Unreturned
    Copy,
    Store,
    /// docs/spec/queries/watches.yaml, Learned
    Learn,
}

struct Watched {
    provider: u32,
    request: Arc<CallRequest>,
    args: Option<Value>,
    /// docs/spec/sync/pages.yaml, Watch
    query: Option<QueryKey>,
    read: Arc<Request>,
    /// docs/spec/sync/pages.yaml, Order
    after: Option<QueryKey>,
    /// docs/spec/queries/pagination.yaml, Pin, Provisional
    end: Option<Box<str>>,
    run: u32,
    reads: ReadSet,
    state: State,
}

/// docs/spec/runtime/kernel.yaml, Watched
pub(crate) struct Due {
    pub(crate) watch: Watch,
    pub(crate) run: u32,
    pub(crate) request: Arc<CallRequest>,
    pub(crate) args: Option<Value>,
    pub(crate) pins: Pins,
    pub(crate) over: Over,
}

pub(crate) struct Watches {
    store: Arc<EmbeddedStore>,
    /// docs/spec/runtime/kernel.yaml, Watched
    version: u64,
    watched: BTreeMap<Watch, Box<Watched>>,
    readers: Readers,
    /// docs/spec/runtime/kernel.yaml, Watched
    filed: Filed,
    /// docs/spec/queries/watches.yaml, Stood
    unreleased: BTreeSet<CommitSeq>,
    /// docs/spec/queries/watches.yaml, Stood
    parked: BTreeMap<String, BTreeSet<CommitSeq>>,
    /// docs/spec/runtime/kernel.yaml, Admitted
    gated: BTreeSet<u32>,
    /// docs/spec/queries/watches.yaml, Online
    online: bool,
    /// docs/spec/files/reads.yaml, Local
    directory: Option<Box<str>>,
    /// docs/spec/storage/outbox.md, Hidden
    hidden: Hidden,
    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(crate) unrouted: Vec<Routed>,
    /// docs/spec/runtime/kernel.yaml, Found
    pub(crate) next_first: u32,
    #[cfg(feature = "counters")]
    pub(crate) examined: u64,
}

/// docs/spec/runtime/kernel.yaml, Mapped; docs/spec/queries/watches.yaml, Online
fn unsettled(store: &EmbeddedStore, args: Option<&Value>) -> bool {
    args.is_some_and(|args| {
        matches!(
            crate::broken::stepped(store, |step| step.writes().unsettled(args)),
            Ok(Some(_))
        )
    })
}

/// docs/spec/queries/watches.yaml, Stood
fn ran_shown(
    run: &mut Option<Run>,
    result: &Arc<FunctionResult>,
    through: CommitSeq,
    own: bool,
) -> Shown {
    let ran = run.insert(Run {
        result: Arc::clone(result),
        through,
        own,
    });
    Shown::Run(ran.result.answer.clone())
}

/// docs/spec/queries/watches.yaml, Stood
fn stood(run: &mut Option<Run>, first: Option<CommitSeq>) -> bool {
    let Some(held) = run
        .as_mut()
        .filter(|run| first.is_some_and(|first| run.through >= first))
    else {
        return false;
    };
    held.own = false;
    true
}

/// docs/spec/queries/pagination.yaml, Pin
fn localize(entry: &mut Watched, result: Arc<FunctionResult>) -> Shown {
    entry.end = continued(&result.answer);
    let answer = result.answer.clone();
    // docs/spec/runtime/kernel.yaml, Admitted
    if !matches!(entry.state, State::Unanswered { last: Some(_), .. }) {
        entry.state = State::Local {
            result,
            owes: entry.state.owes_store(),
        };
    }
    Shown::Run(answer)
}

/// docs/spec/queries/watches.yaml, Unreturned, Named; docs/spec/files/reads.yaml, Uninstalled
fn forbids(copy: &Answer, reads: &Reads) -> bool {
    matches!(copy.page.body, Body::Failed(_)) || kept_from(copy, reads)
}

/// docs/spec/queries/watches.yaml, Unreturned, Named
fn kept_from(copy: &Answer, reads: &Reads) -> bool {
    let marked = match &copy.page.body {
        Body::Result { withheld, .. } => withheld.is_some_and(|mark| mark.hides(reads.unmatched)),
        Body::Failed(_) => false,
    };
    reads.unreturned || reads.unreached || reads.unfiled || !reads.misses.is_empty() || marked
}

/// docs/spec/queries/watches.yaml, Rebuilt; docs/spec/mutations/revisions.yaml, Called, Own
fn alone(
    store: &EmbeddedStore,
    (table, walk): (&str, &str),
    first: Option<&storage::ColValue>,
) -> Result<bool, storage::StorageError> {
    if store
        .table(table)
        .is_ok_and(|def| def.placement != storage::TablePlacement::Replicated)
    {
        return Ok(true);
    }
    let Some(storage::ColValue::Text(first)) = first else {
        return Ok(false);
    };
    // docs/spec/mutations/revisions.yaml, Own, Refused
    if table == storage::REVISIONS
        && (first == storage::CALLED
            || walk.starts_with("by_origin_") && matches!(first.as_str(), "unseen" | "rejected")
            || walk.starts_with("by_revid") && storage::devices_own(Some(first)))
    {
        return Ok(true);
    }
    let Some(row) = value::RowId::decode(first) else {
        return Ok(false);
    };
    let doc = store.ids().pack(row)?;
    doc.map_or(Ok(false), |doc| store.pages().made(doc))
}

/// docs/spec/sync/pages.yaml, Order, Sealed
fn opened(args: &mut Value, name: &str, sealed: String) {
    if let Some(at) = args
        .get_mut("paginationOpts")
        .and_then(|opts| opts.get_mut(name))
    {
        *at = Value::String(sealed);
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "docs/spec/patterns.yaml, Held"
)]
fn place(at: f64) -> Option<usize> {
    (at.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&at)).then_some(at as u32 as usize)
}

fn rendered(shape: &Value, rows: &[Arc<value::Object>], docs: &[Member]) -> Value {
    match shape {
        Value::Object(fields) => {
            let mut object = value::Object::default();
            let mut marks = None;
            for (name, field) in fields {
                if name == "$row" {
                    marks = Some(field);
                } else {
                    object.insert(name, rendered(field, rows, docs));
                }
            }
            let marks = match marks {
                Some(Value::Array(marks)) => marks.as_slice(),
                Some(mark) => std::slice::from_ref(mark),
                None => &[],
            };
            let literal = object.get("_id").is_some();
            for (nth, at) in marks.iter().enumerate() {
                let Value::Float64(at) = at else { continue };
                let Some(at) = place(*at) else { continue };
                let (Some(row), Some(member)) = (rows.get(at), docs.get(at)) else {
                    continue;
                };
                let held = member.keys.as_ref().filter(|_| marks.len() > 1 || literal);
                let last = nth + 1 == marks.len();
                for (name, field) in row.iter() {
                    if held
                        .is_none_or(|keys| keys.binary_search_by(|key| (**key).cmp(name)).is_ok())
                        || last && marks.len() > 1 && object.get(name).is_none()
                    {
                        object.insert(name, field.clone());
                    }
                }
            }
            Value::Object(object)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| rendered(item, rows, docs))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// docs/spec/queries/pagination.yaml, Cursors; docs/spec/sync/pages.yaml, Stand
fn device(name: &str, ended: &str) -> Option<String> {
    let (sealed, stand) = cursor::hosted(ended)?;
    let at = match stand {
        None if name == "splitCursor" => Cursor::Unplaced {
            scope: None,
            sealed,
        },
        stand => Cursor::Copied {
            sealed,
            stand: stand.unwrap_or_default(),
        },
    };
    Some(at.encode())
}

/// docs/spec/queries/pagination.yaml, Cursors
fn cursored(value: &mut Value) {
    for name in ["continueCursor", "splitCursor"] {
        let Some(cursor) = value.get_mut(name) else {
            continue;
        };
        if let Some(at) = cursor.as_str().and_then(|ended| device(name, ended)) {
            *cursor = Value::String(at);
        }
    }
}

/// docs/spec/queries/pagination.yaml, Pin, Provisional
fn ended(copy: &Answer) -> Option<Box<str>> {
    let Body::Result { shape, .. } = &copy.page.body else {
        return None;
    };
    // docs/spec/queries/pagination.yaml, Provisional
    if done(copy) {
        return None;
    }
    let ended = shape.get("continueCursor")?.as_str()?;
    Some(device("continueCursor", ended).map_or_else(|| ended.into(), Into::into))
}

/// docs/spec/queries/pagination.yaml, Pin
fn done(copy: &Answer) -> bool {
    matches!(&copy.page.body, Body::Result { shape, .. }
        if matches!(shape.get("isDone"), Some(Value::Boolean(true))))
}

/// docs/spec/queries/pagination.yaml, Split
fn landed_split(copy: &Answer) -> Split {
    let Body::Result { shape, .. } = &copy.page.body else {
        return Split::default();
    };
    let text = |name: &str| shape.get(name).and_then(Value::as_str).map(str::to_owned);
    Split {
        status: text("pageStatus"),
        cursor: text("splitCursor"),
    }
}

/// docs/spec/queries/pagination.yaml, Pin
fn continued(answer: &CoreAnswer) -> Option<Box<str>> {
    let CoreAnswer::Returned { value } = answer else {
        return None;
    };
    let value = Value::decode(value).ok()?;
    value.get("continueCursor")?.as_str().map(Box::from)
}

/// docs/spec/files/reads.yaml, Local
fn localized(value: &mut Value, urls: &BTreeMap<Box<str>, Value>) {
    match value {
        Value::String(text) => {
            if let Some(url) = urls.get(text.as_str()) {
                *value = url.clone();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| localized(item, urls)),
        Value::Object(fields) => fields.values_mut().for_each(|field| localized(field, urls)),
        _ => {}
    }
}

/// docs/spec/queries/watches.yaml, Publish, Refused
fn answered(copy: &Answer, urls: &BTreeMap<Box<str>, Value>) -> CoreAnswer {
    match &copy.page.body {
        Body::Result { shape, docs, .. } => CoreAnswer::Returned {
            value: {
                let mut value = rendered(shape, &copy.rows, docs);
                cursored(&mut value);
                if !urls.is_empty() {
                    localized(&mut value, urls);
                }
                value.encode()
            },
        },
        Body::Failed(failure) => CoreAnswer::Threw {
            failure: binding::Failure {
                code: failure.code.as_deref().map(str::to_owned),
                refusal: failure.refusal.as_deref().map(str::to_owned),
                message: failure.message.to_string(),
                name: None,
                data: failure.data.clone(),
                path: None,
            },
        },
    }
}

impl Watches {
    pub(crate) fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            store,
            version: 0,
            watched: BTreeMap::new(),
            readers: Readers::default(),
            filed: Filed::default(),
            unreleased: BTreeSet::new(),
            parked: BTreeMap::new(),
            gated: BTreeSet::new(),
            online: false,
            directory: None,
            hidden: Hidden::default(),
            unrouted: Vec::new(),
            next_first: 0,
            #[cfg(feature = "counters")]
            examined: 0,
        }
    }

    /// docs/spec/files/reads.yaml, Local
    pub(crate) fn cache(&mut self, directory: Option<&str>) {
        self.directory = directory.map(Box::from);
    }

    /// docs/spec/sync/remote.yaml, Turn
    pub(crate) fn names(&mut self) -> &mut dyn storage::Namer {
        &mut self.readers
    }

    /// docs/spec/queries/watches.yaml, Online; docs/spec/sync/pages.yaml, Watch
    pub(crate) fn watch(
        &mut self,
        watch: Watch,
        provider: u32,
        request: Arc<CallRequest>,
        hosted: bool,
        live: &dyn Fn(QueryKey) -> bool,
        (outbox, broken, sealer): Sinks<'_>,
    ) -> Result<Option<remote::Command>, storage::StorageError> {
        if self.watched.contains_key(&watch) {
            return Ok(None);
        }
        let args = Value::decode(&request.args).ok();
        let shown = args.clone().unwrap_or(Value::Null);
        let query = hosted.then(|| QueryKey::of(&request.name, &shown, None));
        let (read, after) = self.paging(&request.name, shown, query)?;
        let stored = match query {
            Some(query) => {
                // docs/spec/sync/pages.yaml, Watch; docs/spec/mutations/online.yaml, Woken
                match self.online.then(|| self.shared(query)).flatten() {
                    None if !self.online || (live(query) && !self.late(query)) => {
                        self.store.pages().read(query)?.map(Arc::new)
                    }
                    shared => shared,
                }
            }
            None => None,
        };
        let end = stored.as_deref().and_then(ended);
        // docs/spec/runtime/kernel.yaml, Admitted
        let (stored, last) = if self.gated.contains(&provider) {
            (None, stored.map(|copy| (copy, None)))
        } else {
            (stored, None)
        };
        let state = match &stored {
            Some(copy) => State::Landed {
                copy: Arc::clone(copy),
                basis: Basis::Unrun,
                run: None,
                ahead: copy.stands,
                owes: None,
            },
            None => State::Unanswered {
                last,
                owes: query.is_none() || !self.online || unsettled(&self.store, args.as_ref()),
            },
        };
        let entry = Box::new(Watched {
            provider,
            request,
            args,
            query,
            read: Arc::clone(&read),
            after,
            end,
            run: 0,
            reads: ReadSet::empty(),
            state,
        });
        self.filed.file(watch, &entry);
        self.watched.insert(watch, entry);
        match stored {
            Some(copy)
                if self.unreleased.is_empty()
                    && !self.hidden.any()
                    && !copy.stands
                    && !self.store.keeps_own().unwrap_or(false) =>
            {
                self.show(watch, &copy, (outbox, broken, sealer));
            }
            Some(_) => self.overlay(watch),
            None => {}
        }
        Ok(query.map(|query| remote::Command::Watch {
            query,
            request: read,
            after,
        }))
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    fn edit<T>(&mut self, watch: Watch, change: impl FnOnce(&mut Watched) -> T) -> Option<T> {
        let entry = self.watched.get_mut(&watch)?;
        self.filed.unfile(watch, entry);
        let changed = change(entry);
        self.filed.file(watch, entry);
        Some(changed)
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn queried(&self, query: QueryKey) -> impl Iterator<Item = &Watched> {
        self.filed
            .under(Key::Query(query))
            .filter_map(|watch| self.watched.get(&watch).map(|watched| &**watched))
    }

    /// docs/spec/queries/watches.yaml, Late
    fn late(&self, query: QueryKey) -> bool {
        self.queried(query)
            .any(|watched| matches!(watched.state, State::Late { .. }))
    }

    /// docs/spec/sync/pages.yaml, Watch
    fn shared(&self, query: QueryKey) -> Option<Arc<Answer>> {
        self.queried(query)
            .find_map(|watched| match &watched.state {
                State::Landed { copy, .. } | State::Uninstalled { copy, .. } => {
                    Some(Arc::clone(copy))
                }
                State::Unanswered { last, .. } => last.as_ref().map(|(copy, _)| Arc::clone(copy)),
                State::Local { .. } | State::Late { .. } => None,
            })
    }

    /// docs/spec/queries/pagination.yaml, Paginated, Journal, Asked; docs/spec/sync/pages.yaml, Order
    fn paging(
        &self,
        path: &str,
        shown: Value,
        query: Option<QueryKey>,
    ) -> Result<(Arc<Request>, Option<QueryKey>), storage::StorageError> {
        let Some(opts) = shown.get("paginationOpts").and_then(Value::as_object) else {
            return Ok((
                Arc::new(Request {
                    path: path.into(),
                    args: shown,
                    paged: None,
                }),
                None,
            ));
        };
        let cursor = opts
            .get("cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let end = opts
            .get("endCursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut list = shown.clone();
        if let Some(Value::Object(opts)) = list.get_mut("paginationOpts") {
            for name in ["cursor", "endCursor", "numItems"] {
                opts.remove(name);
            }
        }
        let entry = QueryKey::of(path, &list, None);
        let mut args = shown;
        let mut position = 0;
        let mut after = None;
        if let Some(cursor) = cursor {
            let before = self.watched.values().find(|watched| {
                watched.end.as_deref() == Some(cursor.as_str())
                    && watched
                        .read
                        .paged
                        .as_ref()
                        .is_some_and(|paged| paged.entry == entry)
            });
            position = before
                .and_then(|watched| watched.read.paged.as_ref())
                .map_or(1, |paged| paged.position.saturating_add(1));
            match Cursor::decode(&cursor).and_then(Cursor::sealed) {
                Some(sealed) => opened(&mut args, "cursor", sealed),
                None => after = before.and_then(|watched| watched.query),
            }
        }
        if let Some(sealed) = end.and_then(|end| Cursor::decode(&end)?.sealed()) {
            opened(&mut args, "endCursor", sealed);
        }
        let journal = match query {
            Some(query) => self.store.pages().journal(query)?,
            None => None,
        };
        let paged = Some(Paged {
            entry,
            position,
            journal,
        });
        Ok((
            Arc::new(Request {
                path: path.into(),
                args,
                paged,
            }),
            after,
        ))
    }

    /// docs/spec/patterns.yaml, Held
    pub(crate) fn unwatch(
        &mut self,
        watch: Watch,
        (outbox, broken, sealer): Sinks<'_>,
    ) -> Option<remote::Command> {
        let gone = self.watched.remove(&watch)?;
        self.filed.unfile(watch, &gone);
        self.readers.delete(watch, &gone.reads);
        outbox.pay((&self.store, broken, sealer), watch);
        let query = gone.query?;
        let shared = self.filed.first(Key::Query(query)).is_some();
        (!shared).then_some(remote::Command::Unwatch { query })
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn request(&self, watch: Watch) -> Option<CallRequest> {
        self.watched
            .get(&watch)
            .map(|watched| (*watched.request).clone())
    }

    pub(crate) const fn sequence(&self) -> u64 {
        self.version
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    #[cfg(feature = "counters")]
    pub(crate) const fn printed(&self) -> (u64, u64) {
        self.readers.records.named()
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn at(&self) -> i64 {
        i64::try_from(self.version).unwrap_or(i64::MAX)
    }

    /// docs/spec/runtime/kernel.yaml, Watched, Reopened
    pub(crate) fn follow(&mut self, ended: &mut Self, emptied: bool) {
        self.version = ended.version;
        self.directory.clone_from(&ended.directory);
        if !emptied {
            self.unreleased = std::mem::take(&mut ended.unreleased);
            self.parked = std::mem::take(&mut ended.parked);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn gate(
        &mut self,
        provider: u32,
        admitted: bool,
        (outbox, broken, sealer): Sinks<'_>,
    ) {
        let changed = if admitted {
            self.gated.remove(&provider)
        } else {
            self.gated.insert(provider)
        };
        if !changed {
            return;
        }
        let watches: Vec<Watch> = self.filed.under(Key::Provider(provider)).collect();
        for watch in watches {
            if !admitted {
                self.withdraw(watch, (outbox, broken, sealer));
                continue;
            }
            let last = self.edit(watch, |entry| entry.state.take()).flatten();
            match last {
                Some((copy, mut run)) => {
                    // docs/spec/queries/watches.yaml, Stood
                    let stands = stood(&mut run, self.unreleased.first().copied());
                    let run = run.filter(|_| stands);
                    let shown = run.as_ref().map(|run| run.result.answer.clone());
                    let ahead = copy.stands;
                    self.restore(watch, copy, ahead, run);
                    if let Some(answer) = shown {
                        self.publish(watch, Some(answer), (outbox, broken, sealer));
                    }
                }
                None => self.overlay(watch),
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn views(&self, provider: u32) -> bool {
        !self.gated.contains(&provider)
    }

    /// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/queries/watches.yaml, Online
    fn restore(&mut self, watch: Watch, copy: Arc<Answer>, ahead: bool, run: Option<Run>) {
        self.edit(watch, |entry| {
            entry.state = State::Landed {
                copy,
                basis: Basis::Unrun,
                run,
                ahead,
                owes: Some(Over::Copy),
            };
        });
    }

    /// docs/spec/storage/end.md, Failed; docs/spec/sync/auth/switch.yaml, Ends
    pub(crate) fn emptied(
        &mut self,
        (left, entered): (&str, &str),
        (outbox, broken, sealer): Sinks<'_>,
    ) {
        let back = self.parked.remove(entered).unwrap_or_default();
        let owed = std::mem::replace(&mut self.unreleased, back);
        if !owed.is_empty() {
            self.parked.insert(left.to_owned(), owed);
        }
        self.cleared((outbox, broken, sealer));
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear; docs/spec/patterns.yaml, Subject
    pub(crate) fn cleared(&mut self, (outbox, broken, sealer): Sinks<'_>) -> u64 {
        let watches: Vec<Watch> = self.watched.keys().copied().collect();
        for watch in &watches {
            self.withdraw(*watch, (outbox, broken, sealer));
            self.edit(*watch, |entry| {
                entry.state.take();
                entry.end = None;
            });
        }
        watches.len() as u64
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    fn withdraw(&mut self, watch: Watch, (outbox, broken, sealer): Sinks<'_>) {
        let online = self.online;
        let Some(()) = self.edit(watch, |entry| {
            entry.run = entry.run.wrapping_add(1);
            let owes = entry.query.is_none() || !online;
            let held = std::mem::replace(&mut entry.state, State::Unanswered { last: None, owes });
            let last = match held {
                State::Landed { copy, run, .. } => Some((copy, run)),
                State::Late { copy, .. } | State::Uninstalled { copy, .. } => Some((copy, None)),
                State::Unanswered { last, .. } => last,
                State::Local { .. } => None,
            };
            entry.state = State::Unanswered { last, owes };
        }) else {
            return;
        };
        // docs/spec/runtime/kernel.yaml, Admitted
        self.publish(watch, None, (outbox, broken, sealer));
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn reread(&mut self, provider: Option<u32>) -> u64 {
        let rereads: Vec<Watch> = provider.map_or_else(
            || self.watched.keys().copied().collect(),
            |provider| self.filed.under(Key::Provider(provider)).collect(),
        );
        for watch in &rereads {
            self.unshown(*watch);
        }
        rereads.len() as u64
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/queries/watches.yaml, Stood
    pub(crate) fn unlocked(&mut self, watch: Watch, sinks: Sinks<'_>) {
        let held = self
            .watched
            .get(&watch)
            .and_then(|entry| match &entry.state {
                State::Landed { run: Some(run), .. } => Some(run.result.answer.clone()),
                State::Landed { .. }
                | State::Unanswered { .. }
                | State::Local { .. }
                | State::Late { .. }
                | State::Uninstalled { .. } => None,
            });
        if let Some(answer) = held {
            self.publish(watch, Some(answer), sinks);
        }
        self.unshown(watch);
    }

    /// docs/spec/fields/sealed.yaml, Served; docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn unshown(&mut self, watch: Watch) {
        let marked = self.edit(watch, |entry| {
            let State::Landed { basis, owes, .. } = &mut entry.state else {
                return false;
            };
            *basis = Basis::Unrun;
            *owes = Some(Over::Copy);
            true
        });
        if marked != Some(true) {
            self.overlay(watch);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/sync/pages.yaml, Watch;
    /// docs/spec/patterns.yaml, Held
    pub(crate) fn scoped(&mut self, watch: Watch, hosted: bool) -> Option<remote::Command> {
        let entry = self.watched.get(&watch)?;
        if entry.query.is_some() == hosted {
            return None;
        }
        let left = entry.query;
        let shown = entry.args.clone().unwrap_or(Value::Null);
        let query = hosted.then(|| QueryKey::of(&entry.request.name, &shown, None));
        let (request, after) = (Arc::clone(&entry.read), entry.after);
        self.edit(watch, |entry| {
            entry.state.take();
            entry.query = query;
        });
        if let Some(query) = query {
            return Some(remote::Command::Watch {
                query,
                request,
                after,
            });
        }
        let query = left?;
        let shared = self.filed.first(Key::Query(query)).is_some();
        (!shared).then_some(remote::Command::Unwatch { query })
    }

    /// docs/spec/sync/pages.yaml, Watch; docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn commands(&self) -> Vec<remote::Command> {
        let mut asked = BTreeSet::new();
        self.watched
            .values()
            .filter_map(|entry| {
                let query = entry.query.filter(|query| asked.insert(*query))?;
                Some(remote::Command::Watch {
                    query,
                    request: Arc::clone(&entry.read),
                    after: entry.after,
                })
            })
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn owing(&self) -> bool {
        self.filed.first(Key::Owes).is_some()
    }

    /// docs/spec/queries/watches.yaml, Holds, Rebuilt, Stood
    fn overlay(&mut self, watch: Watch) {
        let store = Arc::clone(&self.store);
        let first = self.unreleased.first().copied();
        let hidden = self.hidden.any();
        let online = self.online;
        self.edit(watch, |entry| match &mut entry.state {
            State::Landed {
                basis,
                run,
                ahead,
                owes,
                ..
            } => {
                // docs/spec/mutations/revisions.yaml, Own
                let owns = store.keeps_own().unwrap_or(false);
                let runs = *ahead || first.is_some() || owns || hidden;
                match basis {
                    Basis::Unrun if runs => *owes = Some(Over::Copy),
                    Basis::Awaited => *owes = Some(Over::Copy),
                    Basis::Barred if owns => *owes = Some(Over::Copy),
                    Basis::Reads(_) if runs => *owes = Some(Over::Store),
                    Basis::Unrun | Basis::Reads(_) | Basis::Barred => {
                        if !*ahead
                            && run
                                .as_ref()
                                .is_some_and(|run| first.is_none_or(|first| run.through < first))
                        {
                            *run = None;
                        }
                    }
                }
            }
            // docs/spec/queries/watches.yaml, Online, Reconnected
            State::Local { .. } | State::Unanswered { .. }
                if online && entry.query.is_some() && !unsettled(&store, entry.args.as_ref()) => {}
            State::Local { owes, .. } | State::Unanswered { owes, .. } => *owes = true,
            State::Uninstalled { .. } | State::Late { .. } => {}
        });
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn next(&mut self) -> Option<Due> {
        let watch = self.filed.first(Key::Owes)?;
        let over = self.edit(watch, |entry| {
            entry.run = entry.run.wrapping_add(1);
            entry.state.pop()
        })??;
        let entry = self.watched.get(&watch)?;
        // docs/spec/queries/pagination.yaml, Pin, Short, Provisional; docs/spec/runtime/dispatch.yaml, Pinned
        let ends = match (&entry.end, &entry.state) {
            (Some(end), State::Landed { .. }) => Ends::Copied(Arc::from(&**end)),
            (None, State::Landed { copy, .. }) if done(copy) => Ends::Range,
            (Some(end), State::Local { .. })
                if entry.read.paged.is_some()
                    && Cursor::decode(end).is_some_and(|at| !at.is_end()) =>
            {
                Ends::Copied(Arc::from(&**end))
            }
            (Some(_) | None, _) => Ends::Unpinned,
        };
        let mut pins = Pins {
            ends,
            ..Pins::default()
        };
        // docs/spec/queries/pagination.yaml, Split
        if let State::Landed { copy, .. } = &entry.state {
            pins.split = landed_split(copy);
        }
        Some(Due {
            watch,
            run: entry.run,
            request: Arc::clone(&entry.request),
            args: entry.args.clone(),
            pins,
            over,
        })
    }

    /// docs/spec/queries/watches.yaml, Holds, Rebuilt, Stood, Unreturned
    #[expect(
        clippy::too_many_lines,
        reason = "docs/spec/queries/watches.yaml, Holds"
    )]
    pub(crate) fn ran(
        &mut self,
        due: &Due,
        outcome: Option<(Done, Option<Value>, Reads)>,
        live: Option<&dyn Fn(QueryKey) -> bool>,
        (outbox, broken, sealer): Sinks<'_>,
    ) {
        let Some((done, _, reads)) = outcome else {
            return;
        };
        let query = self.watched.get(&due.watch).and_then(|entry| entry.query);
        let upgraded = self.upgraded(query, &reads, live);
        let Some(entry) = self.watched.get_mut(&due.watch) else {
            return;
        };
        if entry.run != due.run {
            return;
        }
        let mut set = reads.set.clone();
        self.readers.rerun(due.watch, &entry.reads, &mut set);
        entry.reads = set;
        if reads.waiting && due.over != Over::Learn {
            self.unfinished(due.watch, (outbox, broken, sealer));
            return;
        }
        let result = Arc::new(FunctionResult {
            answer: crate::runs::answer_of(done),
        });
        let through = self.unreleased.last().copied().unwrap_or_default();
        let first = self.unreleased.first().copied();
        // docs/spec/mutations/revisions.yaml, Own
        let own = (reads.set.rows())
            .any(|(table, id)| self.store.own_revision(table, id).unwrap_or(false));
        let store = Arc::clone(&self.store);
        let publish = self.edit(due.watch, |entry| match (&mut entry.state, due.over) {
            (
                State::Landed {
                    copy,
                    basis,
                    run,
                    ahead,
                    owes,
                },
                Over::Copy,
            ) => {
                // docs/spec/mutations/revisions.yaml, Own
                let stands = own && !kept_from(copy, &reads);
                let barred = !stands && (upgraded || forbids(copy, &reads));
                if barred {
                    *basis = Basis::Barred;
                } else {
                    *basis = Basis::Reads(Arc::new(reads.walked));
                }
                if stands {
                    Some(ran_shown(run, &result, through, own))
                } else if barred && stood(run, first) {
                    None
                } else if !barred && (*ahead || first.is_some()) {
                    *owes = Some(Over::Store);
                    None
                } else {
                    *run = None;
                    Some(Shown::Copy(Arc::clone(copy)))
                }
            }
            (
                State::Landed {
                    basis,
                    run,
                    copy,
                    ahead,
                    ..
                },
                Over::Store,
            ) => match basis {
                Basis::Reads(walked) => {
                    let kept = kept_from(copy, &reads);
                    Arc::make_mut(walked).join(reads.proved);
                    let runs = *ahead || first.is_some();
                    let within = reads
                        .walked
                        .within(walked, &mut |walk, first| alone(&store, walk, first));
                    let stands = runs && !upgraded && within.unwrap_or(false);
                    if stands || own && !kept {
                        Some(ran_shown(run, &result, through, own))
                    } else if stood(run, first) {
                        None
                    } else {
                        *run = None;
                        Some(Shown::Copy(Arc::clone(copy)))
                    }
                }
                Basis::Unrun | Basis::Barred | Basis::Awaited => None,
            },
            // docs/spec/queries/watches.yaml, Learned
            (State::Landed { basis, copy, .. }, Over::Learn) => {
                *basis = if reads.waiting || own || upgraded || forbids(copy, &reads) {
                    Basis::Awaited
                } else {
                    Basis::Reads(Arc::new(reads.walked))
                };
                None
            }
            (State::Local { .. }, _) if upgraded => {
                entry.state = State::Unanswered {
                    last: None,
                    owes: entry.state.owes_store(),
                };
                None
            }
            (State::Unanswered { .. }, _) if upgraded => None,
            (State::Local { .. } | State::Unanswered { .. }, _) => Some(localize(entry, result)),
            (State::Late { .. } | State::Uninstalled { .. }, _) => None,
        });
        let publish = publish.flatten();
        match publish {
            Some(Shown::Run(answer)) => {
                self.publish(due.watch, Some(answer), (outbox, broken, sealer));
            }
            Some(Shown::Copy(copy)) => self.show(due.watch, &copy, (outbox, broken, sealer)),
            None => {}
        }
    }

    /// docs/spec/queries/watches.yaml, Landed
    fn unfinished(&mut self, watch: Watch, (outbox, broken, sealer): Sinks<'_>) {
        let Some(entry) = self.watched.get(&watch) else {
            return;
        };
        if let State::Landed {
            copy, ahead: false, ..
        } = &entry.state
            && self.unreleased.is_empty()
        {
            let copy = Arc::clone(copy);
            self.show(watch, &copy, (outbox, broken, sealer));
            return;
        }
        self.edit(watch, |entry| match &mut entry.state {
            State::Landed { basis, run, .. } => {
                *basis = Basis::Awaited;
                *run = None;
            }
            State::Unanswered { .. } => {}
            State::Local { .. } | State::Late { .. } | State::Uninstalled { .. } => {
                entry.state = State::Unanswered {
                    last: None,
                    owes: entry.state.owes_store(),
                };
            }
        });
    }

    /// docs/spec/queries/watches.yaml, Landed
    pub(crate) fn landed(&mut self, landed: &Landed, (outbox, broken, sealer): Sinks<'_>) {
        // docs/spec/queries/watches.yaml, Landed
        let replaced: BTreeSet<QueryKey> =
            landed.answers.iter().map(|answer| answer.query).collect();
        self.released(&landed.released, &replaced, (outbox, broken, sealer));
        let stalled: BTreeSet<Watch> = landed
            .late
            .iter()
            .filter(|_| self.online)
            .flat_map(|query| self.filed.under(Key::Query(*query)))
            .collect();
        for answer in &landed.answers {
            let watches: Vec<Watch> = self.filed.under(Key::Query(answer.query)).collect();
            for watch in watches {
                let Some(entry) = self.watched.get_mut(&watch) else {
                    continue;
                };
                entry.end = ended(answer);
                if self.gated.contains(&entry.provider) {
                    self.edit(watch, |entry| {
                        let owes = entry.state.owes_store();
                        let run = entry.state.take().and_then(|(_, run)| run);
                        entry.state = State::Unanswered {
                            last: Some((Arc::clone(answer), run)),
                            owes,
                        };
                    });
                    continue;
                }
                if stalled.contains(&watch) {
                    self.edit(watch, |entry| {
                        entry.state = State::Late {
                            copy: Arc::clone(answer),
                            ahead: entry.state.ahead(),
                        };
                    });
                    continue;
                }
                self.land(watch, answer, answer.stands, (outbox, broken, sealer));
            }
        }
        for watch in stalled {
            let late = self.edit(watch, |entry| {
                let held = State::Unanswered {
                    last: None,
                    owes: false,
                };
                entry.state = match std::mem::replace(&mut entry.state, held) {
                    State::Landed { copy, ahead, .. }
                    | State::Late { copy, ahead }
                    | State::Uninstalled { copy, ahead, .. } => State::Late { copy, ahead },
                    other @ (State::Unanswered { .. } | State::Local { .. }) => other,
                };
                matches!(entry.state, State::Late { .. })
            });
            if late == Some(true) {
                outbox.owe(watch, self.version);
            }
        }
        self.changed(&landed.changed, (outbox, broken, sealer));
    }

    /// docs/spec/queries/watches.yaml, Landed
    fn land(
        &mut self,
        watch: Watch,
        copy: &Arc<Answer>,
        ahead: bool,
        (outbox, broken, sealer): Sinks<'_>,
    ) {
        let store = Arc::clone(&self.store);
        let released = self.unreleased.is_empty();
        let hidden = self.hidden.any();
        let Some(now) = self.edit(watch, |entry| {
            // docs/spec/sync/peers.yaml, Released
            let ahead = ahead || entry.state.ahead() && store.keeps_rooms().unwrap_or(true);
            let now = released && !ahead && !hidden && !store.keeps_own().unwrap_or(false);
            // docs/spec/queries/watches.yaml, Stood
            let held = State::Unanswered {
                last: None,
                owes: false,
            };
            let run = match std::mem::replace(&mut entry.state, held) {
                State::Landed { run, .. } if !now => run,
                _ => None,
            };
            entry.state = State::Landed {
                copy: Arc::clone(copy),
                basis: Basis::Unrun,
                run,
                ahead,
                owes: None,
            };
            now
        }) else {
            return;
        };
        if now {
            self.show(watch, copy, (outbox, broken, sealer));
        } else {
            self.overlay(watch);
        }
    }

    /// docs/spec/queries/watches.yaml, Holds
    pub(crate) fn changed(&mut self, changed: &Changed, (outbox, broken, sealer): Sinks<'_>) {
        let rows = changed.rows().map(|row| {
            let (table, id) = row.name();
            WatchedDoc {
                table: table.to_owned(),
                id: id.to_owned(),
                doc: None,
                fields: row.fields().map(<[String]>::to_vec),
            }
        });
        let files = changed.system().filter_map(|write| match write {
            System::File(id) => Some(system_row("_storage", id.to_owned())),
            System::Job(_) | System::Uploads | System::Mappings => None,
        });
        let change = WatchChange {
            tables: Vec::new(),
            rows: rows.chain(files).collect(),
        };
        if change.rows.is_empty() {
            return;
        }
        self.moved(&change);
        self.fetch((outbox, broken, sealer));
    }

    /// docs/spec/queries/watches.yaml, Holds
    pub(crate) fn moved(&mut self, change: &WatchChange) -> u64 {
        self.reached(change, false)
    }

    /// docs/spec/queries/watches.yaml, Holds
    fn reached(&mut self, change: &WatchChange, beyond: bool) -> u64 {
        if change.rows.is_empty() && change.tables.is_empty() {
            return self.version;
        }
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        self.readers.reach(change, &mut hit);
        // docs/spec/files/reads.yaml, Uninstalled
        let stored = change.tables.iter().any(|table| table == "_storage")
            || change.rows.iter().any(|row| row.table == "_storage");
        if stored {
            let uninstalled: Vec<Watch> = self.filed.under(Key::Uninstalled).collect();
            #[cfg(feature = "counters")]
            {
                self.examined += uninstalled.len() as u64;
            }
            for watch in uninstalled {
                self.edit(watch, |entry| {
                    if let State::Uninstalled { stored, .. } = &mut entry.state {
                        *stored = true;
                    }
                });
            }
        }
        hit.extend(self.filed.under(Key::Unrun));
        #[cfg(feature = "counters")]
        {
            self.examined += hit.len() as u64;
        }
        self.version += 1;
        for watch in hit {
            // docs/spec/queries/watches.yaml, Holds
            if beyond {
                self.edit(watch, |entry| {
                    if let State::Landed { ahead, .. } | State::Uninstalled { ahead, .. } =
                        &mut entry.state
                    {
                        *ahead = true;
                    }
                });
            }
            self.overlay(watch);
        }
        self.version
    }

    /// docs/spec/sync/hosted.yaml, Logs
    pub(crate) fn holders(&self, key: &str) -> impl Iterator<Item = Watch> + use<'_> {
        value::Hex::array(key)
            .into_iter()
            .flat_map(|digest| self.filed.under(Key::Query(QueryKey::from_digest(digest))))
    }

    /// docs/spec/sync/peers.yaml, Committed; docs/spec/queries/watches.yaml, Rerun
    pub(crate) fn rendered(
        &mut self,
        rows: &[(String, String)],
        store: &EmbeddedStore,
        broken: &mut Broken,
    ) {
        if rows.is_empty() {
            return;
        }
        let mut change = Self::named(rows);
        let images = crate::broken::stepped(store, |step| {
            (rows.iter())
                .map(|(table, id)| {
                    crate::handlers::ids::at(step, table, id, |doc| step.documents().image(doc))
                })
                .collect::<Result<Vec<_>, _>>()
        });
        match images {
            Ok(images) => {
                for (row, doc) in change.rows.iter_mut().zip(images) {
                    row.doc = doc;
                }
            }
            Err(error) => broken.fail(error.into()),
        }
        self.reached(&change, true);
    }

    /// docs/spec/sync/peers.yaml, Committed
    pub(crate) fn placed(&mut self, rows: &[(String, String)]) {
        self.reached(&Self::named(rows), true);
    }

    fn named(rows: &[(String, String)]) -> WatchChange {
        WatchChange {
            tables: Vec::new(),
            rows: rows
                .iter()
                .map(|(table, id)| WatchedDoc {
                    table: table.clone(),
                    id: id.clone(),
                    doc: None,
                    fields: None,
                })
                .collect(),
        }
    }

    /// docs/spec/sync/link.yaml, Ticked; docs/spec/files/hosted.yaml, Leaves
    pub(crate) fn remote(
        &mut self,
        tick: &remote::RemoteTick,
        stored: bool,
        (outbox, broken, sealer): Sinks<'_>,
    ) -> u64 {
        let mut change = WatchChange {
            tables: Vec::new(),
            rows: Vec::new(),
        };
        if stored {
            change.tables.push("_storage".to_owned());
        }
        let mut row = |table: &str, id: &str, fields: Option<Vec<String>>| {
            change.rows.push(WatchedDoc {
                table: table.to_owned(),
                id: id.to_owned(),
                doc: None,
                fields,
            });
        };
        for event in &tick.events {
            match event {
                remote::TickEvent::Row(changed) => row(
                    &changed.table,
                    &changed.id,
                    (!changed.fields.is_empty()).then(|| changed.fields.clone()),
                ),
                remote::TickEvent::Kept(kept)
                | remote::TickEvent::Landed(kept)
                | remote::TickEvent::Paged(kept) => {
                    row(&kept.table, &kept.document_id, None);
                }
                remote::TickEvent::Revision(revision, _) => {
                    row(&revision.table, &revision.local_document_id, None);
                    // docs/spec/mutations/revisions.yaml, Own
                    change.tables.push(storage::REVISIONS.to_owned());
                }
                remote::TickEvent::Settlement(settlement) => {
                    for (table, minted, hosted) in &settlement.mapped {
                        row(table, minted, None);
                        row(table, hosted, None);
                    }
                }
                remote::TickEvent::Diagnostic(_) | remote::TickEvent::PushError(_) => {}
            }
        }
        let at = self.moved(&change);
        self.fetch((outbox, broken, sealer));
        at
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn hide(&mut self, writes: BTreeMap<String, BTreeSet<String>>) {
        let shown = self.hidden.replace(writes);
        self.rerun(&shown);
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn replied(&mut self, mutation: &str, outcome: (bool, Option<i64>)) {
        let shown = self.hidden.replied(mutation, outcome);
        self.rerun(&shown);
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn paced(&mut self, paced: (bool, Option<i64>)) {
        let shown = self.hidden.paced(paced);
        self.rerun(&shown);
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn hiding(&self) -> bool {
        self.hidden.any()
    }

    /// docs/spec/storage/outbox.md, Hidden
    fn rerun(&mut self, tables: &BTreeSet<String>) {
        let watches: BTreeSet<Watch> = tables
            .iter()
            .filter_map(|table| self.readers.table(table))
            .flatten()
            .copied()
            .collect();
        for watch in watches {
            self.edit(watch, |entry| {
                if let State::Landed { basis, .. } = &mut entry.state {
                    *basis = Basis::Awaited;
                }
            });
            self.overlay(watch);
        }
    }

    /// docs/spec/queries/watches.yaml, Stood
    pub(crate) fn committed(&mut self, commit: CommitSeq) {
        self.unreleased.insert(commit);
    }

    /// docs/spec/queries/watches.yaml, Stood
    pub(crate) fn released(
        &mut self,
        released: &Released,
        replaced: &BTreeSet<QueryKey>,
        (outbox, broken, sealer): Sinks<'_>,
    ) {
        if released.writes.is_empty() {
            return;
        }
        for write in &released.writes {
            self.unreleased.remove(write);
        }
        let first = self.unreleased.first().copied();
        let ran: Vec<Watch> = self.filed.under(Key::Ran).collect();
        for watch in ran {
            let shown = self.edit(watch, |entry| {
                if let State::Landed {
                    copy,
                    run,
                    ahead,
                    owes,
                    ..
                } = &mut entry.state
                    && run.as_ref().is_some_and(|run| {
                        !run.own && first.is_none_or(|first| run.through < first)
                    })
                {
                    // docs/spec/queries/watches.yaml, Stood
                    if *ahead {
                        *owes = Some(Over::Copy);
                        return None;
                    }
                    *run = None;
                    if entry.query.is_none_or(|query| !replaced.contains(&query)) {
                        return Some(Arc::clone(copy));
                    }
                }
                None
            });
            if let Some(copy) = shown.flatten() {
                self.show(watch, &copy, (outbox, broken, sealer));
            }
        }
    }

    /// docs/spec/queries/watches.yaml, Reconnected
    pub(crate) fn online(&mut self, online: bool) {
        self.online = online;
        let watches: Vec<Watch> = self.watched.keys().copied().collect();
        if !online {
            // docs/spec/queries/watches.yaml, Online, Late
            let store = Arc::clone(&self.store);
            for watch in watches {
                let gated = self
                    .watched
                    .get(&watch)
                    .is_some_and(|entry| self.gated.contains(&entry.provider));
                let restored = self.edit(watch, |entry| match (&mut entry.state, entry.query) {
                    (State::Late { copy, .. }, _) => Some((Arc::clone(copy), true)),
                    (State::Unanswered { last, owes }, Some(query)) => {
                        let Ok(Some(copy)) = store.pages().read(query) else {
                            *owes = true;
                            return None;
                        };
                        entry.end = ended(&copy);
                        if gated {
                            let run = last.take().and_then(|(_, run)| run);
                            *last = Some((Arc::new(copy), run));
                            None
                        } else {
                            let ahead = copy.stands;
                            Some((Arc::new(copy), ahead))
                        }
                    }
                    (State::Local { .. } | State::Landed { .. } | State::Uninstalled { .. }, _)
                    | (State::Unanswered { .. }, None) => None,
                });
                if let Some((copy, ahead)) = restored.flatten() {
                    self.restore(watch, copy, ahead, None);
                }
            }
            // docs/spec/storage/outbox.md, Hidden
            let shown = self
                .watched
                .values()
                .flat_map(|entry| readers::tables(&entry.reads));
            let shown = shown.map(str::to_owned).collect();
            if self.hidden.any() {
                self.rerun(&shown);
            }
            return;
        }
        let store = Arc::clone(&self.store);
        for watch in watches {
            self.edit(watch, |entry| {
                if entry.query.is_none() || unsettled(&store, entry.args.as_ref()) {
                    return;
                }
                match &mut entry.state {
                    State::Local { result, .. } if !result.returned() => {
                        entry.state = State::Unanswered {
                            last: None,
                            owes: false,
                        };
                    }
                    State::Local { owes, .. } | State::Unanswered { owes, .. } => *owes = false,
                    State::Landed { .. } | State::Late { .. } | State::Uninstalled { .. } => {}
                }
            });
        }
    }

    /// docs/spec/queries/watches.yaml, Upgraded
    fn upgraded(
        &self,
        query: Option<QueryKey>,
        reads: &Reads,
        live: Option<&dyn Fn(QueryKey) -> bool>,
    ) -> bool {
        match (live, query) {
            (Some(live), Some(_)) => {
                let rows: Vec<(&str, &str)> = reads.set.rows().collect();
                !rows.is_empty()
                    && match crate::handlers::ids::docs(rows, &|table, id| {
                        self.store.ids().within(table, id)
                    })
                    .and_then(|docs| self.store.pages().dormant(&docs, live))
                    {
                        Ok(dormant) => !dormant.is_empty(),
                        Err(_) => true,
                    }
            }
            (None, _) | (_, None) => false,
        }
    }

    /// docs/spec/files/reads.yaml, Uninstalled
    pub(crate) fn fetch(&mut self, (outbox, broken, sealer): Sinks<'_>) {
        let stored: Vec<Watch> = self.filed.under(Key::Stored).collect();
        for watch in stored {
            if let Some(entry) = self.watched.get(&watch)
                && let State::Uninstalled { copy, ahead, .. } = &entry.state
            {
                let (copy, ahead) = (Arc::clone(copy), *ahead);
                self.land(watch, &copy, ahead, (outbox, broken, sealer));
            }
        }
    }

    /// docs/spec/files/reads.yaml, Local, Uninstalled
    fn show(&mut self, watch: Watch, copy: &Arc<Answer>, (outbox, broken, sealer): Sinks<'_>) {
        let urls = if copy.files.is_empty() {
            Some(BTreeMap::new())
        } else {
            self.served(copy, sealer)
        };
        match urls {
            Some(urls) => {
                self.publish(watch, Some(answered(copy, &urls)), (outbox, broken, sealer));
                // docs/spec/queries/watches.yaml, Learned
                self.edit(watch, |entry| {
                    if let State::Landed {
                        basis: Basis::Unrun,
                        owes,
                        ..
                    } = &mut entry.state
                        && watch & FIRST == 0
                    {
                        owes.get_or_insert(Over::Learn);
                    }
                });
            }
            None => {
                self.edit(watch, |entry| {
                    let ahead = match &entry.state {
                        State::Landed { .. } | State::Late { .. } | State::Uninstalled { .. } => {
                            entry.state.ahead()
                        }
                        State::Unanswered { .. } | State::Local { .. } => copy.stands,
                    };
                    entry.state = State::Uninstalled {
                        copy: Arc::clone(copy),
                        ahead,
                        stored: false,
                    };
                });
            }
        }
    }

    /// docs/spec/files/reads.yaml, Local, Uninstalled; docs/spec/fields/sealed.yaml, Served
    fn served(&self, copy: &Answer, sealer: &mut Sealer) -> Option<BTreeMap<Box<str>, Value>> {
        let directory = self.directory.as_deref();
        let mut urls = BTreeMap::new();
        let mut installed = true;
        let stepped = self.store.step(&mut |step| {
            for served in &copy.files {
                let metadata = step.files().read(&served.local)?;
                let url = match metadata.filter(storage::FileMetadata::held) {
                    Some(metadata) => match sealer.opening(step, &metadata) {
                        Ok(opening) => {
                            device_url(step, directory, &metadata, opening).unwrap_or(Value::Null)
                        }
                        Err(Unread::Refused(_)) => Value::Null,
                        Err(Unread::Unloaded) => {
                            installed = false;
                            continue;
                        }
                    },
                    None if gone(step, value::RowId::decode(&served.local)).unwrap_or(false) => {
                        Value::Null
                    }
                    None => {
                        installed = false;
                        continue;
                    }
                };
                urls.insert(served.url.clone(), url);
            }
            Ok(())
        });
        (stepped.is_ok() && installed).then_some(urls)
    }

    fn publish(
        &mut self,
        watch: Watch,
        answer: Option<CoreAnswer>,
        (outbox, broken, sealer): Sinks<'_>,
    ) {
        // docs/spec/storage/outbox.md, Hidden
        if answer.is_some()
            && self.online
            && self
                .watched
                .get(&watch)
                .is_some_and(|entry| self.hidden.hides(readers::tables(&entry.reads)))
        {
            return;
        }
        self.version += 1;
        let at = i64::try_from(self.version).unwrap_or(i64::MAX);
        outbox.answer(
            (&self.store, broken, sealer),
            watch,
            (Some((at, answer)), false),
        );
    }
}
