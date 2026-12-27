pub(crate) mod view;

use super::{
    AuthoritativeRow, DeleteIn, DocWrite, EmbeddedStore, FxHashMap, FxHashSet, IdMap,
    IdMappingContent, StorageError, TableDef, WriteBatch,
};

mod adopt;
mod doc;
mod queued;
mod settle;

impl EmbeddedStore {
    pub(super) fn observe_clock(&self, value: Option<i64>) {
        if let Some(value) = value {
            self.clock.lock().observe(crate::clock::creation(value));
        }
    }
}

pub(super) fn adopt_batch(
    table: &TableDef,
    record: &AuthoritativeRow,
    row: Option<value::Shared>,
    local_id: &str,
    stale_document_ids: &FxHashSet<String>,
    filed: bool,
) -> Result<WriteBatch<'static>, StorageError> {
    let delete = |id: &str| DeleteIn {
        id: id.to_owned(),
        table: record.table.clone(),
    };
    let mapping = |mapping: IdMappingContent| IdMap {
        created_time: record.received_time,
        local_id: local_id.to_owned(),
        mapping,
        table: record.table.clone(),
        updated_time: record.received_time,
    };
    Ok(match row {
        Some(row) => WriteBatch {
            doc_writes: vec![DocWrite::encoded(
                table,
                local_id,
                std::borrow::Cow::Borrowed(row.bytes()),
                record.received_time,
            )?],
            id_mappings: if filed {
                Vec::new()
            } else {
                vec![mapping(IdMappingContent::Mapped {
                    convex_id: record.server_document_id.clone(),
                })]
            },
            deletes: stale_document_ids.iter().map(|id| delete(id)).collect(),
            ..WriteBatch::default()
        },
        None => WriteBatch {
            id_mappings: vec![mapping(IdMappingContent::Deleted {
                convex_id: Some(record.server_document_id.clone()),
            })],
            deletes: std::iter::once(local_id)
                .chain(stale_document_ids.iter().map(String::as_str))
                .collect::<FxHashSet<_>>()
                .into_iter()
                .map(delete)
                .collect(),
            ..WriteBatch::default()
        },
    })
}

/// docs/spec/storage/ids.md, First; docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(super) struct Found {
    pub(super) mapping: Option<IdMap>,
}

/// docs/spec/storage/ids.md, Cost
#[derive(Default)]
pub(super) struct Ids(FxHashMap<String, FxHashMap<String, Resolved>>);

/// docs/spec/storage/ids.md, Cost
pub(super) enum Resolved {
    Local(String),
    Unmapped,
}

impl Ids {
    pub(super) fn get(&self, table: &str, hosted: &str) -> Option<&Resolved> {
        self.0.get(table)?.get(hosted)
    }

    pub(super) fn file(&mut self, table: &str, hosted: &str, filing: Resolved) {
        let filed = match self.0.get_mut(table) {
            Some(filed) => filed,
            None => self.0.entry(table.to_owned()).or_default(),
        };
        filed.insert(hosted.to_owned(), filing);
    }
}

impl Resolved {
    pub(super) fn local(&self) -> Option<&str> {
        match self {
            Self::Local(local) => Some(local),
            Self::Unmapped => None,
        }
    }
}

#[must_use]
pub(super) fn remote_doc_id_encode(table: &str, server_document_id: &str) -> String {
    let mut hash = value::Hasher::new(value::Domain::PROJECTION_LOCAL_ID);
    hash.bytes(table.as_bytes())
        .bytes(server_document_id.as_bytes());
    let mut bits = [0; 16];
    bits.copy_from_slice(&hash.finish()[..16]);
    value::Minted { table, bits }.text()
}
