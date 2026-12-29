//! docs/spec/sync/pages.yaml, Watch, Restated, Order

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use storage::landing::{ReadAnswer, Reply};
use storage::page::{Answer, Body, Failure, Landed, Paged, Request};
use storage::{Answered, CommitSeq};
use value::{QueryKey, Time, Version};

use super::held::Brought;
use super::identity;
use crate::codec::Object;
use crate::config::RemoteFunction;
use crate::error::Said;
use crate::held::Page;
use crate::queue::Queue;
use crate::reads::decode;
use crate::sync::{ConvexError, FunctionResult, QueryId, Read, SyncClient, Value};
use crate::{RemoteError, RemoteResult};

/// docs/spec/sync/pages.yaml, Abreast
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub table: Box<str>,
    pub row: Box<str>,
    pub name: Box<str>,
    pub version: Option<crate::held::Version>,
    /// docs/spec/fields/log.yaml, Reseeded
    pub adopted: bool,
    pub pair: Option<Page>,
}

impl Text {
    fn key(&self) -> (&str, &str, &str) {
        (&self.table, &self.row, &self.name)
    }
}

/// docs/spec/queries/watches.yaml, Named; docs/spec/sync/pages.yaml, Abreast
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Named {
    pub writer: Option<String>,
    pub members: Vec<String>,
    pub texts: Vec<Text>,
    sorted: Vec<u32>,
}

impl Named {
    #[must_use]
    pub fn new(writer: Option<String>, members: Vec<String>, texts: Vec<Text>) -> Self {
        let mut sorted: Vec<u32> = (0..u32::try_from(texts.len()).unwrap_or(u32::MAX)).collect();
        sorted.sort_unstable_by_key(|at| texts.get(*at as usize).map(Text::key));
        Self {
            writer,
            members,
            texts,
            sorted,
        }
    }

    /// docs/spec/sync/pages.yaml, Abreast
    #[must_use]
    pub fn text(&self, table: &str, row: &str, name: &str) -> Option<&Text> {
        let at = self
            .sorted
            .binary_search_by(|at| {
                self.texts
                    .get(*at as usize)
                    .map(Text::key)
                    .cmp(&Some((table, row, name)))
            })
            .ok()?;
        self.texts.get(*self.sorted.get(at)? as usize)
    }

    /// docs/spec/sync/pages.yaml, Restated
    #[must_use]
    pub fn serves(&self, now: &Self) -> bool {
        self.writer == now.writer
            && self.texts.len() == now.texts.len()
            && now
                .members
                .iter()
                .all(|member| self.members.binary_search(member).is_ok())
            && now.texts.iter().all(|held| {
                self.text(&held.table, &held.row, &held.name)
                    .is_some_and(|named| {
                        (named.pair.is_none() || held.pair.is_some())
                            && match (held.version, named.version) {
                                (None, None) => true,
                                (Some(at), Some(since)) => {
                                    (at == since && held.adopted == named.adopted)
                                        || (!held.adopted
                                            && !named.adopted
                                            && since.counter <= at.counter)
                                }
                                _ => false,
                            }
                    })
            })
    }

    /// docs/spec/sync/pages.yaml, Abreast
    fn value(&self) -> Value {
        let texts = self
            .texts
            .iter()
            .map(|text| {
                let mut named = Object::default()
                    .text("table", &text.table)
                    .text("rowId", &text.row)
                    .text("name", &text.name);
                if let Some(version) = text.version {
                    named = named.value("version", crate::push::version(version));
                }
                if text.adopted {
                    named = named.value("adopted", Value::Boolean(true));
                }
                if let Some(pair) = text.pair {
                    let mut row =
                        Object::default().text("digest", &format!("{:032x}", pair.digest));
                    if let Some(version) = pair.row {
                        row = row.value("version", crate::push::version(version));
                    }
                    named = named.value("row", row.finish());
                }
                named.finish()
            })
            .collect();
        let members = self
            .members
            .iter()
            .map(|member| Value::String(member.clone()))
            .collect();
        let mut named = Object::default()
            .value("members", Value::Array(members))
            .value("texts", Value::Array(texts));
        if let Some(writer) = &self.writer {
            named = named.text("writer", writer);
        }
        named.finish()
    }
}

/// docs/spec/sync/driver.yaml, Heard
pub(crate) type Seat = super::held::Row;

/// docs/spec/sync/driver.yaml, Heard; docs/spec/sync/pages.yaml, Closed
#[derive(Debug, Default)]
pub(crate) struct Seats {
    pages: BTreeMap<QueryKey, Vec<Seat>>,
    rows: BTreeMap<Seat, BTreeSet<QueryKey>>,
    /// docs/spec/fields/sequencer.yaml, Lag
    turned: Vec<Seat>,
    /// docs/spec/sync/pages.yaml, Abreast
    writer: Option<sequence::Writer>,
    /// docs/spec/sync/pages.yaml, Abreast
    texts: BTreeMap<Seat, Vec<Told>>,
    /// docs/spec/sync/pages.yaml, Abreast
    renamed: BTreeSet<QueryKey>,
    /// docs/spec/sync/pages.yaml, Abreast
    landings: u64,
    /// docs/spec/sync/pages.yaml, Brought
    unlanded: BTreeSet<QueryKey>,
    /// docs/spec/sync/pages.yaml, Restated
    outweighed: BTreeSet<QueryKey>,
    /// docs/spec/sync/remote.yaml, Transited
    unanswered: BTreeSet<QueryKey>,
    /// docs/spec/queries/watches.yaml, Late
    stranded: BTreeSet<QueryKey>,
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
    fn seat(&mut self, query: QueryKey, mut rows: Vec<Seat>) {
        rows.sort_unstable();
        rows.dedup();
        let was = self.pages.remove(&query).unwrap_or_default();
        for row in &rows {
            if was.binary_search(row).is_ok() {
                continue;
            }
            let pages = self.rows.entry(Arc::clone(row)).or_default();
            if pages.is_empty() {
                self.turned.push(Arc::clone(row));
            }
            pages.insert(query);
            if self.texts.contains_key(row) {
                self.renamed.insert(query);
            }
        }
        for row in was {
            if rows.binary_search(&row).is_err() {
                self.leave(row, query);
            }
        }
        if !rows.is_empty() {
            self.pages.insert(query, rows);
        }
    }

    fn unseat(&mut self, query: QueryKey) {
        for row in self.pages.remove(&query).into_iter().flatten() {
            self.leave(row, query);
        }
        self.renamed.remove(&query);
        self.unlanded.remove(&query);
        self.outweighed.remove(&query);
        self.unanswered.remove(&query);
        self.stranded.remove(&query);
    }

    fn leave(&mut self, row: Seat, query: QueryKey) {
        if let Some(pages) = self.rows.get_mut(&row) {
            pages.remove(&query);
            if pages.is_empty() {
                self.rows.remove(&row);
                self.turned.push(row);
            }
        }
    }

    /// docs/spec/fields/log.yaml, Unshown
    pub(crate) fn answered(&self) -> bool {
        self.unanswered.is_empty() && self.renamed.is_empty()
    }

    /// docs/spec/sync/driver.yaml, Heard
    #[must_use]
    pub(crate) fn holds(&self, row: &Seat) -> bool {
        self.rows.contains_key(row)
    }

    /// docs/spec/sync/driver.yaml, Heard; docs/spec/fields/sequencer.yaml, Lag
    pub(crate) fn turned(&self) -> &[Seat] {
        &self.turned
    }

    /// docs/spec/sync/remote.yaml, Turn
    pub(crate) fn land_turned(&mut self) {
        self.turned.clear();
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn write(&mut self, writer: sequence::Writer) {
        if self.writer != Some(writer) {
            self.writer = Some(writer);
            self.renamed.extend(self.pages.keys().copied());
        }
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn name(&mut self, row: &Seat, text: Text, members: Vec<String>) {
        let told = self.texts.entry(Arc::clone(row)).or_default();
        let held = told.iter_mut().find(|told| told.text.name == text.name);
        if held
            .as_ref()
            .is_some_and(|told| told.text == text && told.members == members)
        {
            return;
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
            .extend(self.rows.get(row).into_iter().flatten().copied());
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn unname(&mut self, row: &Seat, name: &str) {
        let Some(told) = self.texts.get_mut(row) else {
            return;
        };
        let named = told.len();
        told.retain(|told| *told.text.name != *name);
        if told.len() < named {
            self.renamed
                .extend(self.rows.get(row).into_iter().flatten().copied());
        }
        if told.is_empty() {
            self.texts.remove(row);
        }
    }

    /// docs/spec/sync/pages.yaml, Restated
    pub(crate) fn brought(&mut self, row: &Seat, name: &str) {
        let told = self
            .texts
            .get_mut(row)
            .and_then(|told| told.iter_mut().find(|told| *told.text.name == *name));
        if let Some(told) = told {
            self.landings += 1;
            told.landed = self.landings;
        }
    }

    /// docs/spec/sync/pages.yaml, Abreast
    fn named(&self, query: QueryKey) -> Option<Arc<Named>> {
        let writer = self.writer?;
        let mut told: Vec<&Told> = self
            .pages
            .get(&query)
            .into_iter()
            .flatten()
            .filter_map(|row| self.texts.get(row))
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

    /// docs/spec/sync/pages.yaml, Brought
    pub(crate) fn strand(&mut self, row: &Seat) {
        for &query in self.rows.get(row).into_iter().flatten() {
            self.unlanded.insert(query);
            self.renamed.insert(query);
            self.stranded.insert(query);
        }
    }

    /// docs/spec/sync/pages.yaml, Restated
    pub(crate) fn outweigh(&mut self, row: &Seat) {
        for &query in self.rows.get(row).into_iter().flatten() {
            self.outweighed.insert(query);
        }
    }

    /// docs/spec/sync/remote.yaml, Transited
    #[must_use]
    pub(crate) fn stands(&self, row: &Seat) -> bool {
        self.rows.get(row).is_some_and(|pages| {
            pages
                .iter()
                .all(|query| !self.unanswered.contains(query) && !self.renamed.contains(query))
        })
    }
}

/// docs/spec/sync/pages.yaml, Watch
pub(crate) struct Reads {
    queries: BTreeMap<QueryKey, Query>,
    by_wire: BTreeMap<QueryId, QueryKey>,
    /// docs/spec/sync/pages.yaml, Restated
    held: Queue<(QueryId, Read)>,
    /// docs/spec/sync/driver.yaml, Heard
    pub(crate) seats: Seats,
    /// docs/spec/runtime/kernel.yaml, Mapped
    unsettled: BTreeSet<(CommitSeq, QueryKey)>,
    /// docs/spec/sync/peers.yaml, Switched
    link: u32,
}

struct Query {
    request: Arc<Request>,
    holder: Holder,
    state: Subscription,
    /// docs/spec/sync/pages.yaml, Restated
    subscribed: crate::Subscribed,
    /// docs/spec/sync/peers.yaml, Answered
    landed: Option<u32>,
}

/// docs/spec/mutations/online.yaml, Roused
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holder {
    App,
    Woken,
}

enum Subscription {
    /// docs/spec/runtime/kernel.yaml, Mapped
    Unsettled {
        push: CommitSeq,
        /// docs/spec/sync/pages.yaml, Order
        after: Option<QueryKey>,
    },
    /// docs/spec/sync/pages.yaml, Order
    Behind { after: QueryKey },
    /// docs/spec/mutations/online.yaml, Woken
    Asked {
        wire: QueryId,
        named: Option<Arc<Named>>,
    },
    Open {
        wire: QueryId,
        named: Option<Arc<Named>>,
    },
    /// docs/spec/sync/pages.yaml, Restated
    Restated {
        wire: QueryId,
        named: Option<Arc<Named>>,
    },
}

impl Subscription {
    const fn wire(&self) -> Option<QueryId> {
        match self {
            Self::Unsettled { .. } | Self::Behind { .. } => None,
            Self::Asked { wire, .. } | Self::Open { wire, .. } | Self::Restated { wire, .. } => {
                Some(*wire)
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Abreast
    fn named(&self) -> Option<&Named> {
        match self {
            Self::Unsettled { .. } | Self::Behind { .. } => None,
            Self::Asked { named, .. } | Self::Open { named, .. } | Self::Restated { named, .. } => {
                named.as_deref()
            }
        }
    }
}

/// docs/spec/sync/pages.yaml, Order
type Behind = (QueryKey, Vec<(String, String)>);

/// docs/spec/sync/peers.yaml, Scope
pub(crate) type Scoper<'a> = &'a dyn Fn(QueryKey) -> RemoteResult<Vec<(String, String)>>;

/// docs/spec/sync/peers.yaml, Scope
fn named(store: &storage::Step<'_>, query: QueryKey) -> RemoteResult<Vec<(String, String)>> {
    (store.pages().scoped(query)?.into_iter())
        .map(|doc| Ok(store.writes().names(doc)?))
        .collect()
}

/// docs/spec/sync/peers.yaml, Scope
pub(crate) fn scoped(
    store: &crate::store::Store,
    query: QueryKey,
) -> RemoteResult<Vec<(String, String)>> {
    store.step(crate::store::Access::Partition, |step| named(step, query))
}

/// docs/spec/sync/pages.yaml, Transport
fn asked(
    client: &mut SyncClient,
    request: &Request,
    (named, scoped): (Option<&Named>, &[(String, String)]),
) -> RemoteResult<QueryId> {
    let mut read = Object::default().text("contract", storage::CURRENT_WIRE_CONTRACT_ID);
    // docs/spec/sync/peers.yaml, Scope
    if !scoped.is_empty() {
        let rows = scoped
            .iter()
            .map(|(table, row)| {
                Object::default()
                    .text("table", table)
                    .text("rowId", row)
                    .finish()
            })
            .collect();
        read = read.value("scoped", Value::Array(rows));
    }
    if let Some(named) = named {
        read = read.value("named", named.value());
    }
    let Value::Object(args) = &request.args else {
        return Err(RemoteError::protocol("a page's arguments are no object"));
    };
    let path = RemoteFunction::parse(&format!("{}/{}", storage::WIRE_READ_MODULE, request.path))?;
    let args = ::value::Object::from([
        (storage::WIRE_READ_ARGUMENT.to_owned(), read.finish()),
        (
            storage::WIRE_READ_ARGS.to_owned(),
            Value::Object(args.clone()),
        ),
    ]);
    let journal = request
        .paged
        .as_ref()
        .and_then(|paged| paged.journal.as_deref().map(str::to_owned));
    Ok(client.watch(path.into_udf_path(), SyncClient::serialize(args), journal))
}

/// docs/spec/sync/replication.yaml, Answers
fn result(message: &str, data: Option<&Value>) -> FunctionResult {
    match data {
        Some(data) => FunctionResult::ConvexError(ConvexError {
            message: message.to_owned(),
            data: data.clone(),
        }),
        None => FunctionResult::ErrorMessage(message.to_owned()),
    }
}

/// docs/spec/sync/replication.yaml, Answers, Mismatch
#[cold]
#[optimize(size)]
#[inline(never)]
fn ended(result: &FunctionResult) -> Option<RemoteError> {
    if let FunctionResult::ErrorMessage(message) = result
        && message.contains("Could not find public function")
    {
        return Some(RemoteError::mismatch(
            format!(
                "{} serves no read this build places: {message}",
                storage::WIRE_READ_MODULE
            ),
            Said::Refusal,
        ));
    }
    identity::contract_failure(storage::WIRE_READ_MODULE, result)
}

/// docs/spec/queries/watches.yaml, Refused; docs/spec/sync/replication.yaml, Answers
fn failed(result: &FunctionResult) -> ReadAnswer<'static> {
    let (message, code, refusal, data) = identity::failure_parts(result);
    ReadAnswer::Refused(Failure {
        message: message.into(),
        code: code.map(Into::into),
        refusal: refusal.map(Into::into),
        data,
    })
}

/// docs/spec/sync/pages.yaml, Order, Stand
fn sealed(answer: &Answer) -> Option<String> {
    let Body::Result { shape, .. } = &answer.page.body else {
        return None;
    };
    let ended = shape.get("continueCursor")?.as_str()?;
    let sealed = storage::json::object(ended)
        .ok()
        .and_then(|body| storage::json::value(body.get("e")?.get()).ok());
    match sealed {
        Some(Value::String(sealed)) => Some(sealed),
        Some(_) => None,
        None => Some(ended.to_owned()),
    }
}

/// docs/spec/queries/watches.yaml, `StoreRefused`
#[cold]
#[optimize(size)]
#[inline(never)]
fn undecoded(error: &RemoteError) -> ReadAnswer<'static> {
    ReadAnswer::Refused(Failure {
        message: error.to_string().into(),
        code: Some(error.code().into()),
        refusal: None,
        data: None,
    })
}

impl Query {
    /// docs/spec/queries/pagination.yaml, Journal
    fn journal(&mut self, client: &SyncClient) {
        let (Some(wire), Some(paged)) = (self.state.wire(), &self.request.paged) else {
            return;
        };
        let journal = client.journal(wire).map(Box::from);
        if journal != paged.journal {
            let mut request = (*self.request).clone();
            request.paged = Some(Paged {
                journal,
                ..paged.clone()
            });
            self.request = Arc::new(request);
        }
    }
}

impl Default for Reads {
    fn default() -> Self {
        Self {
            queries: BTreeMap::new(),
            by_wire: BTreeMap::new(),
            held: Queue::new(),
            seats: Seats::default(),
            unsettled: BTreeSet::new(),
            link: 0,
        }
    }
}

impl Reads {
    /// docs/spec/sync/replication.yaml, Answers; docs/spec/mutations/online.yaml, Retired
    fn ends(&self, answers: &BTreeMap<QueryKey, &Read>) -> RemoteResult<()> {
        for (query, read) in answers {
            if let Read::Failed { message, data } = read
                && self
                    .queries
                    .get(query)
                    .is_some_and(|held| held.holder == Holder::App)
                && let Some(error) = ended(&result(message, data.as_ref()))
            {
                return Err(error);
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Watch, Order
    pub(crate) fn watch(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
        query: QueryKey,
        request: Arc<Request>,
        (after, unsettled): (Option<QueryKey>, Option<CommitSeq>),
    ) -> RemoteResult<()> {
        self.ask(
            client,
            scoped,
            query,
            request,
            (after, unsettled, Holder::App),
        )
    }

    /// docs/spec/sync/pages.yaml, Closed; docs/spec/runtime/kernel.yaml, Mapped
    pub(crate) fn watches(&self, query: QueryKey) -> bool {
        self.queries
            .get(&query)
            .is_some_and(|held| !matches!(held.state, Subscription::Unsettled { .. }))
    }

    /// docs/spec/mutations/online.yaml, Roused
    pub(crate) fn rouse(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
        pages: &[(QueryKey, Arc<Request>)],
    ) -> RemoteResult<()> {
        for (query, request) in pages {
            match self.queries.get_mut(query) {
                Some(held) => {
                    held.holder = Holder::Woken;
                    self.release(client, scoped, vec![*query])?;
                }
                None => self.ask(
                    client,
                    scoped,
                    *query,
                    Arc::clone(request),
                    (None, None, Holder::Woken),
                )?,
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Hidden
    pub(crate) fn uncover(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
        pages: &BTreeMap<QueryKey, Request>,
    ) -> RemoteResult<()> {
        let pages: Vec<_> = pages
            .iter()
            .map(|(&query, request)| (query, Arc::new(request.clone())))
            .collect();
        self.rouse(client, scoped, &pages)
    }

    /// docs/spec/sync/pages.yaml, Watch, Order
    fn ask(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
        query: QueryKey,
        request: Arc<Request>,
        (after, unsettled, holder): (Option<QueryKey>, Option<CommitSeq>, Holder),
    ) -> RemoteResult<()> {
        if self.queries.contains_key(&query) {
            return Ok(());
        }
        let state = if let Some(push) = unsettled {
            self.unsettled.insert((push, query));
            Subscription::Unsettled { push, after }
        } else if let Some(after) = after.filter(|after| self.queries.contains_key(after)) {
            self.seats.unanswered.insert(query);
            Subscription::Behind { after }
        } else {
            let wire = asked(client, &request, (None, &scoped(query)?))?;
            self.by_wire.insert(wire, query);
            self.seats.unanswered.insert(query);
            Subscription::Asked { wire, named: None }
        };
        self.queries.insert(
            query,
            Query {
                request,
                holder,
                state,
                subscribed: crate::Subscribed::open(),
                landed: None,
            },
        );
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Closed; docs/spec/mutations/online.yaml, Roused
    pub(crate) fn unwatch(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
        query: QueryKey,
    ) -> RemoteResult<()> {
        if self
            .queries
            .get(&query)
            .is_none_or(|held| held.holder == Holder::Woken)
        {
            return Ok(());
        }
        let behind = self.behind(scoped, &[query])?;
        let Some(held) = self.queries.remove(&query) else {
            return Ok(());
        };
        if let Some(wire) = held.state.wire() {
            self.by_wire.remove(&wire);
            client.unwatch(wire);
        }
        if let Subscription::Unsettled { push, .. } = held.state {
            self.unsettled.remove(&(push, query));
        }
        self.seats.unseat(query);
        self.follow(client, behind, &|_| None)
    }

    /// docs/spec/runtime/kernel.yaml, Mapped
    pub(crate) fn settled(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
        seq: CommitSeq,
    ) -> RemoteResult<()> {
        let parked = self
            .unsettled
            .iter()
            .take_while(|(push, _)| *push <= seq)
            .map(|&(_, query)| query)
            .collect();
        self.release(client, scoped, parked)
    }

    /// docs/spec/runtime/kernel.yaml, Mapped; docs/spec/sync/pages.yaml, Order
    fn release(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
        parked: Vec<QueryKey>,
    ) -> RemoteResult<()> {
        let pages = parked
            .into_iter()
            .filter(|&query| !self.watches(query))
            .map(|query| Ok((query, scoped(query)?)))
            .collect::<RemoteResult<Vec<Behind>>>()?;
        let released = pages
            .into_iter()
            .filter_map(|(query, scope)| {
                let held = self.queries.get(&query)?;
                let Subscription::Unsettled { push, after } = held.state else {
                    return None;
                };
                let after = after
                    .filter(|after| held.holder == Holder::App && self.queries.contains_key(after));
                self.unsettled.remove(&(push, query));
                self.seats.unanswered.insert(query);
                if let Some(after) = after {
                    self.queries.get_mut(&query)?.state = Subscription::Behind { after };
                    return None;
                }
                Some((query, scope))
            })
            .collect();
        self.follow(client, released, &|_| None)
    }

    /// docs/spec/sync/pages.yaml, Restated
    pub(crate) fn restate(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
        query: QueryKey,
        named: Option<Arc<Named>>,
    ) -> RemoteResult<()> {
        let Some(held) = self.queries.get_mut(&query) else {
            return Ok(());
        };
        let Some(wire) = held.state.wire() else {
            return Ok(());
        };
        let scope = scoped(query)?;
        self.by_wire.remove(&wire);
        client.unwatch(wire);
        let wire = asked(client, &held.request, (named.as_deref(), &scope))?;
        held.state = Subscription::Restated { wire, named };
        held.subscribed = crate::Subscribed::open();
        self.seats.unanswered.insert(query);
        self.by_wire.insert(wire, query);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unshown
    pub(crate) fn answered(&self) -> bool {
        !self.queries.is_empty() && self.seats.answered()
    }

    /// docs/spec/sync/driver.yaml, Heard
    pub(crate) fn ask_again(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
        row: &Seat,
    ) -> RemoteResult<()> {
        let pages: Vec<QueryKey> = (self.seats.rows.get(row).into_iter().flatten())
            .copied()
            .collect();
        for query in pages {
            let named = self.seats.named(query);
            self.restate(client, scoped, query, named)?;
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Restated
    fn asked(&self, query: QueryKey) -> Option<(Option<&Named>, Option<Arc<Named>>)> {
        let held = self.queries.get(&query)?;
        (!matches!(held.state, Subscription::Behind { .. }))
            .then(|| (held.state.named(), self.seats.named(query)))
    }

    /// docs/spec/sync/pages.yaml, Abreast, Restated
    pub(crate) fn rename(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
    ) -> RemoteResult<()> {
        while let Some(&query) = self.seats.renamed.first() {
            if let Some((asked, now)) = self.asked(query) {
                let unlanded = self.seats.unlanded.contains(&query);
                let served = match (asked, now.as_deref()) {
                    (Some(asked), Some(now)) => asked == now || !unlanded && asked.serves(now),
                    (None, None) => true,
                    (Some(_), None) | (None, Some(_)) => false,
                };
                if !served {
                    self.restate(client, scoped, query, now)?;
                }
            }
            self.seats.unlanded.remove(&query);
            self.seats.renamed.remove(&query);
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Restated
    pub(crate) fn outweighed(
        &mut self,
        client: &mut SyncClient,
        scoped: Scoper<'_>,
    ) -> RemoteResult<()> {
        while let Some(&query) = self.seats.outweighed.first() {
            if let Some((asked, now)) = self.asked(query)
                && asked != now.as_deref()
            {
                self.restate(client, scoped, query, now)?;
            }
            self.seats.outweighed.remove(&query);
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Watch; docs/spec/storage/durability.md, Atomicity
    pub(crate) fn transition(
        &mut self,
        client: &mut SyncClient,
        store: &storage::Step<'_>,
        now: Time,
    ) -> RemoteResult<Option<(Landed, Vec<Brought>)>> {
        let read = client.take_read();
        // docs/spec/sync/pages.yaml, Applied
        let through = Version::new(client.version().ts.nanos());
        if read.is_empty() && self.held.is_empty() && !store.writes().releasable(through)? {
            return Ok(None);
        }
        self.held.push(read);
        let waiting = self.queries.values().any(|held| match &held.state {
            Subscription::Restated { wire, .. } => !self.held.iter().any(|(at, _)| at == wire),
            Subscription::Unsettled { .. }
            | Subscription::Behind { .. }
            | Subscription::Asked { .. }
            | Subscription::Open { .. } => false,
        });
        if waiting {
            return Ok(None);
        }
        let mut answers: BTreeMap<QueryKey, &Read> = BTreeMap::new();
        for (wire, read) in self.held.iter() {
            if let Some(&query) = self.by_wire.get(wire) {
                answers.insert(query, read);
            }
        }
        self.ends(&answers)?;
        for query in answers.keys() {
            if let Some(held) = self.queries.get_mut(query) {
                held.state = match std::mem::replace(
                    &mut held.state,
                    Subscription::Behind { after: *query },
                ) {
                    Subscription::Asked { wire, named } | Subscription::Open { wire, named } => {
                        Subscription::Open { wire, named }
                    }
                    Subscription::Restated { wire, named } => Subscription::Open { wire, named },
                    held @ (Subscription::Unsettled { .. } | Subscription::Behind { .. }) => held,
                };
                held.journal(client);
            }
        }
        let mut replies = Vec::with_capacity(answers.len());
        let mut brought = Vec::new();
        for (query, read) in answers {
            let Some(held) = self.queries.get(&query) else {
                continue;
            };
            let answer = match read {
                Read::Updated(text) => {
                    let answer = decode::decode(text).unwrap_or_else(|error| undecoded(&error));
                    if let ReadAnswer::Result { texts, .. } = &answer {
                        brought.extend(Self::brought(held, texts));
                    }
                    answer
                }
                // docs/spec/mutations/online.yaml, Retired
                Read::Failed { message, data } => failed(&result(message, data.as_ref())),
            };
            replies.push(Reply {
                query,
                request: &held.request,
                answer,
            });
        }
        let answered: Vec<QueryKey> = replies.iter().map(|reply| reply.query).collect();
        let behind = self.behind(&|query| named(store, query), &answered)?;
        let live = |query: QueryKey| self.live(client, query);
        let refused = |query: QueryKey| self.refused(client, query);
        let switches = |query: QueryKey| self.switched(query) != Some(true);
        let landed = store.pages().land(
            &replies,
            &Answered {
                through,
                live: &live,
                refused: &refused,
                switches: &switches,
            },
            now,
        )?;
        drop(replies);
        for query in &answered {
            if let Some(held) = self.queries.get_mut(query) {
                held.landed = Some(self.link);
            }
            self.seats.unanswered.remove(query);
        }
        for carried in &landed.carried {
            let rows = carried
                .rows
                .iter()
                .map(|row| Arc::new((row.table.to_string(), row.hosted.to_string())))
                .collect();
            self.seats.seat(carried.query, rows);
        }
        let ends = |query: QueryKey| {
            landed
                .answers
                .iter()
                .find(|answer| answer.query == query)
                .and_then(|answer| sealed(answer))
        };
        self.follow(client, behind, &ends)?;
        self.held.land(self.held.iter().len());
        Ok(Some((landed, brought)))
    }

    /// docs/spec/sync/pages.yaml, Abreast
    fn brought(held: &Query, texts: &[storage::landing::Text<'_>]) -> Vec<Brought> {
        let named = held.state.named();
        texts
            .iter()
            .filter_map(|text| {
                Some(Brought {
                    table: text.table.into(),
                    row: text.row.into(),
                    name: (*text.name).into(),
                    read: storage::json::shared(text.read.get()).ok()?,
                    named: named
                        .and_then(|named| named.text(text.table, text.row, &text.name))
                        .map(|named| (named.version, named.adopted)),
                    subscription: held.subscribed,
                })
            })
            .collect()
    }

    /// docs/spec/sync/pages.yaml, Order; docs/spec/sync/peers.yaml, Scope
    fn behind(&self, scoped: Scoper<'_>, answered: &[QueryKey]) -> RemoteResult<Vec<Behind>> {
        self.queries
            .iter()
            .filter_map(|(query, held)| match &held.state {
                Subscription::Behind { after } if answered.contains(after) => Some(*query),
                Subscription::Unsettled { .. }
                | Subscription::Behind { .. }
                | Subscription::Asked { .. }
                | Subscription::Open { .. }
                | Subscription::Restated { .. } => None,
            })
            .map(|query| Ok((query, scoped(query)?)))
            .collect()
    }

    /// docs/spec/sync/pages.yaml, Order
    fn follow(
        &mut self,
        client: &mut SyncClient,
        behind: Vec<Behind>,
        ends: &dyn Fn(QueryKey) -> Option<String>,
    ) -> RemoteResult<()> {
        for (query, scope) in behind {
            let Some(held) = self.queries.get_mut(&query) else {
                continue;
            };
            let after = match &held.state {
                Subscription::Behind { after } => Some(*after),
                Subscription::Unsettled { .. }
                | Subscription::Asked { .. }
                | Subscription::Open { .. }
                | Subscription::Restated { .. } => None,
            };
            if let Some(cursor) = after.and_then(ends) {
                let mut request = (*held.request).clone();
                if let Some(opts) = request.args.get_mut("paginationOpts")
                    && let Some(at) = opts.get_mut("cursor")
                {
                    *at = Value::String(cursor);
                }
                held.request = Arc::new(request);
            }
            let wire = asked(client, &held.request, (None, &scope))?;
            held.state = Subscription::Asked { wire, named: None };
            held.subscribed = crate::Subscribed::open();
            self.by_wire.insert(wire, query);
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Watch; docs/spec/mutations/online.yaml, Woken
    pub(crate) fn restarted(&mut self) {
        self.held.land(self.held.iter().len());
        self.seats.unanswered.extend(
            self.queries
                .iter()
                .filter(|(_, held)| !matches!(held.state, Subscription::Unsettled { .. }))
                .map(|(&query, _)| query),
        );
        self.link = self.link.saturating_add(1);
        for held in self.queries.values_mut() {
            if let Subscription::Open { wire, named } = &mut held.state {
                held.state = Subscription::Asked {
                    wire: *wire,
                    named: named.take(),
                };
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Switched
    pub(crate) const fn reconnected(&mut self) {
        self.link = self.link.saturating_add(1);
    }

    /// docs/spec/sync/peers.yaml, Answered, Waited
    #[must_use]
    pub(crate) fn switched(&self, query: QueryKey) -> Option<bool> {
        self.queries
            .get(&query)
            .filter(|_| self.watches(query))
            .map(|held| held.landed == Some(self.link))
    }

    /// docs/spec/sync/pages.yaml, Applied
    #[must_use]
    pub(crate) fn refused(&self, client: &SyncClient, query: QueryKey) -> bool {
        self.queries
            .get(&query)
            .and_then(|held| held.state.wire())
            .is_some_and(|wire| client.refused_page(wire))
    }

    /// docs/spec/sync/hosted.yaml, Logs
    pub(crate) fn named(&self, wire: QueryId) -> Option<(String, String)> {
        let query = self.by_wire.get(&wire)?;
        let request = &self.queries.get(query)?.request;
        Some((
            request.path.to_string(),
            value::Hex::encode(query.as_bytes()),
        ))
    }

    /// docs/spec/queries/watches.yaml, Late
    pub(crate) fn late(&mut self, out: &mut Vec<super::Output>) {
        if self.seats.stranded.is_empty() {
            return;
        }
        let stranded = std::mem::take(&mut self.seats.stranded);
        let mut late: Vec<QueryKey> = stranded
            .into_iter()
            .filter(|query| self.queries.contains_key(query))
            .collect();
        if late.is_empty() {
            return;
        }
        let landed = out.iter_mut().rev().find_map(|output| match output {
            super::Output::Landed(landed) => Some(landed),
            _ => None,
        });
        match landed {
            Some(landed) => {
                late.extend(landed.late.iter().copied());
                late.sort_unstable();
                late.dedup();
                landed.late = late.into();
            }
            None => out.push(super::Output::Landed(Landed {
                late: late.into(),
                ..Landed::default()
            })),
        }
    }

    /// docs/spec/sync/pages.yaml, Restated
    #[must_use]
    pub(crate) const fn holding(&self) -> bool {
        !self.held.is_empty()
    }

    /// docs/spec/sync/remote.yaml, Watched
    #[must_use]
    pub(crate) fn owing(&self) -> usize {
        self.queries
            .values()
            .filter(|held| {
                matches!(
                    held.state,
                    Subscription::Unsettled { .. }
                        | Subscription::Behind { .. }
                        | Subscription::Restated { .. }
                )
            })
            .count()
    }

    /// docs/spec/sync/pages.yaml, Held, Applied
    #[must_use]
    pub(crate) fn live(&self, client: &SyncClient, query: QueryKey) -> bool {
        self.queries.get(&query).is_some_and(|held| {
            matches!(held.state, Subscription::Open { wire, .. } if !client.refused_page(wire))
        })
    }
}
