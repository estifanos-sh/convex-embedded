//! docs/spec/fields/base.yaml, Unwritten

use std::collections::{BTreeMap, BTreeSet};

use crate::store::held::HeldPlace;

/// docs/spec/runtime/kernel.yaml, Acked
#[derive(Clone, Debug)]
pub struct Named {
    pub landing: u64,
    pub by: Option<Namers>,
}

/// docs/spec/runtime/kernel.yaml, Acked
#[derive(Clone, Debug, Default)]
pub struct Namers {
    /// docs/spec/runtime/tabs.yaml, Carried
    pub pages: Vec<String>,
    /// docs/spec/runtime/kernel.yaml, Acked, Passed
    pub held: bool,
}

/// docs/spec/fields/base.yaml, Unwritten
#[derive(Default)]
pub(super) struct Replaced {
    names: BTreeMap<u64, Vec<String>>,
    values: BTreeMap<u64, Kept>,
    /// docs/spec/principles.yaml, Cost
    fields: BTreeMap<String, BTreeSet<u64>>,
    /// docs/spec/principles.yaml, Cost
    filed: BTreeMap<u64, BTreeSet<u64>>,
}

pub(super) struct Kept {
    pub(super) place: HeldPlace,
    at: u64,
}

impl Kept {
    fn field(&self) -> String {
        super::reference(&self.place.table, &self.place.row, &self.place.name)
    }
}

impl Replaced {
    pub(super) fn renamed(self) -> Self {
        Self {
            names: self.names,
            ..Self::default()
        }
    }

    #[cfg(feature = "counters")]
    pub(super) fn len(&self) -> usize {
        self.values.len()
    }

    /// docs/spec/fields/floor.yaml, Retained
    pub(super) fn floor(&self) -> Option<u64> {
        self.names.keys().next().copied()
    }

    pub(super) fn named(&self, landing: u64) -> bool {
        self.names.contains_key(&landing)
    }

    pub(super) fn name(&mut self, landing: u64, pages: Vec<String>) {
        self.names.insert(landing, pages);
    }

    /// docs/spec/runtime/kernel.yaml, Acked
    pub(super) fn unname(&mut self, landing: u64) -> Vec<(u64, Kept)> {
        self.names.remove(&landing);
        let mut gone = Vec::new();
        for value in self.filed.remove(&landing).unwrap_or_default() {
            let Some(kept) = self.values.remove(&value) else {
                continue;
            };
            let field = kept.field();
            if let Some(landings) = self.fields.get_mut(&field) {
                landings.remove(&value);
                if landings.is_empty() {
                    self.fields.remove(&field);
                }
            }
            match self.namer(&field, value) {
                Some(at) => self.keep(value, Kept { at, ..kept }),
                None => gone.push((value, kept)),
            }
        }
        gone
    }

    fn spanned(&self, field: &str, landing: u64) -> std::ops::Range<u64> {
        let from = self
            .fields
            .get(field)
            .and_then(|landings| landings.range(..landing).next_back())
            .copied();
        from.unwrap_or(0)..landing
    }

    /// docs/spec/fields/base.yaml, Unwritten
    fn namer(&self, field: &str, landing: u64) -> Option<u64> {
        let (at, _) = self.names.range(self.spanned(field, landing)).next_back()?;
        Some(*at)
    }

    /// docs/spec/runtime/kernel.yaml, Acked
    pub(super) fn file(&mut self, landing: u64, place: HeldPlace) -> Option<Vec<String>> {
        let field = super::reference(&place.table, &place.row, &place.name);
        let at = self.namer(&field, landing)?;
        let pages: BTreeSet<&String> = self
            .names
            .range(self.spanned(&field, landing))
            .flat_map(|(_, pages)| pages)
            .collect();
        let pages = pages.into_iter().cloned().collect();
        self.keep(landing, Kept { place, at });
        Some(pages)
    }

    /// docs/spec/storage/lifecycle.yaml, Core
    pub(super) fn load(&mut self, landing: u64, place: HeldPlace) {
        let field = super::reference(&place.table, &place.row, &place.name);
        let at = self
            .namer(&field, landing)
            .unwrap_or_else(|| landing.saturating_sub(1));
        self.keep(landing, Kept { place, at });
    }

    pub(super) fn keep(&mut self, landing: u64, kept: Kept) {
        self.fields.entry(kept.field()).or_default().insert(landing);
        self.filed.entry(kept.at).or_default().insert(landing);
        self.values.insert(landing, kept);
    }

    pub(super) fn lift(&mut self, landing: u64) -> Option<Kept> {
        let kept = self.values.remove(&landing)?;
        let field = kept.field();
        if let Some(landings) = self.fields.get_mut(&field) {
            landings.remove(&landing);
            if landings.is_empty() {
                self.fields.remove(&field);
            }
        }
        if let Some(values) = self.filed.get_mut(&kept.at) {
            values.remove(&landing);
            if values.is_empty() {
                self.filed.remove(&kept.at);
            }
        }
        Some(kept)
    }

    /// docs/spec/fields/base.yaml, Unwritten; docs/spec/runtime/kernel.yaml, Passed
    pub(super) fn shown(&self, field: &str, handed: Option<u64>, gone: u64) -> (u64, Option<u64>) {
        let handed = handed.unwrap_or(u64::MAX);
        let (from, since) = self.fields.get(field).map_or((None, None), |landings| {
            (
                landings.range(..=handed).next_back().copied(),
                (landings.range(handed..).copied()).find(|landing| *landing > handed),
            )
        });
        let from = from.unwrap_or(0);
        let named = self.names.range(from..).next();
        (
            from.max(named.map_or(gone, |(named, _)| gone.min(*named))),
            since,
        )
    }

    pub(super) fn field(&mut self, field: &str) -> Vec<(u64, Kept)> {
        let landings = self.fields.get(field).cloned().unwrap_or_default();
        landings
            .into_iter()
            .filter_map(|landing| Some((landing, self.lift(landing)?)))
            .collect()
    }
}
