//! docs/spec/sync/pages.yaml, Held, Release, Dropped

use std::borrow::Cow;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::sync::Arc;

use crate::json::Raw;
use rustc_hash::FxHashSet;
use value::{Digest, DocId, Domain, Hasher, Object, QueryKey, Shared, TableId, Time, Value};

use super::EmbeddedStore;
use super::remote::{Ids, Resolved, adopt_batch};
use super::revision::rev_value;
use super::txn::Txn;
use super::{MapEntry, REVISIONS};
use crate::error::StorageError;
use crate::keyspace::Keys;
use crate::keyspace::codec::Field as _;
use crate::keyspace::codec::Record as _;
use crate::keyspace::hosted::Hosted;
use crate::keyspace::names::Kind;
use crate::keyspace::pages::{Pages as Records, PagesByDoc};
use crate::keyspace::writes::{Copies, Copy as Copied, Effect, Partition, PendingByDoc};
use crate::room::{LandedUnits, UnitLanded};
use crate::types::landing::{File, ReadAnswer, Reply, RowAt, Stand};
use crate::types::page::{
    Answer, Body, Carried, CarriedRow, Dormant, Failure, Landed, Member, Page, Request, Served,
};
use crate::types::{
    Answered, AuthoritativeRow, BoundIds, Changed, CommitOptions, CommitResult, CommitSeq,
    CommitSource, DeleteIn, IdMap, RemoteFile, RowChangeOp, RunChange, Unreturned, WriteBatch,
};

/// docs/spec/mutations/online.yaml, Woken; docs/spec/sync/pages.yaml, Hidden
pub(in crate::store) enum Lister {
    Watched,
    Dormant(QueryKey),
    Unlisted,
}

pub(in crate::store) fn lister(
    keys: &mut Keys<'_>,
    partition: Partition,
    doc: DocId,
    live: &dyn Fn(QueryKey) -> bool,
) -> Result<Lister, StorageError> {
    let mut first = None;
    let mut watched = false;
    keys.each::<PagesByDoc, QueryKey>(&|key| doc.put(partition.put(key)), &mut |query, _| {
        watched = live(query);
        first.get_or_insert(query);
        Ok(if watched {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    if watched {
        return Ok(Lister::Watched);
    }
    Ok(first.map_or(Lister::Unlisted, Lister::Dormant))
}

/// docs/spec/sync/pages.yaml, Hidden; docs/spec/mutations/online.yaml, Roused
pub(in crate::store) fn asked(
    keys: &mut Keys<'_>,
    partition: Partition,
    query: QueryKey,
    pages: &mut BTreeMap<QueryKey, Request>,
) -> Result<(), StorageError> {
    if let Entry::Vacant(slot) = pages.entry(query)
        && let Some(page) = keys.get::<Records>(&(partition, query))?
    {
        slot.insert(page.request);
    }
    Ok(())
}

pub struct Pages<'a> {
    pub(crate) store: &'a EmbeddedStore,
}

/// docs/spec/storage/durability.md, Savepoint
#[cold]
#[optimize(size)]
#[inline(never)]
fn unlanded() -> StorageError {
    StorageError::Invariant("a page's savepoint kept nothing".to_owned())
}

/// docs/spec/sync/pages.yaml, Projected
#[cold]
#[optimize(size)]
#[inline(never)]
fn unplaced(path: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("a page's row at {path} is no row of its result"))
}

/// docs/spec/storage/ids.md, Spelled
#[cold]
#[optimize(size)]
#[inline(never)]
fn unspelled(table: &str, id: &str) -> StorageError {
    StorageError::Unsatisfiable(format!(
        "a page's row {table}:{id} has no id this store packs"
    ))
}

/// docs/spec/files/hosted.yaml, Rows
#[cold]
#[optimize(size)]
#[inline(never)]
fn unfiled() -> StorageError {
    StorageError::Unsatisfiable("a page carries an invalid or duplicate file".to_owned())
}

/// docs/spec/sync/pages.yaml, Held
#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld(table: &str, id: &str) -> StorageError {
    StorageError::Desync {
        table: table.to_owned(),
        row_id: id.to_owned(),
        lacks: "document",
    }
}

/// docs/spec/files/hosted.yaml, Rows
fn part(query: QueryKey) -> String {
    value::Hex::encode(query.as_bytes())
}

/// docs/spec/storage/ids.md, Spelled
pub(in crate::store) fn spelled(
    keys: &Keys<'_>,
    doc: DocId,
) -> Result<(String, String), StorageError> {
    let table = keys.named(Kind::Table, u64::from(doc.table.ordinal()))?;
    let id = match doc.row {
        value::RowKey::Minted(bits) => value::Minted {
            table: &table,
            bits,
        }
        .text(),
        value::RowKey::Hosted { number, internal } => Hosted {
            table: number,
            internal,
        }
        .text(),
    };
    Ok((table, id))
}

/// docs/spec/storage/ids.md, Spelled
pub(in crate::store) fn packed(
    keys: &Keys<'_>,
    table: &str,
    id: &str,
) -> Result<DocId, StorageError> {
    let ordinal =
        u32::try_from(keys.ordinal(Kind::Table, table)?).map_err(|_| unspelled(table, id))?;
    let row = if let Some(minted) = value::Minted::decode(id).filter(|minted| minted.table == table)
    {
        value::RowKey::Minted(minted.bits)
    } else {
        let hosted = Hosted::decode(id).ok_or_else(|| unspelled(table, id))?;
        value::RowKey::Hosted {
            number: hosted.table,
            internal: hosted.internal,
        }
    };
    Ok(DocId {
        table: TableId::new(ordinal),
        row,
    })
}

/// docs/spec/queries/watches.yaml, Rebuilt
fn made(keys: &mut Keys<'_>, partition: Partition, doc: DocId) -> Result<bool, StorageError> {
    let mut inserted = false;
    keys.each::<PendingByDoc, CommitSeq>(&|key| doc.put(partition.put(key)), &mut |_, bytes| {
        inserted = matches!(Effect::decode(bytes)?, Effect::Inserted);
        Ok(ControlFlow::Break(()))
    })?;
    Ok(inserted)
}

/// docs/spec/sync/pages.yaml, Stand
fn respell(value: &mut Value, stands: &BTreeMap<&str, &str>) {
    match value {
        Value::String(text) => {
            if let Some(at) = stands.get(text.as_str()) {
                (*at).clone_into(text);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| respell(item, stands)),
        Value::Object(fields) => fields.values_mut().for_each(|field| respell(field, stands)),
        _ => {}
    }
}

/// docs/spec/sync/pages.yaml, Held
fn unchanged(table: &str, before: Option<Object>, bytes: &Shared) -> bool {
    before.is_some_and(|mut held| {
        held.remove("_id");
        // docs/spec/sync/pages.yaml, Projected
        if table == REVISIONS {
            held.remove("_creationTime");
        }
        Value::Object(held).encode() == bytes.bytes()
    })
}

/// docs/spec/sync/pages.yaml, Projected
fn spliced(table: &str, id: String, row: &mut Object) -> Result<(), StorageError> {
    if table != REVISIONS {
        row.insert("_id", Value::String(id));
        return Ok(());
    }
    row.remove("_id");
    row.remove("_creationTime");
    if let Some(value) = row.get_mut("value")
        && let Value::Bytes(bytes) = value
    {
        *value = rev_value(bytes)?;
    }
    Ok(())
}

/// docs/spec/sync/pages.yaml, Projected
const PLACE: &str = "$row";

/// docs/spec/sync/pages.yaml, Projected
struct Place<'r, 'a> {
    at: &'r RowAt<'a>,
    hosted: String,
    row: Object,
}

/// docs/spec/sync/pages.yaml, Projected
fn holds(at: &RowAt<'_>, name: &str) -> bool {
    at.keys
        .as_ref()
        .is_none_or(|keys| keys.iter().any(|key| key == name))
}

/// docs/spec/sync/pages.yaml, Projected
type Placements<'r, 'a> = BTreeMap<&'r str, Vec<(usize, &'r RowAt<'a>)>>;

/// docs/spec/sync/pages.yaml, Projected
fn within(path: &str, paths: &Placements<'_, '_>) -> bool {
    path.match_indices('/').any(|(split, _)| {
        let (above, below) = path.split_at(split);
        paths.get(above).is_some_and(|parents| {
            let step = below.split('/').nth(1).unwrap_or_default();
            let step = step.replace("~1", "/").replace("~0", "~");
            parents.iter().any(|(_, parent)| holds(parent, &step))
        })
    })
}

/// docs/spec/sync/pages.yaml, Projected
fn placed<'r, 'a>(
    shape: &mut Value,
    rows: &'r [RowAt<'a>],
) -> Result<Vec<Place<'r, 'a>>, StorageError> {
    let mut paths: Placements<'r, 'a> = BTreeMap::new();
    for (position, at) in rows.iter().enumerate() {
        paths.entry(&at.path).or_default().push((position, at));
    }
    let mut deepest: Vec<_> = paths.iter().collect();
    deepest.sort_by_key(|(path, _)| std::cmp::Reverse(path.matches('/').count()));
    let mut places: Vec<Option<Place<'r, 'a>>> = rows.iter().map(|_| None).collect();
    for (&path, here) in deepest {
        let held = shape.pointer_mut(path).ok_or_else(|| unplaced(path))?;
        let mut kept;
        let object = if within(path, &paths) {
            kept = held.clone();
            &mut kept
        } else {
            held
        };
        let Value::Object(object) = object else {
            return Err(unplaced(path));
        };
        let mut taken: Vec<Object> = here.iter().map(|_| Object::default()).collect();
        for (name, value) in std::mem::take(object) {
            let Some(last) = here.iter().rposition(|(_, at)| holds(at, &name)) else {
                object.insert(name, value);
                continue;
            };
            for ((_, at), row) in here.iter().zip(&mut taken).take(last) {
                if holds(at, &name) {
                    row.insert(Arc::clone(&name), value.clone());
                }
            }
            if let Some(row) = taken.get_mut(last) {
                row.insert(name, value);
            }
        }
        let mut marks = Vec::with_capacity(here.len());
        for (&(position, at), mut row) in here.iter().zip(taken) {
            let key = if at.table == REVISIONS {
                row.get("revId").cloned()
            } else {
                row.remove("_id")
            };
            let Some(Value::String(hosted)) = key else {
                return Err(unplaced(path));
            };
            if let Some(slot) = places.get_mut(position) {
                *slot = Some(Place { at, hosted, row });
            }
            let position = u32::try_from(position).map_err(|_| unplaced(path))?;
            marks.push(Value::Float64(f64::from(position)));
        }
        let mark = match <[Value; 1]>::try_from(marks) {
            Ok([mark]) => mark,
            Err(marks) => Value::Array(marks),
        };
        object.insert(PLACE, mark);
    }
    places
        .into_iter()
        .map(|place| place.ok_or_else(unlanded))
        .collect()
}

/// docs/spec/runtime/kernel.yaml, Recorded
#[derive(Default)]
struct Written {
    committed: Vec<CommitResult>,
    moved: BTreeMap<DocId, RowChangeOp>,
    files: Vec<String>,
    /// docs/spec/sync/peers.yaml, Landed
    units: LandedUnits,
    /// docs/spec/sync/pages.yaml, Abreast
    carried: Vec<Carried>,
    /// docs/spec/sync/remote.yaml, Transited
    named: Vec<String>,
    /// docs/spec/sync/peers.yaml, Switched
    switched: Vec<crate::RowKey>,
}

impl Written {
    fn extend(&mut self, other: Self) {
        self.committed.extend(other.committed);
        self.moved.extend(other.moved);
        self.files.extend(other.files);
        self.units.extend(other.units);
        self.carried.extend(other.carried);
        self.named.extend(other.named);
        self.switched.extend(other.switched);
    }
}

/// docs/spec/sync/pages.yaml, Projected
type Members<'r, 'a> = (Vec<Row<'r, 'a>>, Vec<(&'r RowAt<'a>, usize)>);

/// docs/spec/sync/pages.yaml, Held
struct Row<'r, 'a> {
    record: AuthoritativeRow,
    object: Object,
    places: Vec<&'r RowAt<'a>>,
    doc: Option<DocId>,
    shown: Option<Arc<Object>>,
    /// docs/spec/queries/watches.yaml, Holds
    stands: bool,
}

/// docs/spec/sync/pages.yaml, Fingerprint
impl Row<'_, '_> {
    /// docs/spec/sync/pages.yaml, Fingerprint
    fn print(&self) -> Option<Digest> {
        if self.record.table == REVISIONS || self.places.iter().any(|at| at.units.is_some()) {
            return None;
        }
        let mut print = Hasher::new(Domain::MEMBER);
        print
            .bytes(self.record.table.as_bytes())
            .bytes(self.record.server_document_id.as_bytes())
            .bytes(self.record.row.as_ref()?.bytes());
        for at in &self.places {
            for said in [at.embedded.map(Raw::get), at.lineage] {
                match said {
                    Some(said) => print.fixed(&[1]).bytes(said.as_bytes()),
                    None => print.fixed(&[0]),
                };
            }
            if let Some(refs) = &at.refs {
                refs.print(&mut print);
            }
        }
        Some(print.finish())
    }
}

impl Pages<'_> {
    /// docs/spec/sync/pages.yaml, Held; docs/spec/storage/durability.md, Savepoint; docs/spec/queries/watches.yaml, Shown
    pub fn land(
        &self,
        replies: &[Reply<'_>],
        session: &Answered<'_>,
        now: Time,
    ) -> Result<Landed, StorageError> {
        let now = now.now_ms();
        self.store.read(|txn| {
            let (landed, committed) = txn.atomic(|| {
                let mut written = Written::default();
                let mut answers = Vec::with_capacity(replies.len());
                for reply in replies {
                    answers.push(Arc::new(txn.page_land(
                        reply,
                        session,
                        now,
                        &mut written,
                    )?));
                }
                txn.page_renamed(&mut written)?;
                let released = txn.writes().release(session, now)?;
                written.committed.extend(released.committed.iter().cloned());
                let changed = txn.page_changed(&written)?;
                Ok((
                    Landed {
                        answers,
                        released,
                        changed,
                        units: written.units,
                        carried: written.carried,
                        named: written.named,
                        late: Box::default(),
                        switched: written.switched,
                    },
                    written.committed,
                ))
            })?;
            txn.store().observe_commit_results(&committed);
            if !committed.is_empty() {
                txn.store().observe_clock(Some(session.through.nanos()));
            }
            Ok(landed)
        })
    }

    /// docs/spec/sync/pages.yaml, Held
    pub fn read(&self, query: QueryKey) -> Result<Option<Answer>, StorageError> {
        self.store.snapshot(|txn| txn.page_read(query))
    }

    /// docs/spec/mutations/online.yaml, Woken; docs/spec/queries/watches.yaml, Upgraded
    pub fn dormant(
        &self,
        rows: &[(&str, &str)],
        live: &dyn Fn(QueryKey) -> bool,
    ) -> Result<Dormant, StorageError> {
        self.store.snapshot(|txn| txn.page_dormant(rows, live))
    }

    /// docs/spec/queries/pagination.yaml, Journal
    pub fn journal(&self, query: QueryKey) -> Result<Option<Box<str>>, StorageError> {
        self.store.snapshot(|txn| {
            txn.paged(&mut |keys, partition| {
                Ok(keys
                    .get::<Records>(&(partition, query))?
                    .and_then(|page| page.request.paged?.journal))
            })
        })
    }

    /// docs/spec/sync/peers.yaml, Scope
    pub fn scoped(&self, query: QueryKey) -> Result<Vec<(String, String)>, StorageError> {
        self.store.snapshot(|txn| txn.page_scoped(query))
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub fn made(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        self.store.snapshot(|txn| {
            txn.paged(&mut |keys, partition| match packed(keys, table, id) {
                Ok(doc) => made(keys, partition, doc),
                Err(_) => Ok(false),
            })
        })
    }

    /// docs/spec/storage/ids.md, Spelled
    pub fn spelled(&self, doc: DocId) -> Result<(String, String), StorageError> {
        self.store
            .snapshot(|txn| txn.paged(&mut |keys, _| spelled(keys, doc)))
    }
}

impl Txn<'_> {
    /// docs/spec/storage/layout.md, Identity
    pub(in crate::store) fn paged<T>(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>, Partition) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let partition = keys.ordinal(Kind::Identity, &identity)?;
            work(keys, partition)
        })
    }

    /// docs/spec/mutations/online.yaml, Woken, Roused; docs/spec/queries/watches.yaml, Upgraded
    fn page_dormant(
        &self,
        rows: &[(&str, &str)],
        live: &dyn Fn(QueryKey) -> bool,
    ) -> Result<Dormant, StorageError> {
        let mut dormant = Dormant::default();
        for &(table, id) in rows {
            let read = self.paged(&mut |keys, partition| {
                let Ok(doc) = packed(keys, table, id) else {
                    return Ok(None);
                };
                // docs/spec/sync/pages.yaml, Applied
                if made(keys, partition, doc)? {
                    return Ok(None);
                }
                Ok(Some((doc, lister(keys, partition, doc, live)?)))
            })?;
            match read {
                None | Some((_, Lister::Watched)) => {}
                Some((doc, Lister::Dormant(query))) => {
                    dormant.listed.push(doc);
                    self.paged(&mut |keys, partition| {
                        asked(keys, partition, query, &mut dormant.pages)
                    })?;
                }
                Some((doc, Lister::Unlisted)) => {
                    let hosted = matches!(doc.row, value::RowKey::Hosted { .. })
                        || self
                            .id_read(table, id)?
                            .is_some_and(|mapping| mapping.convex_id().is_some());
                    if hosted {
                        dormant.unlisted.push(doc);
                    }
                }
            }
        }
        Ok(dormant)
    }

    /// docs/spec/storage/durability.md, Savepoint; docs/spec/queries/watches.yaml, `StoreRefused`
    fn page_land(
        &self,
        reply: &Reply<'_>,
        session: &Answered<'_>,
        now: i64,
        written: &mut Written,
    ) -> Result<Answer, StorageError> {
        let landed = self.unit(|| {
            let landed = match &reply.answer {
                ReadAnswer::Result {
                    text,
                    withheld,
                    rows,
                    files,
                    stand,
                    ..
                } => self.page_result(reply, (text, *withheld), (rows, files, stand), session, now),
                ReadAnswer::Refused(failure) | ReadAnswer::Withheld(failure) => {
                    self.page_failed(reply, failure.clone(), session)
                }
            };
            landed.map(Some)
        });
        let (answer, landed) = match landed {
            Ok(Some(landed)) => landed,
            Ok(None) => return Err(unlanded()),
            Err(error) if error.refuses() => {
                let failure = Failure {
                    message: error.to_string().into(),
                    code: Some(error.code().into()),
                    refusal: error.refusal().map(Into::into),
                    data: None,
                };
                self.page_failed(reply, failure, session)?
            }
            Err(error) => return Err(error),
        };
        written.extend(landed);
        Ok(answer)
    }

    /// docs/spec/queries/watches.yaml, Refused; docs/spec/sync/pages.yaml, Withheld
    fn page_failed(
        &self,
        reply: &Reply<'_>,
        failure: Failure,
        session: &Answered<'_>,
    ) -> Result<(Answer, Written), StorageError> {
        let page = Page {
            request: reply.request.clone(),
            landed: session.through,
            body: Body::Failed(failure),
        };
        let mut written = Written::default();
        self.page_put(reply.query, &page, session, &mut written)?;
        written.files = self.remote_files_drop((&part(reply.query), ""))?;
        written.carried.push(Carried {
            query: reply.query,
            rows: Vec::new(),
        });
        Ok((
            Answer {
                query: reply.query,
                page,
                rows: Vec::new(),
                files: Box::default(),
                stands: false,
            },
            written,
        ))
    }

    /// docs/spec/sync/pages.yaml, Held, Projected, Stand, Echo; docs/spec/storage/ids.md, First
    fn page_result(
        &self,
        reply: &Reply<'_>,
        (text, withheld): (&str, Option<Unreturned>),
        (rows, files, stand): (&[RowAt<'_>], &[File<'_>], &[Stand<'_>]),
        session: &Answered<'_>,
        now: i64,
    ) -> Result<(Answer, Written), StorageError> {
        // docs/spec/queries/watches.yaml, StoreRefused
        let mut shape = match crate::json::value(text) {
            Ok(shape) => shape,
            Err(error) => {
                let failure = Failure {
                    message: error.to_string().into(),
                    code: Some(error.code().into()),
                    refusal: None,
                    data: None,
                };
                return self.page_failed(reply, failure, session);
            }
        };
        if !stand.is_empty() {
            let stands = stand
                .iter()
                .map(|stand| (&*stand.cursor, &*stand.at))
                .collect();
            respell(&mut shape, &stands);
        }
        let places = placed(&mut shape, rows)?;
        let (mut held, order) = self.page_members(places, session, now)?;
        let mut written = Written::default();
        self.page_rows_land(reply.query, &mut held, session, now, &mut written)?;
        let carried = self.page_carried(&held, &mut written.named)?;
        written.carried.push(Carried {
            query: reply.query,
            rows: carried,
        });
        let stands = held.iter().any(|row| row.stands);
        let mut docs = Vec::with_capacity(order.len());
        let mut shown = Vec::with_capacity(order.len());
        for (at, row) in order {
            let row = held.get(row).ok_or_else(unlanded)?;
            let (Some(doc), Some(object)) = (row.doc, &row.shown) else {
                return Err(unlanded());
            };
            docs.push(Member {
                doc,
                keys: at
                    .keys
                    .as_ref()
                    .map(|keys| keys.iter().map(|key| Box::from(&**key)).collect()),
            });
            shown.push(Arc::clone(object));
        }
        let page = Page {
            request: reply.request.clone(),
            landed: session.through,
            body: Body::Result {
                shape,
                docs: docs.into(),
                withheld,
            },
        };
        self.page_put(reply.query, &page, session, &mut written)?;
        written.files = self.page_files(reply.query, files, now)?;
        let files = self.page_served(files)?;
        Ok((
            Answer {
                query: reply.query,
                page,
                rows: shown,
                files,
                stands,
            },
            written,
        ))
    }

    /// docs/spec/sync/pages.yaml, Projected
    fn page_members<'r, 'a>(
        &self,
        places: Vec<Place<'r, 'a>>,
        session: &Answered<'_>,
        now: i64,
    ) -> Result<Members<'r, 'a>, StorageError> {
        let mut rows: Vec<Row<'r, 'a>> = Vec::new();
        let mut seen: BTreeMap<(&'a str, String), usize> = BTreeMap::new();
        let mut order = Vec::with_capacity(places.len());
        for Place {
            at,
            hosted,
            row: fields,
        } in places
        {
            let table = at.table;
            let slot = match seen.entry((table, hosted)) {
                Entry::Occupied(slot) => *slot.get(),
                Entry::Vacant(slot) => {
                    self.store().replicated_def(table)?;
                    let server_document_id = slot.key().1.clone();
                    rows.push(Row {
                        record: AuthoritativeRow {
                            table: table.to_owned(),
                            local_document_id: None,
                            server_document_id,
                            plain_hash: String::new(),
                            row: None,
                            pairs: crate::types::Packed::default(),
                            logical_clock: Some(session.through.nanos()),
                            received_time: now,
                        },
                        object: Object::default(),
                        places: Vec::new(),
                        doc: None,
                        shown: None,
                        stands: false,
                    });
                    *slot.insert(rows.len() - 1)
                }
            };
            if let Some(row) = rows.get_mut(slot) {
                row.object.extend(fields);
                if let Some(lineage) = at.lineage {
                    row.record.local_document_id = Some(lineage.to_owned());
                }
                if let Some(refs) = &at.refs {
                    row.record.pairs = refs.clone();
                }
                row.places.push(at);
            }
            order.push((at, slot));
        }
        for row in &mut rows {
            row.record.row = Some(Shared::from(&Value::Object(row.object.clone())));
        }
        Ok((rows, order))
    }

    /// docs/spec/sync/pages.yaml, Echo, Adopt; docs/spec/storage/ids.md, First
    fn page_rows_land(
        &self,
        query: QueryKey,
        rows: &mut [Row<'_, '_>],
        session: &Answered<'_>,
        now: i64,
        written: &mut Written,
    ) -> Result<(), StorageError> {
        if rows.is_empty() {
            return Ok(());
        }
        self.commit_ts_observe(session.through.nanos())?;
        self.hosted_numbers_note(
            (rows.iter().map(|row| &row.record)).filter(|record| record.table != REVISIONS),
        )?;
        // docs/spec/sync/pages.yaml, Unchanged
        let mut prints = Vec::with_capacity(rows.len());
        let mut run: Vec<&mut Row<'_, '_>> = Vec::new();
        {
            let printed = self.store().printed.lock();
            for row in rows.iter_mut() {
                let print = row.print();
                if let Some((doc, shown)) = print.and_then(|print| printed.row(query, print)) {
                    (row.doc, row.shown) = (Some(doc), Some(shown));
                } else {
                    prints.push(print);
                    run.push(row);
                }
            }
        }
        let mut fresh = Vec::with_capacity(run.len());
        let mut deleted: BTreeMap<&str, bool> = BTreeMap::new();
        for row in &run {
            let table = row.record.table.as_str();
            let held = match deleted.entry(table) {
                Entry::Occupied(held) => *held.get(),
                Entry::Vacant(held) => *held.insert(self.id_deleted(table)?),
            };
            let found = self.id_found(table, (&row.record.server_document_id, held))?;
            fresh.push((Cow::Borrowed(&row.record), found));
        }
        self.page_lineages(&fresh)?;
        let found: Vec<_> = fresh.into_iter().map(|(_, found)| found).collect();
        let mut ids = Ids::default();
        let mut units: LandedUnits = Vec::new();
        let mut batch = WriteBatch::default();
        let outstanding = self.writes().outstanding()?;
        for (row, found) in run.iter_mut().zip(found) {
            self.page_row_land(
                row,
                &found,
                (session, now, outstanding),
                &mut ids,
                (&mut batch, written),
            )?;
            if let Some(landed) = row.places.iter().find_map(|at| at.units.as_ref()) {
                let ts = Some(session.through.nanos());
                units.push((
                    row.record.table.clone(),
                    row.record.server_document_id.clone(),
                    landed
                        .iter()
                        .map(|(unit, landing)| {
                            (
                                unit.clone(),
                                UnitLanded {
                                    ts,
                                    ..landing.clone()
                                },
                            )
                        })
                        .collect(),
                ));
            }
        }
        // docs/spec/storage/durability.md, Commit
        if !batch.doc_writes.is_empty() || !batch.deletes.is_empty() {
            written.committed.push(self.commit(&mut batch, &landing())?);
        }
        self.origin_units_land(&units, &ids)?;
        written.units.extend(units);
        let mut printed = self.store().printed.lock();
        for (row, print) in run.iter().zip(prints) {
            if let (Some(print), Some(doc), Some(shown), false) =
                (print, row.doc, &row.shown, row.stands)
            {
                printed.keep((query, print), doc, Arc::clone(shown));
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Abreast; docs/spec/sync/remote.yaml, Transited
    fn page_carried(
        &self,
        rows: &[Row<'_, '_>],
        named: &mut Vec<String>,
    ) -> Result<Vec<CarriedRow>, StorageError> {
        let mut carried = Vec::with_capacity(rows.len());
        let held = !self.held_none()?;
        for row in rows.iter().filter(|row| row.record.table != REVISIONS) {
            let Some(shown) = &row.shown else {
                return Err(unlanded());
            };
            let table = row.record.table.as_str();
            let runtime = match self.store().runtime(table) {
                Ok(runtime) => Some(runtime),
                Err(StorageError::InvalidIdent(_)) => None,
                Err(error) => return Err(error),
            };
            if held && let (Some(runtime), Some(Value::String(id))) = (&runtime, shown.get("_id")) {
                for def in &runtime.def.merge_fields {
                    named.push(super::reference(table, id, &def.field));
                }
            }
            carried.push(CarriedRow {
                table: table.into(),
                hosted: row.record.server_document_id.as_str().into(),
                row: Arc::clone(shown),
                embedded: row
                    .places
                    .iter()
                    .find_map(|at| at.embedded)
                    .and_then(|raw| crate::json::value(raw.get()).ok()),
            });
        }
        Ok(carried)
    }

    /// docs/spec/fields/lineage.yaml, Inline; docs/spec/storage/ids.md, First
    fn page_lineages(
        &self,
        records: &[(Cow<'_, AuthoritativeRow>, super::remote::Found)],
    ) -> Result<(), StorageError> {
        for (record, found) in records {
            let (table, hosted) = (record.table.as_str(), record.server_document_id.as_str());
            let Some(lineage) = record
                .local_document_id
                .as_deref()
                .filter(|lineage| *lineage != hosted)
                .filter(|lineage| crate::types::LocalDocumentId::decode(table, lineage).is_some())
            else {
                continue;
            };
            if found.mapping.is_some() || self.id_read(table, lineage)?.is_some() {
                continue;
            }
            let identity = self.identity_key.read();
            self.driver
                .keys(&mut |keys| keys.lineage_write(&identity, table, hosted, lineage))?;
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Echo, Applied; docs/spec/storage/ids.md, First
    fn page_row_land(
        &self,
        row: &mut Row<'_, '_>,
        found: &super::remote::Found,
        (session, now, outstanding): (&Answered<'_>, i64, bool),
        ids: &mut Ids,
        (batch, written): (&mut WriteBatch<'static>, &mut Written),
    ) -> Result<(), StorageError> {
        let table = row.record.table.clone();
        let hosted = row.record.server_document_id.clone();
        let unmapped = found.mapping.is_none();
        let mut record = Cow::Borrowed(&row.record);
        if table == REVISIONS {
            self.rev_pulled(&mut record)?;
        }
        let lineage = record.local_document_id.clone();
        let super::ProjectionRemoteIdMap {
            local_id,
            stale_document_ids,
            filing,
            ..
        } = self.projection_map_held((&table, &hosted), lineage.as_deref(), (now, None), found)?;
        ids.file(&table, &hosted, Resolved::Local(local_id.clone()));
        // docs/spec/storage/layout.md, Documents
        let fresh = unmapped && local_id == hosted;
        let (filed, mut unfiled) = match filing {
            MapEntry::Owed => (false, None),
            MapEntry::Filed => (true, None),
            MapEntry::Unfiled(mapping) => (true, Some(mapping)),
        };
        let kept = self.localize(&mut record, unfiled.as_ref(), ids)?;
        let mut reroots = Vec::new();
        for stale in &stale_document_ids {
            self.detach_stale_projection_document(&record, stale, &mut reroots)?;
        }
        let doc = self.paged(&mut |keys, _| packed(keys, &table, &local_id))?;
        if !fresh {
            self.writes().carried(doc)?;
        }
        let mut shown = match (&record, &record.row) {
            (Cow::Owned(_), Some(localized)) => match Value::decode(localized.bytes()) {
                Ok(Value::Object(object)) => object,
                _ => return Err(unheld(&table, &local_id)),
            },
            _ => std::mem::take(&mut row.object),
        };
        row.stands = self.page_stands((doc, &table, &local_id), (fresh, outstanding))?;
        if row.stands {
            if let Some(mapping) = unfiled.take() {
                self.page_id_file(&mapping)?;
            }
            let copied = self.writes().copy(doc)?.is_some();
            let copy = Copied::Row {
                at: Some(session.through),
                row: shown.clone(),
            };
            self.paged(&mut |keys, partition| {
                keys.put::<Copies>(&(partition, doc), &copy);
                Ok(())
            })?;
            // docs/spec/sync/pages.yaml, Applied
            if copied && self.writes().applied_only(doc)? {
                self.page_advance(doc, (&table, &local_id), now, written)?;
            }
        } else if let Some(mut bytes) = record.row.clone() {
            let before = if fresh {
                None
            } else {
                self.doc_before(&table, &local_id)?
            };
            let bound =
                self.fields_overlay(&table, &local_id, &mut bytes, (kept, before.as_ref()))?;
            self.page_viewed(
                (&table, &local_id),
                (record.row.as_ref(), &bytes),
                &mut shown,
            )?;
            let same = unchanged(&table, before, &bytes);
            if let Some(mapping) = unfiled.take() {
                self.page_id_file(&mapping)?;
            }
            if same {
                written
                    .committed
                    .extend(self.delete_stale_projection_rows(&table, &stale_document_ids)?);
            } else {
                let def = self.store().def(&table)?;
                let adopted = adopt_batch(
                    &def,
                    &record,
                    Some(bytes),
                    &local_id,
                    &stale_document_ids,
                    filed,
                )?;
                self.page_adopt(adopted, (bound, fresh), (batch, written))?;
                written.moved.insert(doc, RowChangeOp::Write);
            }
        }
        spliced(&table, local_id, &mut shown)?;
        row.doc = Some(doc);
        row.shown = Some(Arc::new(shown));
        Ok(())
    }

    /// docs/spec/queries/watches.yaml, Holds
    fn page_renamed(&self, written: &mut Written) -> Result<(), StorageError> {
        let Some(renamed) = self.refs_filed()? else {
            return Ok(());
        };
        self.paged(&mut |keys, _| {
            for row in &renamed.rows {
                written
                    .moved
                    .entry(packed(keys, &row.table, &row.document_id)?)
                    .or_insert(RowChangeOp::Write);
            }
            Ok(())
        })?;
        written.committed.push(renamed);
        Ok(())
    }

    /// docs/spec/storage/ids.md, First
    fn page_id_file(&self, mapping: &IdMap) -> Result<(), StorageError> {
        self.refs_file(mapping)?;
        self.id_minted(mapping)
    }

    /// docs/spec/queries/watches.yaml, Holds
    fn page_stands(
        &self,
        (doc, table, id): (DocId, &str, &str),
        (fresh, outstanding): (bool, bool),
    ) -> Result<bool, StorageError> {
        if outstanding && !fresh {
            self.writes().stands(doc)
        } else {
            self.writes().framed_at(table, id)
        }
    }

    /// docs/spec/storage/durability.md, Commit; docs/spec/storage/ids.md, Unnamed
    fn page_adopt(
        &self,
        mut adopted: WriteBatch<'static>,
        (bound, fresh): (BoundIds, bool),
        (batch, written): (&mut WriteBatch<'static>, &mut Written),
    ) -> Result<(), StorageError> {
        for write in &mut adopted.doc_writes {
            write.insert = fresh;
        }
        match bound {
            BoundIds::Row(kept) => {
                let notes = kept.notes();
                for write in &adopted.doc_writes {
                    self.refs_unnamed((&write.table, &write.id), &notes)?;
                }
                batch.doc_writes.append(&mut adopted.doc_writes);
                batch.deletes.append(&mut adopted.deletes);
                batch.id_mappings.append(&mut adopted.id_mappings);
            }
            BoundIds::Part(kept) => {
                adopted.bound = BoundIds::Part(kept);
                written
                    .committed
                    .push(self.commit(&mut adopted, &landing())?);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/merge.yaml, Holds
    fn page_viewed(
        &self,
        (table, id): (&str, &str),
        (landed, bytes): (Option<&Shared>, &Shared),
        shown: &mut Object,
    ) -> Result<(), StorageError> {
        if landed.is_some_and(|landed| landed.bytes() == bytes.bytes())
            || self.store().runtime(table)?.def.merge_fields.is_empty()
        {
            return Ok(());
        }
        match Value::decode(bytes.bytes()) {
            Ok(Value::Object(viewed)) => {
                *shown = viewed;
                Ok(())
            }
            _ => Err(unheld(table, id)),
        }
    }

    /// docs/spec/sync/pages.yaml, Applied
    fn page_advance(
        &self,
        doc: DocId,
        (table, id): (&str, &str),
        now: i64,
        written: &mut Written,
    ) -> Result<(), StorageError> {
        let mut batch = match self.writes().advanced(doc)? {
            Some(mut row) => {
                let kept = self.local_bind(table, &mut row)?;
                let mut bytes = Shared::from(&Value::Object(row));
                let held = self.doc_read(table, id)?;
                let before = match &held {
                    Some(Value::Object(before)) => Some(before),
                    _ => None,
                };
                let bound = self.fields_overlay(table, id, &mut bytes, (kept, before))?;
                if held.is_some_and(|held| held.encode() == bytes.bytes()) {
                    return Ok(());
                }
                WriteBatch {
                    doc_writes: vec![super::DocWrite::encoded(
                        self.store().def(table)?.as_ref(),
                        id,
                        Cow::Borrowed(bytes.bytes()),
                        now,
                    )?],
                    bound,
                    ..WriteBatch::default()
                }
            }
            None if self.doc_has(table, id)? => WriteBatch {
                deletes: vec![DeleteIn {
                    table: table.to_owned(),
                    id: id.to_owned(),
                }],
                ..WriteBatch::default()
            },
            None => return Ok(()),
        };
        let op = if batch.deletes.is_empty() {
            RowChangeOp::Write
        } else {
            RowChangeOp::Delete
        };
        written.committed.push(self.commit(&mut batch, &landing())?);
        written.moved.insert(doc, op);
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Held, Release
    fn page_put(
        &self,
        query: QueryKey,
        page: &Page,
        session: &Answered<'_>,
        written: &mut Written,
    ) -> Result<(), StorageError> {
        let switches = (session.switches)(query);
        let (exited, shown) = self.paged(&mut |keys, partition| {
            let at = (partition, query);
            let held = keys.get::<Records>(&at)?;
            let before: BTreeSet<DocId> = held
                .iter()
                .flat_map(|held| held.body.docs())
                .map(|member| member.doc)
                .collect();
            let after: BTreeSet<DocId> = page.body.docs().iter().map(|member| member.doc).collect();
            for &doc in after.difference(&before) {
                keys.put::<PagesByDoc>(&(partition, doc, query), &());
            }
            let exited: Vec<DocId> = before.difference(&after).copied().collect();
            for &doc in &exited {
                keys.remove::<PagesByDoc>(&(partition, doc, query));
            }
            if held.is_none_or(|held| held.request != page.request || held.body != page.body) {
                keys.put::<Records>(&at, page);
            }
            // docs/spec/sync/peers.yaml, Switched
            let shown = before
                .union(&after)
                .filter(|doc| switches || !before.contains(*doc))
                .map(|&doc| spelled(keys, doc))
                .collect::<Result<Vec<_>, _>>()?;
            Ok((exited, shown))
        })?;
        for (table, document_id) in shown {
            if self.room_stands(&table, &document_id)? {
                written.switched.push(crate::RowKey { table, document_id });
            }
        }
        self.page_rows_drop(&exited, session, written)
    }

    /// docs/spec/sync/pages.yaml, Dropped
    fn page_rows_drop(
        &self,
        docs: &[DocId],
        session: &Answered<'_>,
        written: &mut Written,
    ) -> Result<(), StorageError> {
        for &doc in docs {
            self.store().printed.lock().rewritten(doc);
            let named = self.paged(&mut |keys, partition| {
                let mut listed = false;
                keys.each::<PagesByDoc, QueryKey>(
                    &|key| doc.put(partition.put(key)),
                    &mut |_, _| {
                        listed = true;
                        Ok(ControlFlow::Break(()))
                    },
                )?;
                if listed {
                    return Ok(None);
                }
                spelled(keys, doc).map(Some)
            })?;
            let Some((table, id)) = named else {
                continue;
            };
            if self.writes().stands(doc)? {
                if let Some(last) = self.writes().advanced(doc)? {
                    let gone = Copied::Gone {
                        at: session.through,
                        last,
                    };
                    self.paged(&mut |keys, partition| {
                        keys.put::<Copies>(&(partition, doc), &gone);
                        Ok(())
                    })?;
                }
                continue;
            }
            if !self.doc_has(&table, &id)? {
                continue;
            }
            let hosted = self
                .id_read(&table, &id)?
                .and_then(|mapping| mapping.convex_id().map(str::to_owned));
            let mut batch = WriteBatch {
                deletes: vec![DeleteIn {
                    table: table.clone(),
                    id: id.clone(),
                }],
                ..WriteBatch::default()
            };
            written.committed.push(self.commit(&mut batch, &landing())?);
            self.rev_delete_current(&table, &id)?;
            self.origin_units_drop(&table, &id)?;
            if let Some(hosted) = hosted.filter(|hosted| *hosted != id) {
                self.origin_units_drop(&table, &hosted)?;
            }
            written.moved.insert(doc, RowChangeOp::Delete);
        }
        Ok(())
    }

    /// docs/spec/files/hosted.yaml, Rows
    fn page_files(
        &self,
        query: QueryKey,
        files: &[File<'_>],
        now: i64,
    ) -> Result<Vec<String>, StorageError> {
        let mut seen = FxHashSet::default();
        let mut told = Vec::with_capacity(files.len());
        for file in files {
            if !seen.insert(file.storage.text()) {
                return Err(unfiled());
            }
            told.push(RemoteFile {
                storage_id: file.storage.text().to_owned(),
                file: file.file.clone(),
            });
        }
        Ok(self.remote_files_write((&part(query), ""), &told, now)?.0)
    }

    /// docs/spec/files/hosted.yaml, Rows; docs/spec/files/reads.yaml, Local
    fn page_served(&self, files: &[File<'_>]) -> Result<Box<[Served]>, StorageError> {
        let mut served = Vec::new();
        for file in files {
            let Some(told) = &file.file.served else {
                continue;
            };
            if let Some(mapping) = self.id_hosted("_storage", file.storage.text())? {
                served.push(Served {
                    local: mapping.local_id.into(),
                    url: told.url.as_str().into(),
                });
            }
        }
        Ok(served.into())
    }

    /// docs/spec/runtime/kernel.yaml, Recorded
    fn page_changed(&self, written: &Written) -> Result<Changed, StorageError> {
        let mut moved = written.moved.clone();
        self.paged(&mut |keys, _| {
            for id in &written.files {
                moved
                    .entry(packed(keys, "_storage", id)?)
                    .or_insert(RowChangeOp::Write);
            }
            Ok(())
        })?;
        let mut changed = Changed::default();
        for (doc, op) in moved {
            if !changed.tables.contains(&doc.table) {
                changed.tables.push(doc.table);
            }
            changed.rows.push(RunChange {
                op,
                doc,
                row: None,
                fields: None,
            });
        }
        Ok(changed)
    }

    /// docs/spec/sync/peers.yaml, Scope; docs/spec/storage/ids.md, Bound
    fn page_scoped(&self, query: QueryKey) -> Result<Vec<(String, String)>, StorageError> {
        let named = self.paged(&mut |keys, partition| {
            let Some(page) = keys.get::<Records>(&(partition, query))? else {
                return Ok(Vec::new());
            };
            page.body
                .docs()
                .iter()
                .map(|member| spelled(keys, member.doc))
                .collect::<Result<Vec<_>, StorageError>>()
        })?;
        let mut rows = Vec::with_capacity(named.len());
        for (table, id) in named.into_iter().filter(|(table, _)| table != REVISIONS) {
            let hosted = match self.id_read(&table, &id)? {
                Some(mapping) => mapping.convex_id().map(str::to_owned),
                None => Hosted::decode(&id).map(|_| id.clone()),
            };
            if let Some(hosted) = hosted {
                rows.push(crate::RemotePrint {
                    print: [0; 8],
                    table: table.into(),
                    id: hosted.into(),
                    rewritten: false,
                });
            }
        }
        Ok(self
            .room_projected(&rows)?
            .into_iter()
            .map(|row| (row.table.to_string(), row.id.to_string()))
            .collect())
    }

    /// docs/spec/sync/pages.yaml, Held
    fn page_read(&self, query: QueryKey) -> Result<Option<Answer>, StorageError> {
        let read = self.paged(&mut |keys, partition| {
            let Some(page) = keys.get::<Records>(&(partition, query))? else {
                return Ok(None);
            };
            let named = page
                .body
                .docs()
                .iter()
                .map(|member| spelled(keys, member.doc))
                .collect::<Result<Vec<_>, StorageError>>()?;
            Ok(Some((page, named)))
        })?;
        let Some((page, named)) = read else {
            return Ok(None);
        };
        let mut held: BTreeMap<DocId, Arc<Object>> = BTreeMap::new();
        let mut rows = Vec::with_capacity(named.len());
        let mut stands = false;
        for (member, (table, id)) in page.body.docs().iter().zip(named) {
            if let Some(row) = held.get(&member.doc) {
                rows.push(Arc::clone(row));
                continue;
            }
            let stood = self.writes().stands(member.doc)?;
            stands |= stood;
            let object = if stood {
                self.writes().answered(member.doc)?
            } else {
                match self.doc_read(&table, &id)? {
                    Some(Value::Object(object)) => Some(object),
                    _ => None,
                }
            };
            let mut object = object.ok_or_else(|| unheld(&table, &id))?;
            spliced(&table, id, &mut object)?;
            let object = Arc::new(object);
            held.insert(member.doc, Arc::clone(&object));
            rows.push(object);
        }
        let identity = self.identity_key.read();
        let told = self
            .driver
            .keys(&mut |keys| keys.files_told(&identity, &part(query), None))?;
        drop(identity);
        let mut files = Vec::new();
        for (hosted, file) in told {
            let (Some(served), Some(mapping)) = (file.served, self.id_hosted("_storage", &hosted)?)
            else {
                continue;
            };
            files.push(Served {
                local: mapping.local_id.into(),
                url: served.url.into(),
            });
        }
        Ok(Some(Answer {
            query,
            page,
            rows,
            files: files.into(),
            stands,
        }))
    }
}

/// docs/spec/storage/durability.md, Commit
fn landing() -> CommitOptions {
    CommitOptions {
        source: CommitSource::Remote,
        ..CommitOptions::default()
    }
}
