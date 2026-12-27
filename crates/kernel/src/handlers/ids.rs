//! docs/spec/runtime/dispatch.yaml, Prefixed

use rustc_hash::FxHashMap;
use storage::StorageError;
use value::{DocId, Entropy, Minted, Value};

/// docs/spec/runtime/dispatch.yaml, Prefixed; docs/spec/fields/ids.yaml, Prefix
pub(crate) struct Ids {
    /// docs/spec/fields/ids.yaml, Prefix
    next: u64,
    /// docs/spec/runtime/dispatch.yaml, Harness
    #[cfg(feature = "counters")]
    pub(crate) forged: Option<[u8; 8]>,
}

impl Ids {
    /// docs/spec/fields/ids.yaml, Prefix
    pub(crate) fn drawn(entropy: &mut Entropy) -> Self {
        let mut start = [0u8; 8];
        start.copy_from_slice(&entropy.read()[..8]);
        Self {
            next: u64::from_le_bytes(start) >> 12,
            #[cfg(feature = "counters")]
            forged: None,
        }
    }

    pub(crate) fn fresh(
        &mut self,
        store: &storage::Step<'_>,
        table: &str,
    ) -> Result<String, StorageError> {
        let prefix = store.held().minting()?;
        #[cfg(feature = "counters")]
        if let Some(forged) = self.forged.take() {
            let mut bits = [0u8; 16];
            bits[..8].copy_from_slice(&forged);
            bits[8..].copy_from_slice(&(1u64 << 40).to_be_bytes());
            return Ok(Minted { table, bits }.text());
        }
        let counter = self.next;
        self.next = counter.saturating_add(1);
        let mut bits = [0u8; 16];
        bits[..8].copy_from_slice(&prefix);
        bits[8..].copy_from_slice(&counter.to_be_bytes());
        Ok(Minted { table, bits }.text())
    }
}

/// docs/spec/runtime/dispatch.yaml, Prefixed
pub(crate) fn filed(store: &storage::Step<'_>, value: &mut Value) -> Result<(), StorageError> {
    let mut filed = FxHashMap::default();
    let mut refused = None;
    value.held_minted(&mut |text| {
        if refused.is_some() {
            return;
        }
        let Some((table, id)) = value::RowId::decode(text).and_then(|id| Some((id.table()?, id)))
        else {
            return;
        };
        match store.ids().resolve(table, id) {
            Ok(filing) if filing.id() != text => {
                filed.insert(text.to_owned(), filing.into_id());
            }
            Ok(_) => {}
            Err(error) => refused = Some(error),
        }
    });
    if let Some(error) = refused {
        return Err(error);
    }
    if !filed.is_empty() {
        value.rename(&|text| filed.get(text).cloned());
    }
    Ok(())
}

pub(crate) fn at<T>(
    store: &storage::Step<'_>,
    table: &str,
    text: &str,
    read: impl FnOnce(DocId) -> Result<Option<T>, StorageError>,
) -> Result<Option<T>, StorageError> {
    store.ids().within(table, text)?.map_or(Ok(None), read)
}

type Within<'w> = dyn Fn(&str, &str) -> Result<Option<DocId>, StorageError> + 'w;

/// docs/spec/storage/layout.md, Names
pub(crate) fn docs<'r>(
    rows: impl IntoIterator<Item = (&'r str, &'r str)>,
    within: &Within<'_>,
) -> Result<Vec<DocId>, StorageError> {
    rows.into_iter()
        .filter_map(|(table, id)| within(table, id).transpose())
        .collect()
}

/// docs/spec/runtime/dispatch.yaml, Located
pub(crate) fn filing(store: &storage::Step<'_>, text: &str) -> Result<String, StorageError> {
    value::RowId::decode(text).map_or_else(
        || Ok(text.to_owned()),
        |id| Ok(store.ids().resolve("_storage", id)?.into_id()),
    )
}

/// docs/spec/fields/lineage.yaml, Row
pub(crate) fn lineage(
    store: &storage::Step<'_>,
    table: &str,
    text: &str,
) -> Result<String, StorageError> {
    value::RowId::decode(text)
        .map_or_else(|| Ok(text.to_owned()), |id| store.ids().lineage(table, id))
}

/// docs/spec/storage/ids.md, Reached
pub(crate) fn reached(
    store: &storage::Step<'_>,
    tables: &[String],
    id: &str,
) -> Result<Option<String>, StorageError> {
    let Some(row @ value::RowId::Hosted { .. }) = value::RowId::decode(id) else {
        return Ok(None);
    };
    for table in tables {
        match store.ids().resolve(table, row)? {
            storage::Locus::Unbound { .. } => {}
            filing => return Ok(Some(filing.into_id())),
        }
    }
    Ok(None)
}
