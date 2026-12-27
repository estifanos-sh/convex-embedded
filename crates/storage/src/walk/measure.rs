//! docs/spec/runtime/limits/documents.yaml, Measured

use std::collections::BTreeMap;
use std::sync::Arc;

use value::{Minted, Object, Refusal, Value};

use super::Walk;
use crate::keyspace::hosted::Hosted;

/// docs/spec/fields/lineage.yaml, Packed
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Named<'w> {
    pub(crate) table: &'w str,
    bits: [u8; 16],
}

impl Named<'_> {
    const fn length(&self) -> usize {
        Minted {
            table: self.table,
            bits: self.bits,
        }
        .length()
    }
}

pub(crate) struct Measure<'w> {
    walk: &'w Walk,
    lengths: BTreeMap<&'w str, usize>,
}

static UNWALKED: Walk = Walk::NONE;

impl<'w> Measure<'w> {
    pub(crate) fn new(walk: Option<&'w Walk>) -> Self {
        Self {
            walk: walk.unwrap_or(&UNWALKED),
            lengths: BTreeMap::new(),
        }
    }

    pub(crate) fn object(&self, fields: &Object) -> Vec<Named<'w>> {
        let mut ids = Vec::new();
        Self::named(&[self.walk], fields.iter(), &mut ids);
        ids
    }

    /// docs/spec/fields/lineage.yaml, Counted
    pub(crate) fn plain(
        &self,
        fields: &Object,
        merged: &[Arc<str>],
        audience: Option<&str>,
    ) -> (Vec<Named<'w>>, Option<(&'w str, u32)>) {
        let mut ids = Vec::new();
        let plain = (fields.iter())
            .filter(|(name, _)| merged.binary_search_by(|held| (**held).cmp(name)).is_err());
        Self::named(&[self.walk], plain, &mut ids);
        let own = audience.and_then(|field| {
            let table = self.walk.field(field)?.tables().first()?;
            let hosted = Hosted::decode(fields.get(field)?.as_str()?)?;
            Some((&**table, hosted))
        });
        ids.extend(own.as_ref().map(|(table, hosted)| Named {
            table,
            bits: hosted.internal,
        }));
        ids.sort_unstable();
        ids.dedup();
        (ids, own.map(|(table, hosted)| (table, hosted.table)))
    }

    pub(crate) fn stored(&self, fields: value::Fields<'_>) -> Result<Vec<Named<'w>>, Refusal> {
        let (mut ids, mut inner) = (Vec::new(), Vec::new());
        for (name, bytes) in fields {
            inner.clear();
            inner.extend(self.walk.under(Some(name)));
            if !inner.is_empty() {
                Self::found(&inner, &Value::decode(bytes)?, &mut ids);
            }
        }
        Ok(ids)
    }

    pub(crate) fn unknown(&self, ids: &[Named<'w>]) -> Vec<&'w str> {
        let mut unknown: Vec<&'w str> = (ids.iter())
            .map(|id| id.table)
            .filter(|table| !self.lengths.contains_key(table))
            .collect();
        unknown.sort_unstable();
        unknown.dedup();
        unknown
    }

    pub(crate) fn learn(&mut self, table: &'w str, length: usize) {
        self.lengths.entry(table).or_insert(length);
    }

    pub(crate) fn excess(&self, ids: &[Named<'_>]) -> usize {
        ids.iter()
            .map(|id| {
                let length = id.length();
                let hosted = self.lengths.get(id.table).copied().unwrap_or(length);
                length.saturating_sub(hosted)
            })
            .sum()
    }

    fn named<'v>(
        walks: &[&'w Walk],
        fields: impl Iterator<Item = (&'v str, &'v Value)>,
        out: &mut Vec<Named<'w>>,
    ) {
        let mut inner = Vec::new();
        for (name, field) in fields {
            inner.clear();
            inner.extend(walks.iter().flat_map(|walk| walk.under(Some(name))));
            Self::found(&inner, field, out);
        }
    }

    fn found(walks: &[&'w Walk], value: &Value, out: &mut Vec<Named<'w>>) {
        if walks.is_empty() {
            return;
        }
        match value {
            Value::String(text) => out.extend(Minted::decode(text).and_then(|minted| {
                (walks.iter().flat_map(|walk| walk.tables()))
                    .find(|table| **table == minted.table)
                    .map(|table| Named {
                        table,
                        bits: minted.bits,
                    })
            })),
            Value::Object(object) => Self::named(walks, object.iter(), out),
            Value::Array(items) => {
                let inner: Vec<_> = walks.iter().flat_map(|walk| walk.under(None)).collect();
                for item in items {
                    Self::found(&inner, item, out);
                }
            }
            _ => {}
        }
    }
}
