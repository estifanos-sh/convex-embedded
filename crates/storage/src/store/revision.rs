use super::{
    AuthoritativeRow, CommitOptions, CommitResult, CommitSource, DocWrite, FxHashMap, FxHashSet,
    RevKey, RevState, RowKey, StorageError, Txn, WriteBatch,
};
use std::cell::OnceCell;

use crate::data::{Fields, at_path, put_path};
use crate::push::PushView;
use crate::push::{Image, Push};
use crate::types::{Bound, ColValue, REVISIONS, SETTLED};

/// docs/spec/mutations/revisions.yaml, Own
pub(super) fn devices_own(origin: Option<&str>) -> bool {
    matches!(origin, Some("rejected" | "replaced" | "unseen"))
}

/// docs/spec/mutations/revisions.yaml, Called; docs/spec/fields/sealed.yaml, Laid, Delivered
fn delivered(args: value::Value) -> value::Value {
    let value::Value::Object(mut object) = args else {
        return args;
    };
    for (name, laid) in crate::outbox::marks(&object) {
        object.insert(
            name,
            match laid {
                value::Value::Bytes(envelope) => value::Value::Bytes(envelope),
                laid => crate::outbox::typed(laid).unwrap_or(value::Value::Null),
            },
        );
    }
    value::Value::Object(object)
}

fn hashed(rev_id: &str) -> String {
    let hash = value::Domain::REVISION_ROW.hash(rev_id.as_bytes());
    let mut bits = [0; 16];
    bits.copy_from_slice(&hash[..16]);
    value::Minted {
        table: REVISIONS,
        bits,
    }
    .text()
}

/// docs/spec/mutations/revisions.yaml, Refused
fn noticed(place: &str) -> String {
    format!("notice:{place}")
}

/// docs/spec/mutations/revisions.yaml, Refused
pub(super) type Places = std::collections::BTreeMap<String, Option<(f64, String)>>;

/// docs/spec/mutations/revisions.yaml, Refused
const DISMISSED: &str = "dismissed";

/// docs/spec/mutations/revisions.yaml, Refused
fn undismissed(row: value::Value) -> Option<value::Object> {
    let value::Value::Object(mut row) = row else {
        return None;
    };
    row.remove(DISMISSED);
    Some(row)
}

/// docs/spec/storage/outbox.md, Restored
pub(super) fn kept(row: &mut value::Object) {
    if row.get("origin").and_then(value::Value::as_str) != Some("rejected") {
        return;
    }
    if row.get("code").is_none() {
        row.insert("origin", value::Value::String("replaced".to_owned()));
        row.remove("place");
        return;
    }
    if row.get("place").is_none() {
        let place = match row.get("subject").and_then(value::Value::as_str) {
            Some(CALLED) => row.get("revId"),
            _ => row.get("scope").or_else(|| row.get("rowId")),
        };
        if let Some(place) = place.cloned() {
            row.insert("place", place);
        }
    }
}

/// docs/spec/mutations/revisions.yaml, Refused
#[cfg(feature = "counters")]
pub(crate) fn refused_all(txn: &Txn<'_>) -> Result<Vec<value::Value>, StorageError> {
    indexed(txn, "by_origin_and_createdat_and_revid", "rejected")
}

/// docs/spec/mutations/revisions.yaml, Called
fn indexed(txn: &Txn<'_>, index: &str, under: &str) -> Result<Vec<value::Value>, StorageError> {
    let runtime = txn.store().runtime(REVISIONS)?;
    let scan = super::documents::doc_scan(
        &runtime,
        Some(index),
        &[Bound::Eq {
            value: ColValue::Text(under.to_owned()),
        }],
        false,
    )?;
    let hits =
        super::documents::doc_scan_run(txn, &runtime, scan, usize::MAX, 0, &mut |_, _, _| {
            Ok(true)
        })?;
    let mut rows = Vec::with_capacity(hits.hits.len());
    for hit in &hits.hits {
        if let Some(row) = txn.doc_before(REVISIONS, hits.id(hit))? {
            rows.push(value::Value::Object(row.into_iter().collect()));
        }
    }
    Ok(rows)
}

pub(super) struct Archive<'a> {
    pub(super) mutation_id: &'a str,
    pub(super) time: f64,
    pub(super) left: &'a Left,
    pub(super) written: &'a Written,
    pub(super) refused: Option<Refused<'a>>,
    /// docs/spec/mutations/revisions.yaml, Kept
    pub(super) whole: bool,
}

pub(super) struct Images<'a>(FxHashMap<(&'a str, &'a str), &'a Image>);

impl<'a> Images<'a> {
    pub(super) fn new(images: &'a [Image]) -> Self {
        let mut index = FxHashMap::default();
        for image in images {
            let (table, row_id) = image.row();
            index.entry((table, row_id)).or_insert(image);
        }
        Self(index)
    }

    pub(super) fn get(&self, table: &str, row: &str) -> Option<&'a Image> {
        self.0.get(&(table, row)).copied()
    }
}

#[derive(Default)]
pub(super) struct Left(Vec<((String, String, String), value::Value)>);

/// docs/spec/mutations/revisions.yaml, Called
pub const CALLED: &str = "call";

impl Left {
    pub(super) fn new(mut left: Vec<((String, String, String), value::Value)>) -> Self {
        left.sort_unstable_by(|(at, _), (other, _)| at.cmp(other));
        Self(left)
    }

    pub(super) fn of(&self, table: &str, row: &str) -> Vec<(&str, &value::Value)> {
        fn at((held, id, _): &(String, String, String)) -> (&str, &str) {
            (held, id)
        }
        let start = self
            .0
            .partition_point(|(place, _)| at(place) < (table, row));
        self.0
            .get(start..)
            .unwrap_or_default()
            .iter()
            .take_while(|(place, _)| at(place) == (table, row))
            .map(|((_, _, field), image)| (field.as_str(), image))
            .collect()
    }
}

/// docs/spec/mutations/revisions.yaml, Archive
pub(super) enum Wrote {
    Deleted,
    Set {
        set: value::Object,
        unset: Vec<String>,
    },
}

#[derive(Default)]
pub(super) struct Written {
    rows: FxHashMap<(String, String), Wrote>,
    /// docs/spec/mutations/revisions.yaml, Archive
    framed: FxHashSet<(String, String)>,
}

/// docs/spec/mutations/revisions.yaml, Archive
pub(super) type Framed = FxHashMap<(String, String), FxHashMap<String, bool>>;

impl Written {
    pub(super) fn new(push: Option<&Push>, written: &crate::types::Writes) -> Self {
        let mut rows = FxHashMap::default();
        for (image, wrote) in push.into_iter().flat_map(|push| push.wrote(written)) {
            let (table, row) = image.row();
            let wrote = match wrote {
                crate::room::Wrote::Deleted => Wrote::Deleted,
                crate::room::Wrote::Inserted => Wrote::Set {
                    set: image.plain(),
                    unset: Vec::new(),
                },
                crate::room::Wrote::Patched { set, unset } => Wrote::Set {
                    set: set.clone(),
                    unset: unset.to_vec(),
                },
            };
            rows.insert((table.to_owned(), row.to_owned()), wrote);
        }
        Self {
            rows,
            framed: FxHashSet::default(),
        }
    }

    /// docs/spec/mutations/revisions.yaml, Archive
    fn cut(&mut self, framed: Framed) {
        for (row, fields) in framed {
            if let Some(Wrote::Set { set, unset }) = self.rows.get_mut(&row) {
                let held = std::mem::take(set);
                for (field, value) in held.iter() {
                    if fields.contains_key(field) {
                        set.insert(field, value.clone());
                    }
                }
                let removed = fields.into_iter().filter(|(_, unsets)| *unsets);
                unset.extend(removed.map(|(field, _)| field));
            }
            self.framed.insert(row);
        }
    }

    pub(super) fn framed(&self, table: &str, row: &str) -> bool {
        self.framed.contains(&(table.to_owned(), row.to_owned()))
    }

    pub(super) fn get(&self, table: &str, row: &str) -> Option<&Wrote> {
        self.rows.get(&(table.to_owned(), row.to_owned()))
    }
}

pub(super) struct Subject<'a> {
    pub(super) mutation_id: &'a str,
    pub(super) envelope: Option<&'a PushView<'a>>,
    record: Option<&'a [u8]>,
    whole: &'a OnceCell<Push>,
    images: OnceCell<Images<'a>>,
    written: OnceCell<Written>,
    pub(super) left: Left,
}

impl<'a> Subject<'a> {
    pub(super) fn new(
        mutation_id: &'a str,
        queued: Option<(&'a [u8], &'a PushView<'a>)>,
        whole: &'a OnceCell<Push>,
    ) -> Self {
        Self {
            mutation_id,
            envelope: queued.map(|(_, envelope)| envelope),
            record: queued.map(|(record, _)| record),
            whole,
            images: OnceCell::new(),
            written: OnceCell::new(),
            left: Left::default(),
        }
    }

    pub(super) fn push(&self, txn: &Txn<'_>) -> Result<Option<&'a Push>, StorageError> {
        if let Some(push) = self.whole.get() {
            return Ok(Some(push));
        }
        let Some(record) = self.record else {
            return Ok(None);
        };
        let push = txn.queued_pushed(self.mutation_id, record)?;
        Ok(Some(self.whole.get_or_init(|| push)))
    }

    pub(super) fn images(&self, txn: &Txn<'_>) -> Result<&Images<'a>, StorageError> {
        if let Some(images) = self.images.get() {
            return Ok(images);
        }
        let images = Images::new(
            self.push(txn)?
                .map_or(&[], |push| push.after_images.as_slice()),
        );
        Ok(self.images.get_or_init(|| images))
    }

    pub(super) fn written(&self, txn: &Txn<'_>) -> Result<&Written, StorageError> {
        if let Some(written) = self.written.get() {
            return Ok(written);
        }
        let mut written = txn.queued_written(self.mutation_id)?.unwrap_or_default();
        // docs/spec/storage/outbox.md, Rejected
        let replayed = txn.queued_replayed(self.mutation_id)?.is_some();
        if replayed && !written.0.is_empty() {
            written = txn.replayed_written(written)?;
        }
        let mut written = Written::new(self.push(txn)?, &written);
        if replayed {
            written.cut(txn.push_framed(self.mutation_id)?);
        }
        Ok(self.written.get_or_init(|| written))
    }

    fn archive(&self, txn: &Txn<'_>) -> Result<Archive<'_>, StorageError> {
        let envelope = self.envelope.ok_or_else(|| {
            StorageError::Invariant("rejected push envelope is missing".to_owned())
        })?;
        Ok(Archive {
            mutation_id: self.mutation_id,
            time: envelope.mutation_time,
            left: &self.left,
            written: self.written(txn)?,
            refused: None,
            whole: false,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Refused<'a> {
    rejection: crate::types::Rejection,
    data: Option<&'a value::Value>,
}

impl<'a> Refused<'a> {
    pub(super) const fn of(
        rejection: crate::types::Rejection,
        data: Option<&'a value::Value>,
    ) -> Self {
        Self { rejection, data }
    }

    pub(super) const fn code(self) -> &'static str {
        self.rejection.code()
    }

    /// docs/spec/mutations/revisions.yaml, Called; docs/spec/fields/sealed.yaml, Quoted
    pub(super) fn failure(self, quotes: crate::Quotes) -> value::Value {
        let mut failure = value::Object::from([(
            "message",
            value::Value::String(self.rejection.code().to_owned()),
        )]);
        if let (crate::Quotes::Whole, Some(data)) = (quotes, self.data()) {
            failure.insert("data", data.into_owned());
        }
        value::Value::Object(failure)
    }

    fn write(self, row: &mut Fields) {
        row.insert(
            "code".to_owned(),
            value::Value::String(self.rejection.code().to_owned()),
        );
    }

    fn data(self) -> Option<std::borrow::Cow<'a, value::Value>> {
        match self.rejection {
            crate::types::Rejection::Inadmissible(refusal) => Some(std::borrow::Cow::Owned(
                value::Value::Object(value::Object::from([(
                    "refusal",
                    value::Value::String(refusal.code().to_owned()),
                )])),
            )),
            _ => self.data.map(std::borrow::Cow::Borrowed),
        }
    }

    /// docs/spec/mutations/revisions.yaml, Kept
    pub(super) fn listed(row: &Fields, data: Option<&value::Value>) -> Vec<u8> {
        let fields = || {
            let below = row.iter().take_while(|(name, _)| *name < "data");
            let above = row.iter().skip_while(|(name, _)| *name < "data");
            below.chain(data.map(|data| ("data", data))).chain(above)
        };
        let count = row.len() + usize::from(data.is_some());
        let mut measured = value::Writer::measure();
        value::Value::object(&mut measured, count, fields());
        let mut out = value::Writer::with_capacity(measured.size());
        value::Value::object(&mut out, count, fields());
        out.finish()
    }
}

impl Txn<'_> {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_list_retained(
        &self,
        settling: &Subject<'_>,
        refused: Option<Refused<'_>>,
        (retained, called): (
            &[crate::types::RetainedRevision],
            Option<(String, value::Value)>,
        ),
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        if retained.is_empty() {
            return Ok(None);
        }
        let archive = Archive {
            refused,
            ..settling.archive(self)?
        };
        self.rev_list_indexed(&archive, settling.images(self)?, (retained, called), now_ms)
    }

    pub(super) fn rev_list_archived(
        &self,
        archive: &Archive<'_>,
        images: &Images<'_>,
        retained: &[crate::types::RetainedRevision],
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        if retained.is_empty() {
            return Ok(None);
        }
        self.rev_list_indexed(archive, images, (retained, None), now_ms)
    }

    fn rev_list_indexed(
        &self,
        archive: &Archive<'_>,
        images: &Images<'_>,
        (retained, called): (
            &[crate::types::RetainedRevision],
            Option<(String, value::Value)>,
        ),
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        let def = self.store().def(REVISIONS)?;
        let mut doc_writes = Vec::with_capacity(retained.len());
        let mut places = Places::new();
        let data = archive.refused.and_then(Refused::data);
        // docs/spec/mutations/revisions.yaml, Called
        let mut called = called.zip(
            retained
                .iter()
                .map(|revision| revision.archived_rev_id.as_str())
                .max(),
        );
        for revision in retained {
            let rev_id = revision.archived_rev_id.as_str();
            let origin = match archive.refused {
                Some(_) => "rejected",
                None => "replaced",
            };
            let mut row = self.rev_listing(archive, images, revision, rev_id, origin)?;
            if let Some(((path, args), _)) = called.take_if(|(_, on)| *on == rev_id) {
                row.insert(
                    CALLED.to_owned(),
                    value::Value::Object(value::Object::from([
                        ("args", delivered(args)),
                        ("path", value::Value::String(path)),
                    ])),
                );
            }
            // docs/spec/mutations/revisions.yaml, Refused
            if archive.refused.is_some() {
                let place = match row.get("scope").or_else(|| row.get("rowId")) {
                    Some(value::Value::String(place)) => place.clone(),
                    _ => revision.local_document_id.clone(),
                };
                row.insert("place".to_owned(), value::Value::String(place.clone()));
                let newest = places.entry(place).or_default();
                if (newest.as_ref()).is_none_or(|(_, held)| held.as_str() < rev_id) {
                    *newest = Some((archive.time, rev_id.to_owned()));
                }
            }
            let id = self.rev_local_id(rev_id)?;
            doc_writes.push(DocWrite::encoded(
                &def,
                &id,
                std::borrow::Cow::Owned(Refused::listed(&row, data.as_deref())),
                now_ms,
            )?);
        }
        let mut batch = self.rev_carded(places, now_ms)?;
        batch.doc_writes.append(&mut doc_writes);
        self.commit(
            &mut batch,
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(Some)
    }

    /// docs/spec/mutations/revisions.yaml, Called
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_called(
        &self,
        mutation_id: &str,
        (path, args): (&str, value::Value),
        (code, failure): (&str, &value::Value),
        unread: bool,
    ) -> Result<CommitResult, StorageError> {
        let def = self.store().def(REVISIONS)?;
        let (now_ms, created) = {
            let mut clock = self.store().clock.lock();
            (clock.reading.now_ms(), clock.next())
        };
        let rev_id = super::snapshot::called_rev_id(mutation_id, path);
        let text = |text: &str| value::Value::String(text.to_owned());
        let mut row = Fields::new();
        row.insert("revId".to_owned(), text(&rev_id));
        row.insert("mutationId".to_owned(), text(mutation_id));
        row.insert("subject".to_owned(), text(CALLED));
        row.insert("path".to_owned(), text(path));
        // docs/spec/mutations/revisions.yaml, Refused
        row.insert("place".to_owned(), text(&rev_id));
        row.insert("origin".to_owned(), text("rejected"));
        row.insert("status".to_owned(), text("retained"));
        row.insert("createdAt".to_owned(), value::Value::Float64(created));
        row.insert("code".to_owned(), text(code));
        let mut data =
            value::Object::from([("args", delivered(args)), ("failure", failure.clone())]);
        // docs/spec/mutations/revisions.yaml, Called
        if unread {
            data.insert("unread", value::Value::Boolean(true));
        }
        row.insert("data".to_owned(), value::Value::Object(data));
        let id = self.rev_local_id(&rev_id)?;
        let mut batch = self.rev_carded(
            Places::from([(rev_id.clone(), Some((created, rev_id)))]),
            now_ms,
        )?;
        batch.doc_writes.push(DocWrite::encoded(
            &def,
            &id,
            std::borrow::Cow::Owned(value::Value::Object(row).encode()),
            now_ms,
        )?);
        // docs/spec/errors/codes.yaml, Settled
        self.commit(
            &mut batch,
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
    }

    /// docs/spec/mutations/revisions.yaml, Kept
    pub(super) fn rev_refused_value(
        &self,
        mutation_id: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        let rev_id = super::snapshot::refused_rev_id(mutation_id, table, local_id);
        let id = self.rev_local_id(&rev_id)?;
        self.doc_before(REVISIONS, &id)?
            .and_then(|row| match row.get("value") {
                Some(value::Value::Bytes(bytes)) => Some(
                    value::Value::decode(bytes)
                        .map_err(|refusal| StorageError::unread("a revision's value", &refusal)),
                ),
                _ => None,
            })
            .transpose()
    }

    /// docs/spec/mutations/revisions.yaml, Kept
    pub(super) fn rev_refused_held(
        &self,
        mutation_id: &str,
        table: &str,
        local_id: &str,
    ) -> Result<bool, StorageError> {
        Ok(self
            .read_rev(&RevKey {
                rev_id: super::snapshot::refused_rev_id(mutation_id, table, local_id),
                row: RowKey {
                    table: table.to_owned(),
                    document_id: local_id.to_owned(),
                },
            })?
            .is_some())
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(super) fn rev_refused(&self, mutation_id: &str) -> Result<bool, StorageError> {
        Ok(indexed(self, "by_mutationid", mutation_id)?
            .iter()
            .any(|row| row.get("origin").and_then(value::Value::as_str) == Some("rejected")))
    }

    /// docs/spec/mutations/revisions.yaml, Called
    #[cfg(feature = "counters")]
    pub(super) fn rev_called_args(
        &self,
        mutation_id: &str,
        path: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        for row in indexed(self, "by_mutationid", mutation_id)? {
            let (held, args) = match row.get(CALLED) {
                Some(call) => (call.get("path"), call.get("args")),
                None => (
                    row.get("path"),
                    row.get("data").and_then(|data| data.get("args")),
                ),
            };
            if held.and_then(value::Value::as_str) == Some(path) {
                return Ok(Some(args.cloned().unwrap_or(value::Value::Null)));
            }
        }
        Ok(None)
    }

    fn rev_local_id(&self, rev_id: &str) -> Result<String, StorageError> {
        let runtime = self.store().runtime(REVISIONS)?;
        let scan = super::documents::doc_scan(
            &runtime,
            Some("by_revid"),
            &[Bound::Eq {
                value: ColValue::Text(rev_id.to_owned()),
            }],
            false,
        )?;
        let hits =
            super::documents::doc_scan_run(self, &runtime, scan, 1, 0, &mut |_, _, _| Ok(true))?;
        Ok(hits
            .hits
            .first()
            .map_or_else(|| hashed(rev_id), |hit| hits.id(hit).to_owned()))
    }

    /// docs/spec/storage/ids.md, Unnamed; docs/spec/mutations/revisions.yaml, Stored, Scope
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_rewrite(
        &self,
        fields: &mut value::Value,
        bind: &mut crate::walk::Bind<'_>,
    ) -> Result<bool, StorageError> {
        let Some(table) = fields.get("table").and_then(value::Value::as_str) else {
            return Ok(false);
        };
        let tables = [table.to_owned()];
        let Some(runtime) = self.rev_runtime(&tables[0])? else {
            return Ok(false);
        };
        let mut changed = false;
        if let Some(value::Value::String(row)) = fields.get_mut("rowId")
            && let Some(filed) = bind(&tables, row)?
        {
            let was = std::mem::replace(row, filed.clone());
            if let Some(value::Value::String(place)) = fields.get_mut("place")
                && *place == was
            {
                *place = filed;
            }
            changed = true;
        }
        let Some(walk) = runtime.walk.as_ref() else {
            return Ok(changed);
        };
        if let Some(value::Value::Bytes(bytes)) = fields.get_mut("value") {
            let mut held = value::Value::decode(bytes)
                .map_err(|refusal| StorageError::unread("a revision's value", &refusal))?;
            if walk.rewrite(&mut held, bind)? {
                *bytes = held.encode();
                changed = true;
            }
        }
        if let Some(scope) = fields.get_mut("scope")
            && let Some(walk) = (runtime.def.scope.as_deref()).and_then(|name| walk.field(name))
            && walk.rewrite(scope, bind)?
        {
            changed = true;
            // docs/spec/mutations/revisions.yaml, Refused
            let scope = scope.clone();
            if let Some(place) = fields.get_mut("place") {
                *place = scope;
            }
        }
        Ok(changed)
    }

    /// docs/spec/storage/ids.md, Unnamed; docs/spec/principles.yaml, Cost
    #[inline(never)]
    pub(super) fn rev_rebound(
        &self,
        row: &[u8],
        bind: &mut crate::walk::Bind<'_>,
    ) -> Result<(), StorageError> {
        let unread = |refusal: value::Refusal| StorageError::unread("a revision", &refusal);
        let entries = value::Entries::new(row).map_err(unread)?;
        let field = |name: &str| {
            (entries.clone())
                .find(|(held, _)| *held == name)
                .map(|(_, bytes)| bytes)
        };
        let Some(table) = field("table")
            .map(value::Value::spelled)
            .transpose()
            .map_err(unread)?
            .flatten()
        else {
            return Ok(());
        };
        let Some(runtime) = self.rev_runtime(&table)? else {
            return Ok(());
        };
        if let Some(row) = field("rowId")
            .map(value::Value::spelled)
            .transpose()
            .map_err(unread)?
            .flatten()
        {
            bind(&[table.to_string()], &row)?;
        }
        let Some(walk) = runtime.walk.as_ref() else {
            return Ok(());
        };
        if let Some(value) = field("value") {
            let mut input = value::Reader::new(value);
            if input.byte().map_err(unread)? == value::Tag::BYTES {
                walk.rebound(input.slice().map_err(unread)?, bind)?;
            }
        }
        if let Some(scope) = field("scope")
            && let Some(walk) = (runtime.def.scope.as_deref()).and_then(|name| walk.field(name))
        {
            walk.rewrite(&mut value::Value::decode(scope).map_err(unread)?, bind)?;
        }
        Ok(())
    }

    fn rev_runtime(
        &self,
        table: &str,
    ) -> Result<Option<std::sync::Arc<super::documents::TableRuntime>>, StorageError> {
        match self.store().runtime(table) {
            Ok(runtime) => Ok(Some(runtime)),
            Err(StorageError::InvalidIdent(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    pub(super) fn rev_carded(
        &self,
        places: Places,
        now_ms: i64,
    ) -> Result<WriteBatch<'static>, StorageError> {
        let def = self.store().def(REVISIONS)?;
        let runtime = self.store().runtime(REVISIONS)?;
        let mut batch = WriteBatch::default();
        for (place, arrived) in places {
            let equal = |text: &str| Bound::Eq {
                value: ColValue::Text(text.to_owned()),
            };
            let scan = super::documents::doc_scan(
                &runtime,
                Some("by_origin_and_place_and_createdat_and_revid"),
                &[equal("rejected"), equal(&place)],
                true,
            )?;
            let hits =
                super::documents::doc_scan_run(self, &runtime, scan, 1, 0, &mut |_, _, _| {
                    Ok(true)
                })?;
            let mut named = arrived.clone();
            if let Some(hit) = hits.hits.first()
                && let Some(mut first) = self.doc_before(REVISIONS, hits.id(hit))?
                && let (Some(value::Value::Float64(at)), Some(value::Value::String(rev_id))) =
                    (first.get("createdAt"), first.get("revId"))
                && (arrived.as_ref())
                    .is_none_or(|(on, held)| (*on, held.as_str()) < (*at, rev_id.as_str()))
            {
                named = Some((*at, rev_id.clone()));
                if first.remove(DISMISSED).is_some() {
                    if arrived.is_some() {
                        batch.doc_writes.push(DocWrite::encoded(
                            &def,
                            hits.id(hit),
                            std::borrow::Cow::Owned(value::Value::Object(first).encode()),
                            now_ms,
                        )?);
                    } else {
                        named = None;
                    }
                }
            }
            let entry = self.rev_local_id(&noticed(&place))?;
            if let Some((created, rev_id)) = named {
                let text = |text: &str| value::Value::String(text.to_owned());
                let row = value::Object::from([
                    ("createdAt", value::Value::Float64(created)),
                    ("origin", text("unseen")),
                    ("refused", value::Value::String(rev_id)),
                    ("revId", text(&noticed(&place))),
                    ("subject", text("notice")),
                    ("place", value::Value::String(place)),
                ]);
                batch.doc_writes.push(DocWrite::encoded(
                    &def,
                    &entry,
                    std::borrow::Cow::Owned(value::Value::Object(row).encode()),
                    now_ms,
                )?);
            } else if self.doc_has(REVISIONS, &entry)? {
                batch.deletes.push(crate::types::DeleteIn {
                    table: REVISIONS.to_owned(),
                    id: entry,
                });
            }
        }
        Ok(batch)
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    pub(super) fn rev_recarded(
        &self,
        places: impl IntoIterator<Item = String>,
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        let places = places.into_iter().map(|place| (place, None)).collect();
        let mut batch = self.rev_carded(places, now_ms)?;
        if batch.doc_writes.is_empty() && batch.deletes.is_empty() {
            return Ok(None);
        }
        self.commit(
            &mut batch,
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(Some)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_pulled(
        &self,
        record: &mut std::borrow::Cow<'_, AuthoritativeRow>,
    ) -> Result<(), StorageError> {
        let Some(row) = &record.row else {
            return Ok(());
        };
        let text = |name: &str| {
            let field = value::Entries::new(row.bytes())
                .map_err(|refusal| {
                    StorageError::undecoded("a pulled revision", refusal.to_string())
                })?
                .find(|(held, _)| *held == name)
                .map(|(_, field)| value::Value::decode(field));
            match field {
                Some(Ok(value::Value::String(text))) => Ok(text),
                _ => Err(StorageError::undecoded(
                    "a pulled revision",
                    name.to_owned(),
                )),
            }
        };
        let rev_id = text("revId")?;
        let table = text("table")?;
        let hosted = text("rowId")?;
        let row_id = self.local_id_for_server(&table, &hosted)?.unwrap_or(hosted);
        let id = self.rev_local_id(&rev_id)?;
        let named = value::Value::String(row_id).encode();
        let bytes = row
            .patched(&mut [("rowId", Some(&named))])
            .map_err(|refusal| StorageError::undecoded("a pulled revision", refusal.to_string()))?;
        let owned = record.to_mut();
        owned.row = Some(value::Shared::new(bytes));
        owned.local_document_id = Some(id);
        Ok(())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_unmade(
        &self,
        settlement: &crate::types::RemoteSettlementWrite,
        made: &[crate::types::RemoteRevisionMap],
        settling: &Subject<'_>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let Some(envelope) = settling.envelope else {
            return Ok(Vec::new());
        };
        let made: FxHashMap<usize, &str> = made
            .iter()
            .map(|made| (made.ordinal, made.rev_id.as_str()))
            .collect();
        let unmade = (envelope.revision_checkpoints.iter().enumerate()).filter_map(
            |(ordinal, checkpoint)| {
                let rev_id = checkpoint.rev_id?;
                (made.get(&ordinal) != Some(&rev_id)).then_some(rev_id)
            },
        );
        let at = (settlement.expected_commit_seq, settlement.now_ms);
        self.rev_unmake(unmade, at, settling)
    }

    fn rev_unmake<'r>(
        &self,
        unmade: impl Iterator<Item = &'r str>,
        (commit_seq, now_ms): (i64, i64),
        settling: &Subject<'_>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let mut committed = Vec::new();
        for rev_id in unmade {
            let local_id = self.rev_local_id(rev_id)?;
            let (_, removed) = self.remote_settle_rejected_dirty(
                settling.mutation_id,
                (REVISIONS, &local_id, false),
                commit_seq,
                now_ms,
                settling,
            )?;
            committed.extend(removed);
        }
        Ok(committed)
    }

    /// docs/spec/storage/migration.md, Policy
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_cut(&self, cut: &[Push], now_ms: i64) -> Result<Vec<RowKey>, StorageError> {
        let identity = self.identity_key.read();
        let mut rows = Vec::new();
        for push in cut {
            let at = push.commit_seq;
            rows.extend(
                self.driver
                    .keys(&mut |keys| keys.dirty_revisions_at(&identity, at))?,
            );
        }
        let seqs: FxHashSet<i64> = cut.iter().map(|push| push.commit_seq).collect();
        for push in cut {
            let whole = OnceCell::new();
            let settling = Subject::new(&push.mutation_id, None, &whole);
            let made = push.revision_checkpoints.iter();
            for rev_id in made.filter_map(|checkpoint| checkpoint.rev_id.as_deref()) {
                let id = self.rev_local_id(rev_id)?;
                let moved = self.dirty_updated(REVISIONS, &id)?;
                let at = moved.filter(|at| seqs.contains(at));
                let at = at.unwrap_or(push.commit_seq);
                self.rev_unmake(std::iter::once(rev_id), (at, now_ms), &settling)?;
            }
        }
        let refused = crate::types::RemoteSettlementOutcome::Rejected {
            rejection: crate::types::Rejection::Rejected,
            schedules: Vec::new(),
            targets: Vec::new(),
            projections: Vec::new(),
        };
        for push in cut {
            self.rev_settle(push.commit_seq, &refused, now_ms)?;
        }
        Ok(rows)
    }

    /// docs/spec/sync/pages.yaml, Applied
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_settle(
        &self,
        commit_seq: i64,
        outcome: &crate::types::RemoteSettlementOutcome,
        now_ms: i64,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let identity = self.identity_key.read();
        let rows = self
            .driver
            .keys(&mut |keys| keys.dirty_revisions_at(&identity, commit_seq))?;
        let mut committed = Vec::new();
        if rows.is_empty() {
            return Ok(committed);
        }
        let def = self.store().def(REVISIONS)?;
        let mut places = std::collections::BTreeSet::new();
        for row in &rows {
            let head = self.remote_doc_read(REVISIONS, &row.document_id)?;
            // docs/spec/mutations/revisions.yaml, Refused
            if head.is_none() {
                let before = self.origin_device_take(REVISIONS, &row.document_id)?;
                let stands = self.doc_before(REVISIONS, &row.document_id)?;
                let text = |name: &str| {
                    let of = |row: &value::Value| row.get(name)?.as_str().map(str::to_owned);
                    (before.as_ref().and_then(of))
                        .or_else(|| stands.as_ref()?.get(name)?.as_str().map(str::to_owned))
                };
                let origin = text("origin");
                if devices_own(origin.as_deref()) {
                    places.extend(text("place"));
                    self.clear_pending_row(REVISIONS, &row.document_id)?;
                    if origin.as_deref() != Some("unseen") {
                        let refusal = match outcome {
                            crate::types::RemoteSettlementOutcome::Applied { .. } => stands,
                            crate::types::RemoteSettlementOutcome::Rejected { .. } => {
                                before.and_then(undismissed).or(stands)
                            }
                        };
                        committed.extend(self.rev_decided(
                            &def,
                            &row.document_id,
                            refusal,
                            now_ms,
                        )?);
                    }
                    continue;
                }
            }
            if let crate::types::RemoteSettlementOutcome::Applied { committed_at, .. } = outcome {
                let fresh = head.as_ref().zip(*committed_at);
                match committed_at {
                    Some(at) if fresh.is_none_or(|(head, at)| head.logical_clock < at) => {
                        if !self.remote_settle_unanswered(
                            REVISIONS,
                            &row.document_id,
                            commit_seq,
                            (*at, now_ms),
                            false,
                        )? {
                            self.rev_await(row, *at, now_ms)?;
                        }
                        continue;
                    }
                    Some(_) => {}
                    None => {
                        self.clear_pending_row(REVISIONS, &row.document_id)?;
                        continue;
                    }
                }
            }
            self.clear_pending_row(REVISIONS, &row.document_id)?;
            let Some(head) = head.filter(|head| head.server_base.is_some()) else {
                continue;
            };
            let row_value = self
                .origin_accepted_row(REVISIONS, &row.document_id)?
                .map(|row| value::Shared::from(&row));
            let mut record = AuthoritativeRow {
                table: REVISIONS.to_owned(),
                local_document_id: Some(row.document_id.clone()),
                server_document_id: head.server_document_id.clone(),
                plain_hash: head.server_base.clone().unwrap_or_default(),
                row: row_value,
                pairs: crate::types::Packed::default(),
                logical_clock: Some(head.logical_clock),
                received_time: now_ms,
            };
            let taken = record.row.take();
            committed.push(self.commit(
                &mut super::remote::adopt_batch(
                    &def,
                    &record,
                    taken,
                    &row.document_id,
                    &FxHashSet::default(),
                    false,
                )?,
                &CommitOptions {
                    source: CommitSource::Remote,
                    ..CommitOptions::default()
                },
            )?);
        }
        committed.extend(self.rev_recarded(places, now_ms)?);
        Ok(committed)
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    fn rev_decided(
        &self,
        def: &crate::types::TableDef,
        id: &str,
        row: Option<value::Object>,
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        let Some(row) = row else {
            self.items_lay(&std::collections::BTreeMap::from([(
                ("", id),
                super::documents::Carry::Retracted,
            )]))?;
            return Ok(None);
        };
        self.commit(
            &mut WriteBatch {
                doc_writes: vec![DocWrite::encoded(
                    def,
                    id,
                    std::borrow::Cow::Owned(value::Value::Object(row).encode()),
                    now_ms,
                )?],
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(Some)
    }

    fn rev_await(&self, row: &RowKey, committed_at: i64, now_ms: i64) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let Some(held) = keys.dirty_read(&identity, &row.table, &row.document_id)? else {
                return Ok(());
            };
            keys.dirty_write(
                &identity,
                (&row.table, &row.document_id),
                held.op,
                SETTLED,
                now_ms,
                Some(committed_at),
                None,
            )
        })
    }

    pub(super) fn rev_beneath(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
        existing: Option<&super::RowHead>,
    ) -> Result<bool, StorageError> {
        let Some(dirty) = self.read_dirty_head(REVISIONS, local_id)? else {
            return Ok(false);
        };
        if dirty
            .committed_at
            .zip(record.logical_clock)
            .is_some_and(|(committed, at)| at >= committed)
        {
            self.clear_pending_row(REVISIONS, local_id)?;
            return Ok(false);
        }
        if !matches!(record.order(existing), crate::types::RecordOrder::Stale) {
            let current_rev_id =
                existing.map_or_else(|| "main".to_owned(), |head| head.current_rev_id.clone());
            self.write_projection_head(record, local_id, existing, current_rev_id)?;
        }
        Ok(true)
    }

    /// docs/spec/mutations/revisions.yaml, Replicas
    pub(super) fn rev_release(
        &self,
        through: i64,
        limit: usize,
        projection: &mut crate::types::AuthoritativeApplyResult,
    ) -> Result<(usize, bool), StorageError> {
        let identity = self.identity_key.read();
        let rows = self
            .driver
            .keys(&mut |keys| keys.dirty_committed_through(&identity, through, limit))?;
        let now_ms = self.store().clock.lock().reading.now_ms();
        for row in &rows {
            self.clear_pending_row(&row.table, &row.document_id)?;
            match self.remote_doc_read(&row.table, &row.document_id)? {
                Some(head) => self.remote_settled_member(
                    &crate::types::RemoteMember {
                        table: row.table.clone(),
                        server_document_id: head.server_document_id,
                    },
                    projection,
                )?,
                None => projection.committed.extend(self.adopt_accepted_row(
                    &row.table,
                    &row.document_id,
                    None,
                    now_ms,
                    false,
                )?),
            }
        }
        let awaited = self
            .driver
            .keys(&mut |keys| keys.dirty_committed_any(&identity))?;
        Ok((rows.len(), awaited))
    }

    #[inline(never)]
    fn rev_listing(
        &self,
        archive: &Archive<'_>,
        images: &Images<'_>,
        revision: &crate::types::RetainedRevision,
        rev_id: &str,
        origin: &str,
    ) -> Result<Fields, StorageError> {
        let mutation_id = archive.mutation_id;
        let (table, local_id) = (revision.table.as_str(), revision.local_document_id.as_str());
        let text = |text: &str| value::Value::String(text.to_owned());
        let mut row = Fields::new();
        row.insert("revId".to_owned(), text(rev_id));
        row.insert("mutationId".to_owned(), text(mutation_id));
        // docs/spec/mutations/revisions.yaml, Called
        row.insert("subject".to_owned(), text("row"));
        row.insert("table".to_owned(), text(table));
        // docs/spec/storage/outbox.md, Rejected
        row.insert(
            "rowId".to_owned(),
            text(&self.rowed(table, local_id)?.filed),
        );
        row.insert("origin".to_owned(), text(origin));
        row.insert("status".to_owned(), text("retained"));
        row.insert("createdAt".to_owned(), value::Value::Float64(archive.time));
        if let Some(refused) = archive.refused {
            refused.write(&mut row);
        }
        let roomed = if !archive.whole
            && (self.room_rowed(table, local_id)? || archive.written.framed(table, local_id))
        {
            let accepted = self.origin_accepted_row(table, local_id)?;
            Some(self.room_archive(
                archive.written,
                (table, local_id),
                accepted.as_ref(),
                (images.get(table, local_id), archive.left),
            )?)
        } else {
            None
        };
        let image = roomed.as_ref().or_else(|| images.get(table, local_id));
        row.insert(
            "deleted".to_owned(),
            value::Value::Boolean(matches!(image, Some(Image::Deleted { .. }))),
        );
        if let Some(Image::Value {
            value,
            collaborative,
            ..
        }) = image
        {
            // docs/spec/mutations/revisions.yaml, Named
            let mut value = value.clone();
            if let value::Value::Object(fields) = &mut value {
                let left = archive.left.of(table, local_id);
                archive_left(fields, collaborative, &left);
                // docs/spec/storage/ids.md, Reached
                self.local_bind(table, fields)?;
                let held = self.doc_before(table, local_id)?;
                let def = self.store().def(table)?;
                // docs/spec/mutations/revisions.yaml, Scope
                if let Some(value::Value::String(scope)) = def
                    .scope
                    .as_ref()
                    .and_then(|scope| fields.get(scope.as_str()))
                {
                    row.insert("scope".to_owned(), value::Value::String(scope.clone()));
                }
                let merge = || def.merge_fields.iter().map(|field| field.field.as_str());
                // docs/spec/mutations/revisions.yaml, Denial
                if !archive.whole
                    && let Some(value::Value::Object(kept)) =
                        self.rev_refused_value(mutation_id, table, local_id)?
                {
                    archive_held(fields, merge(), Some(&kept));
                }
                archive_held(fields, merge(), held.as_ref());
            }
            row.insert("value".to_owned(), value::Value::Bytes(value.encode()));
        }
        Ok(row)
    }

    pub(super) fn rev_checkpoint_write(
        &self,
        state: &RevState,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.rev_write(&identity, state, now_ms)?;
            Ok(())
        })
    }

    pub(super) fn archive_current_rev(
        &self,
        table: &str,
        local_id: &str,
        write: Option<&str>,
        now_ms: i64,
    ) -> Result<Option<String>, StorageError> {
        let current_key = RevKey {
            rev_id: "main".to_owned(),
            row: RowKey {
                table: table.to_owned(),
                document_id: local_id.to_owned(),
            },
        };
        let Some(current) = self.read_rev(&current_key)? else {
            return Ok(None);
        };
        let archive_id = write.map_or_else(
            || super::snapshot::archive_rev_id(&current.snapshot),
            |write| super::snapshot::refused_rev_id(write, table, local_id),
        );
        let archived = RevState {
            key: RevKey {
                rev_id: archive_id,
                row: current.key.row,
            },
            snapshot: current.snapshot,
            lifecycle: crate::types::RevLifecycle::Archived {
                parent: current.key.rev_id,
            },
            updated_time: now_ms,
        };
        self.rev_checkpoint_write(&archived, now_ms)?;
        Ok(Some(archived.key.rev_id))
    }

    pub(super) fn detach_stale_projection_document(
        &self,
        record: &AuthoritativeRow,
        stale_id: &str,
        reroots: &mut Vec<crate::types::RetainedRevision>,
    ) -> Result<(), StorageError> {
        if self.row_has_pending_edit(&record.table, stale_id)? {
            self.materialize_dirty_head_for_row(&record.table, stale_id)?;
            if let Some(archived_rev_id) =
                self.archive_current_rev(&record.table, stale_id, None, record.received_time)?
            {
                reroots.push(crate::types::RetainedRevision {
                    table: record.table.clone(),
                    local_document_id: stale_id.to_owned(),
                    archived_rev_id,
                });
            }
        }
        self.rev_delete_current(&record.table, stale_id)?;
        self.fields_kept_clear(&record.table, stale_id)?;
        self.origin_base_forget(&record.table, stale_id)
    }

    pub(super) fn delete_stale_projection_rows(
        &self,
        table: &str,
        stale_document_ids: &FxHashSet<String>,
    ) -> Result<Option<CommitResult>, StorageError> {
        if stale_document_ids.is_empty() {
            return Ok(None);
        }
        let mut deletes = Vec::new();
        for stale_id in stale_document_ids {
            if self.row_has_pending_edit(table, stale_id)? {
                continue;
            }
            if self.doc_has(table, stale_id)? {
                deletes.push(crate::types::DeleteIn {
                    id: stale_id.clone(),
                    table: table.to_owned(),
                });
            }
        }
        if deletes.is_empty() {
            return Ok(None);
        }
        deletes.sort_by(|a, b| a.id.cmp(&b.id));
        let commit = self.commit(
            &mut WriteBatch {
                deletes,
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        Ok(Some(commit))
    }

    pub(super) fn row_has_pending_edit(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.dirty_has(&identity, table, document_id))
    }

    pub(super) fn rev_delete_current(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        self.clear_current_rev(table, document_id)?;
        self.clear_pending_row(table, document_id)?;
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.projection_delete(&identity, table, document_id))?;
        Ok(())
    }

    pub(super) fn clear_current_rev(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.rev_delete(&identity, (table, document_id), "main"))
    }

    pub(super) fn read_rev(&self, key: &RevKey) -> Result<Option<RevState>, StorageError> {
        let identity = self.identity_key.read();
        let stored = self
            .driver
            .keys(&mut |keys| keys.rev_read(&identity, key))?;
        if let Some(state) = stored {
            return Ok(Some(state));
        }
        if key.rev_id != "main" {
            return Ok(None);
        }
        let Some(projection) = self.remote_doc_read(&key.row.table, &key.row.document_id)? else {
            return Ok(None);
        };
        if projection.current_rev_id != key.rev_id {
            return Ok(None);
        }
        let row = self.materialized_doc_row(&key.row)?;
        let table = self.store().def(&key.row.table)?;
        Ok(Some(super::snapshot::projection_to_state(
            &key.row,
            Some(table.as_ref()),
            row.as_ref(),
            projection.updated_time,
        )?))
    }
}

/// docs/spec/mutations/revisions.yaml, Named;
/// docs/spec/mutations/revisions.yaml, Shown
pub(super) fn archive_collaborative(
    row: &mut value::Object,
    merge: &[String],
    plain: bool,
    own: Option<&value::Object>,
    left: &[(&str, &value::Value)],
) -> Vec<String> {
    let mut collaborative = Vec::new();
    for field in merge {
        if plain {
            put_path(row, field, None);
        }
        if let Some(image) = own.and_then(|own| at_path(own, field)) {
            put_path(row, field, Some(image.clone()));
            collaborative.push(field.clone());
        }
    }
    for (field, image) in left {
        put_path(row, field, Some((*image).clone()));
        collaborative.push((*field).to_owned());
    }
    collaborative
}

/// docs/spec/mutations/revisions.yaml, Named
fn archive_left(fields: &mut value::Object, named: &[String], left: &[(&str, &value::Value)]) {
    for field in named {
        if let Ok(at) = left.binary_search_by(|(at, _)| (*at).cmp(field.as_str()))
            && let Some((_, image)) = left.get(at)
        {
            put_path(fields, field, Some((*image).clone()));
        }
    }
}

/// docs/spec/mutations/revisions.yaml, `AfterImage`
fn archive_held<'f>(
    fields: &mut value::Object,
    merge: impl IntoIterator<Item = &'f str>,
    held: Option<&value::Object>,
) {
    for field in merge {
        if at_path(fields, field).is_none()
            && let Some(value) = held.and_then(|doc| at_path(doc, field))
        {
            put_path(fields, field, Some(value.clone()));
        }
    }
}

/// docs/spec/mutations/revisions.yaml, Archive;
/// docs/spec/mutations/revisions.yaml, Named
#[cfg(feature = "counters")]
#[must_use]
pub fn archived_nested() -> (bool, bool) {
    use value::{Object, Value};
    let text = |text: &str| Value::String(text.to_owned());
    let meta = |fields: &[(&str, &str)]| {
        let mut meta = Object::new();
        for (name, value) in fields {
            meta.insert(*name, text(value));
        }
        Value::Object(meta)
    };
    let nested = |fields: &Object, at: &str| match fields.get("meta") {
        Some(Value::Object(meta)) => meta.get(at).cloned(),
        _ => None,
    };
    let path = "meta.title".to_owned();
    let mut landed = Object::new();
    landed.insert("meta", meta(&[("title", "landed"), ("m", "kept")]));
    let mut own = Object::new();
    own.insert("meta", meta(&[("title", "own")]));
    archive_collaborative(
        &mut landed,
        std::slice::from_ref(&path),
        true,
        Some(&own),
        &[],
    );
    let roomed = nested(&landed, "title") == Some(text("own"))
        && nested(&landed, "m") == Some(text("kept"))
        && !landed.contains_key("meta.title");
    let mut refused = Object::new();
    refused.insert("meta", meta(&[("m", "kept")]));
    let mut held = Object::new();
    held.insert("meta", meta(&[("title", "held")]));
    let shown = text("mine");
    archive_left(
        &mut refused,
        std::slice::from_ref(&path),
        &[("meta.title", &shown)],
    );
    archive_held(&mut refused, [path.as_str()], Some(&held));
    let kept = nested(&refused, "title") == Some(shown) && !refused.contains_key("meta.title");
    (roomed, kept)
}
