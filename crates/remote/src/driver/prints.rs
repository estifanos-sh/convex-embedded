//! docs/spec/sync/pages.yaml, Fingerprint

use std::sync::Arc;

use storage::{Name, Namer, RemotePrint};

use crate::RemoteResult;
use crate::error::RemoteError;

/// docs/spec/sync/pages.yaml, Fingerprint, Rewritten
#[derive(Debug, Clone, Copy)]
struct Print {
    print: [u8; 8],
    name: Option<Name>,
}

/// docs/spec/sync/pages.yaml, Fingerprint
#[derive(Debug, Default)]
#[must_use]
pub(crate) struct Prints(Box<[Print]>);

impl Prints {
    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn name<'a>(
        names: &mut dyn Namer,
        rows: impl Iterator<Item = ([u8; 8], &'a str, &'a Arc<str>)>,
    ) -> Self {
        let mut prints = rows.collect::<Vec<_>>();
        prints.sort_unstable_by_key(|(print, ..)| *print);
        prints.dedup_by_key(|(print, ..)| *print);
        Self(
            prints
                .into_iter()
                .map(|(print, table, id)| Print {
                    print,
                    name: Some(names.name(table, id)),
                })
                .collect(),
        )
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn stored(names: &mut dyn Namer, prints: &[RemotePrint]) -> Self {
        Self::name(
            names,
            prints
                .iter()
                .map(|print| (print.print, &*print.table, &print.id)),
        )
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn fork(&self, names: &mut dyn Namer) -> Self {
        for name in self.named() {
            names.rename(name);
        }
        Self(self.0.clone())
    }

    fn named(&self) -> impl Iterator<Item = Name> + '_ {
        self.0.iter().filter_map(|print| print.name)
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn release(mut self, names: &mut dyn Namer) {
        for name in std::mem::take(&mut self.0)
            .iter()
            .filter_map(|print| print.name)
        {
            names.unname(name);
        }
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(crate) fn unprint(&mut self, names: &mut dyn Namer, print: [u8; 8]) {
        if let Some(name) = self
            .find(print)
            .and_then(|at| self.0.get_mut(at))
            .and_then(|held| held.name.take())
        {
            names.unname(name);
        }
    }

    fn find(&self, print: [u8; 8]) -> Option<usize> {
        self.0
            .binary_search_by(|held| {
                #[cfg(feature = "counters")]
                crate::UNPRINTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                held.print.cmp(&print)
            })
            .ok()
    }

    pub(crate) fn holds(&self, print: [u8; 8]) -> bool {
        self.find(print)
            .and_then(|at| self.0.get(at))
            .is_some_and(|held| held.name.is_some())
    }

    /// docs/spec/sync/pages.yaml, Known
    pub(crate) fn names(&self, names: &dyn Namer, print: [u8; 8], table: &str, id: &str) -> bool {
        self.find(print)
            .and_then(|at| self.0.get(at))
            .and_then(|held| held.name)
            .is_some_and(|name| {
                names.table(name).is_some_and(|held| **held == *table)
                    && names.id(name).is_some_and(|held| **held == *id)
            })
    }

    pub(crate) fn len(&self) -> usize {
        self.named().count()
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn printed<'a>(
        &'a self,
        names: &'a dyn Namer,
    ) -> impl Iterator<Item = ([u8; 8], &'a str, &'a str)> + 'a {
        self.0.iter().filter_map(|print| {
            let name = print.name?;
            Some((print.print, &**names.table(name)?, &**names.id(name)?))
        })
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn spell(&self, names: &dyn Namer) -> RemoteResult<Arc<[RemotePrint]>> {
        self.0
            .iter()
            .filter_map(|print| Some((print.print, print.name?)))
            .map(|(print, name)| {
                names
                    .spell(print, name)
                    .ok_or_else(|| RemoteError::protocol("a held print names no row"))
            })
            .collect()
    }
}

#[cfg(feature = "counters")]
impl Drop for Prints {
    fn drop(&mut self) {
        crate::UNRELEASED.fetch_add(self.len() as u64, std::sync::atomic::Ordering::Relaxed);
    }
}

/// docs/spec/sync/pages.yaml, Rewritten
#[cfg(feature = "counters")]
pub struct Unprinted(u32);

#[cfg(feature = "counters")]
impl Unprinted {
    #[must_use]
    pub const fn new(rows: u32) -> Self {
        Self(rows)
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    #[must_use]
    pub fn touched(&self) -> u64 {
        let mut names = Counted::default();
        let ids: Vec<Arc<str>> = (0..self.0).map(|at| Arc::from(at.to_string())).collect();
        let prints = |at: u32| {
            u64::from(at)
                .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                .to_be_bytes()
        };
        let mut page = Prints::name(
            &mut names,
            (0..self.0).zip(&ids).map(|(at, id)| (prints(at), "t", id)),
        );
        let before = crate::UNPRINTED.load(std::sync::atomic::Ordering::Relaxed);
        for at in 0..self.0 {
            page.unprint(&mut names, prints(at));
        }
        let touched = crate::UNPRINTED.load(std::sync::atomic::Ordering::Relaxed) - before;
        page.release(&mut names);
        touched / u64::from(self.0.max(1))
    }
}

/// docs/spec/sync/pages.yaml, Fingerprint
#[cfg(feature = "counters")]
#[derive(Default)]
struct Counted(Vec<Arc<str>>);

#[cfg(feature = "counters")]
impl Namer for Counted {
    fn name(&mut self, _: &str, id: &Arc<str>) -> Name {
        self.0.push(Arc::clone(id));
        Name {
            table: 0,
            record: u32::try_from(self.0.len() - 1).unwrap_or(u32::MAX),
        }
    }

    fn rename(&mut self, _: Name) {}

    fn unname(&mut self, _: Name) {}

    fn table(&self, _: Name) -> Option<&Arc<str>> {
        self.0.first()
    }

    fn id(&self, name: Name) -> Option<&Arc<str>> {
        self.0.get(name.record as usize)
    }
}
