//! docs/spec/storage/ids.md, Cost, Unnamed

use rustc_hash::FxHashMap;

/// docs/spec/storage/ids.md, Cost, Unnamed
#[derive(Debug, Clone)]
pub(crate) enum BoundIds {
    Row(KeptIds),
    Part(KeptIds),
}

impl BoundIds {
    pub(crate) const fn of(kept: KeptIds, overlaid: bool) -> Self {
        if overlaid {
            Self::Part(kept)
        } else {
            Self::Row(kept)
        }
    }
}

impl Default for BoundIds {
    fn default() -> Self {
        Self::Part(KeptIds::default())
    }
}

/// docs/spec/storage/ids.md, Cost, Unnamed
#[derive(Debug, Clone, Default)]
pub(crate) struct KeptIds(FxHashMap<String, Vec<KeptId>>);

/// docs/spec/storage/ids.md, Unnamed
#[derive(Debug, Clone)]
struct KeptId {
    sought: Vec<String>,
    unnamed: Vec<String>,
}

impl KeptIds {
    pub(crate) fn keep(&mut self, id: &str, sought: &[String], unnamed: Vec<String>) {
        if self.unnamed(id, sought).is_none() {
            let sought = sought.to_vec();
            (self.0.entry(id.to_owned()).or_default()).push(KeptId { sought, unnamed });
        }
    }

    pub(crate) fn unnamed(&self, id: &str, sought: &[String]) -> Option<&[String]> {
        (self.0.get(id)?.iter())
            .find(|kept| kept.sought == sought)
            .map(|kept| kept.unnamed.as_slice())
    }

    pub(crate) fn notes(&self) -> Vec<(String, String)> {
        (self.0.iter())
            .flat_map(|(id, kept)| kept.iter().map(move |kept| (id, kept)))
            .flat_map(|(id, kept)| kept.unnamed.iter().map(|table| (table.clone(), id.clone())))
            .collect()
    }
}
