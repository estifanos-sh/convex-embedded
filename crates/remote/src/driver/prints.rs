//! docs/spec/sync/pages.yaml, Fingerprint

use std::sync::Arc;

use storage::{Name, Namer, RemotePrint};

use crate::RemoteResult;
use crate::error::RemoteError;

/// docs/spec/sync/pages.yaml, Fingerprint, Rewritten
#[derive(Debug, Clone, Copy)]
struct Print {
    bytes: [u8; 8],
    name: Name,
    /// docs/spec/sync/pages.yaml, Rewritten
    rewritten: bool,
}

impl Print {
    fn spell(&self, names: &dyn Namer) -> RemoteResult<RemotePrint> {
        names
            .spell(self.bytes, self.name, self.rewritten)
            .ok_or_else(|| RemoteError::protocol("a held print names no row"))
    }
}

/// docs/spec/sync/pages.yaml, Fingerprint
#[derive(Debug, Default)]
#[must_use]
pub(crate) struct Prints(Box<[Print]>);

impl Prints {
    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn name<'a>(
        names: &mut dyn Namer,
        rows: impl Iterator<Item = ([u8; 8], &'a str, &'a Arc<str>, bool)>,
    ) -> Self {
        let mut prints = rows.collect::<Vec<_>>();
        prints.sort_unstable_by_key(|(print, ..)| *print);
        prints.dedup_by_key(|(print, ..)| *print);
        Self(
            prints
                .into_iter()
                .map(|(print, table, id, rewritten)| Print {
                    bytes: print,
                    name: names.name(table, id),
                    rewritten,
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
                .map(|print| (print.print, &*print.table, &print.id, print.rewritten)),
        )
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn fork(&self, names: &mut dyn Namer) -> Self {
        for name in self.named() {
            names.rename(name);
        }
        Self(self.0.clone())
    }

    /// docs/spec/sync/pages.yaml, Lent
    pub(crate) fn lent(&self, names: &mut dyn Namer) -> Self {
        let lent = self.held().copied().collect::<Box<[Print]>>();
        for print in &lent {
            names.rename(print.name);
        }
        Self(lent)
    }

    /// docs/spec/sync/pages.yaml, Lent
    pub(crate) fn lists(&self, names: &dyn Namer, id: &str) -> bool {
        self.held()
            .any(|held| names.id(held.name).is_some_and(|held| **held == *id))
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`
    pub(crate) fn stale(&self, names: &mut dyn Namer) -> Self {
        let mut stale = self.fork(names);
        for print in &mut stale.0 {
            print.rewritten = true;
        }
        stale
    }

    fn named(&self) -> impl Iterator<Item = Name> + '_ {
        self.0.iter().map(|print| print.name)
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn release(mut self, names: &mut dyn Namer) {
        for print in std::mem::take(&mut self.0) {
            names.unname(print.name);
        }
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(crate) fn unprint(&mut self, print: [u8; 8]) {
        if let Some(held) = self.find(print).and_then(|at| self.0.get_mut(at)) {
            held.rewritten = true;
        }
    }

    fn find(&self, print: [u8; 8]) -> Option<usize> {
        self.0
            .binary_search_by(|held| {
                #[cfg(feature = "counters")]
                crate::UNPRINTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                held.bytes.cmp(&print)
            })
            .ok()
    }

    pub(crate) fn holds(&self, print: [u8; 8]) -> bool {
        self.find(print)
            .and_then(|at| self.0.get(at))
            .is_some_and(|held| !held.rewritten)
    }

    /// docs/spec/sync/pages.yaml, Known
    pub(crate) fn names(&self, names: &dyn Namer, print: [u8; 8], table: &str, id: &str) -> bool {
        self.find(print)
            .and_then(|at| self.0.get(at))
            .filter(|held| !held.rewritten)
            .is_some_and(|held| {
                names.table(held.name).is_some_and(|held| **held == *table)
                    && names.id(held.name).is_some_and(|held| **held == *id)
            })
    }

    pub(crate) const fn len(&self) -> usize {
        self.0.len()
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn printed<'a>(
        &'a self,
        names: &'a dyn Namer,
    ) -> impl Iterator<Item = ([u8; 8], &'a str, &'a str)> + 'a {
        self.held().filter_map(|held| {
            let (table, id) = (names.table(held.name)?, names.id(held.name)?);
            Some((held.bytes, &**table, &**id))
        })
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/pages.yaml, Rewritten
    pub(crate) fn members<'a>(
        &'a self,
        names: &'a dyn Namer,
    ) -> impl Iterator<Item = (&'a Arc<str>, &'a Arc<str>)> + 'a {
        self.0
            .iter()
            .filter_map(|held| Some((names.table(held.name)?, names.id(held.name)?)))
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn spell(&self, names: &dyn Namer) -> RemoteResult<Arc<[RemotePrint]>> {
        self.0.iter().map(|print| print.spell(names)).collect()
    }

    /// docs/spec/sync/pages.yaml, Unchanged
    pub(crate) fn moved(
        &self,
        names: &dyn Namer,
        after: &Self,
        items: usize,
    ) -> RemoteResult<storage::Membership> {
        fn row(print: &RemotePrint) -> (&str, &str) {
            (&print.table, &print.id)
        }
        let (mut gone, mut came) = (Vec::new(), Vec::new());
        let (mut before, mut now) = (self.0.iter().peekable(), after.0.iter().peekable());
        loop {
            match (before.peek(), now.peek()) {
                (Some(old), Some(new)) if old.bytes == new.bytes => {
                    if old.rewritten != new.rewritten {
                        gone.push(old.spell(names)?);
                        came.push(new.spell(names)?);
                    }
                    before.next();
                    now.next();
                }
                (Some(old), new) if new.is_none_or(|new| old.bytes < new.bytes) => {
                    gone.push(old.spell(names)?);
                    before.next();
                }
                (_, Some(new)) => {
                    came.push(new.spell(names)?);
                    now.next();
                }
                (_, None) => break,
            }
        }
        gone.sort_unstable_by(|a, b| row(a).cmp(&row(b)));
        came.sort_unstable_by(|a, b| row(a).cmp(&row(b)));
        let listed = |prints: &[RemotePrint], print: &RemotePrint| {
            prints
                .binary_search_by(|held| row(held).cmp(&row(print)))
                .is_ok()
        };
        let (moved, entered) = came
            .iter()
            .cloned()
            .partition::<Vec<_>, _>(|print| listed(&gone, print));
        Ok(storage::Membership::Changed {
            entered: entered.into(),
            moved: moved.into(),
            exited: gone
                .iter()
                .filter(|print| !listed(&came, print))
                .cloned()
                .collect(),
            items,
        })
    }

    fn held(&self) -> impl Iterator<Item = &Print> {
        self.0.iter().filter(|print| !print.rewritten)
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
            (0..self.0)
                .zip(&ids)
                .map(|(at, id)| (prints(at), "t", id, false)),
        );
        let before = crate::UNPRINTED.load(std::sync::atomic::Ordering::Relaxed);
        for at in 0..self.0 {
            page.unprint(prints(at));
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
