//! docs/spec/storage/ids.md, Behind

use std::borrow::Cow;
use std::collections::HashMap;

use storage::Locus;

use crate::{RemoteResult, push::PushEnvelope};

/// docs/spec/storage/ids.md, Behind
#[derive(Default)]
pub(in crate::driver) struct Ids {
    resolved: HashMap<String, Locus<'static>>,
}

impl Ids {
    fn resolve(
        &mut self,
        store: &storage::Step<'_>,
        table: &str,
        text: &str,
    ) -> RemoteResult<Option<Cow<'_, Locus<'static>>>> {
        let Some(id) = minted(text) else {
            return Ok(None);
        };
        if id.table() != Some(table) {
            return Ok(filing(store, table, text)?.map(|locus| Cow::Owned(locus.into_owned())));
        }
        if !self.resolved.contains_key(text) {
            let Some(locus) = filing(store, table, text)? else {
                return Ok(None);
            };
            self.resolved.insert(text.to_owned(), locus.into_owned());
        }
        Ok(self.resolved.get(text).map(Cow::Borrowed))
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(in crate::driver) fn hosted(
        &mut self,
        store: &storage::Step<'_>,
        table: &str,
        text: &str,
    ) -> RemoteResult<Option<String>> {
        Ok(match self.resolve(store, table, text)? {
            Some(Cow::Owned(locus)) => locus.hosted(),
            Some(Cow::Borrowed(
                Locus::Hosted { 0: hosted, .. }
                | Locus::Minted {
                    hosted: Some(hosted),
                    ..
                },
            )) => Some(hosted.clone()),
            Some(Cow::Borrowed(_)) | None => None,
        })
    }
}

/// docs/spec/storage/ids.md, Behind
pub(in crate::driver) struct Resolved<'s, 'b> {
    pub(in crate::driver) store: &'s storage::Step<'b>,
    ids: Ids,
}

impl<'s, 'b> Resolved<'s, 'b> {
    pub(in crate::driver) fn new(store: &'s storage::Step<'b>) -> Self {
        Self {
            store,
            ids: Ids::default(),
        }
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(in crate::driver) fn named(&mut self, text: &str) -> RemoteResult<Option<Locus<'static>>> {
        let Some(id) = minted(text) else {
            return Ok(None);
        };
        let table = id.table().unwrap_or_default();
        Ok(self
            .ids
            .resolve(self.store, table, text)?
            .map(Cow::into_owned))
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(in crate::driver) fn hosted(
        &mut self,
        table: &str,
        text: &str,
    ) -> RemoteResult<Option<String>> {
        self.ids.hosted(self.store, table, text)
    }

    /// docs/spec/sync/remote.yaml, Batched
    pub(in crate::driver) fn bind(&mut self, value: &mut value::Value) -> RemoteResult<()> {
        match value {
            value::Value::String(text) => {
                if let Some(hosted) = self.named(text)?.and_then(Locus::hosted) {
                    *text = hosted;
                }
            }
            value::Value::Array(items) => {
                for item in items {
                    self.bind(item)?;
                }
            }
            value::Value::Object(fields) => {
                let mut renamed = Vec::new();
                for (key, field) in fields.iter_mut() {
                    self.bind(field)?;
                    if let Some(hosted) = self.named(key)?.and_then(Locus::hosted) {
                        renamed.push((key.to_owned(), hosted));
                    }
                }
                for (from, to) in renamed {
                    if let Some(held) = fields.remove(&from) {
                        fields.insert(to, held);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// docs/spec/storage/ids.md, Behind
pub(in crate::driver) fn bind(
    ids: &mut Resolved<'_, '_>,
    envelope: &mut PushEnvelope,
) -> RemoteResult<bool> {
    let mut revisions = envelope
        .revision_checkpoints
        .iter()
        .filter_map(|checkpoint| checkpoint.revision.as_ref());
    if ids
        .store
        .files()
        .waits(&envelope.args, &envelope.files, &mut revisions)?
    {
        return Ok(false);
    }
    ids.bind(&mut envelope.args)?;
    for (table, row_id) in &mut envelope.reads {
        if let Some(hosted) = ids.hosted(table, row_id)? {
            *row_id = hosted;
        }
    }
    for image in &mut envelope.sealed {
        if let Some(hosted) = ids.hosted(&image.table, &image.row)? {
            image.row = hosted;
        }
    }
    for file in &mut envelope.files {
        if let Some(hosted) = ids.named(&file.storage_id)?.and_then(Locus::hosted) {
            file.storage_id = hosted;
        }
    }
    let mut inserted: HashMap<(&str, &str), usize> = HashMap::new();
    if !envelope.revision_checkpoints.is_empty() {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for insert in &envelope.inserts {
            #[cfg(feature = "counters")]
            crate::PLACES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let count = counts.entry(insert.table.as_str()).or_default();
            inserted
                .entry((insert.table.as_str(), insert.local_id.as_str()))
                .or_insert(*count);
            *count += 1;
        }
    }
    for checkpoint in &mut envelope.revision_checkpoints {
        if let Some(revision) = &mut checkpoint.revision {
            ids.bind(revision)?;
        }
        if let Some(hosted) = ids.hosted(&checkpoint.table, &checkpoint.row_id)? {
            checkpoint.row_id = hosted;
        } else if checkpoint.revision.is_none() {
            checkpoint.insert = inserted
                .get(&(checkpoint.table.as_str(), checkpoint.row_id.as_str()))
                .copied();
        }
    }
    let mut written = Vec::with_capacity(envelope.written.len());
    for (table, mut row_id) in envelope.written.drain(..) {
        match ids.named(&row_id)? {
            Some(Locus::Minted { hosted: None, .. }) => continue,
            Some(filing) => {
                if let Some(hosted) = filing.hosted() {
                    row_id = hosted;
                }
            }
            None => {}
        }
        written.push((table, row_id));
    }
    envelope.written = written;
    Ok(true)
}

/// docs/spec/sync/remote.yaml, Batched
fn minted(text: &str) -> Option<value::RowId<'_>> {
    value::RowId::decode(text).filter(|id| id.table().is_some())
}

/// docs/spec/sync/remote.yaml, Batched
pub(super) fn filing<'a>(
    store: &storage::Step<'_>,
    table: &str,
    row_id: &'a str,
) -> RemoteResult<Option<Locus<'a>>> {
    Ok(match minted(row_id) {
        Some(id) => {
            #[cfg(feature = "counters")]
            crate::RESOLVED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            #[cfg(feature = "counters")]
            crate::Resolutions::resolved(table, row_id);
            Some(store.ids().resolve(table, id)?)
        }
        None => None,
    })
}

/// docs/spec/storage/outbox.md, Rejected
pub(super) fn filed(store: &storage::Step<'_>, table: &str, row_id: &str) -> RemoteResult<String> {
    if let Some(filed) = filing(store, table, row_id)? {
        return Ok(filed.into_id());
    }
    Ok(match value::RowId::decode(row_id) {
        Some(id) => store.ids().resolve(table, id)?.into_id(),
        None => row_id.to_owned(),
    })
}
