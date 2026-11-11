//! docs/spec/fields/feeds.yaml, Tail

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use storage::PageTail;

use super::session::Session;
use crate::{page::Follows, pull::PullTail, RemoteResult};

type Place = (String, String, String);

#[derive(Default)]
pub(crate) struct Tails {
    places: BTreeMap<String, Place>,
    references: BTreeMap<Place, String>,
    pages: BTreeMap<String, BTreeSet<Arc<str>>>,
    named: BTreeMap<Arc<str>, BTreeSet<String>>,
    renamed: BTreeSet<Arc<str>>,
    parked: BTreeSet<String>,
    dropped: Vec<Place>,
    relisted: Vec<Place>,
    owed: BTreeSet<String>,
    read: BTreeSet<String>,
    behind: BTreeSet<String>,
    shown: Vec<(Place, u64, bool)>,
    turn: usize,
    #[cfg(feature = "bench")]
    seen: BTreeMap<String, (usize, usize, bool, i64)>,
}

impl Tails {
    pub(crate) fn follows(
        &mut self,
        session: &Session,
        page_id: &Arc<str>,
        members: &[storage::RemotePrint],
    ) -> RemoteResult<Vec<Follows>> {
        let rows = members
            .iter()
            .map(|print| (&*print.table, &*print.id))
            .collect::<Vec<_>>();
        let (followed, own) = session.store.read(|store| {
            let fields = store.fields();
            let followed = fields.follows(&rows)?;
            let places = followed
                .iter()
                .map(|field| field.place.clone())
                .collect::<Vec<_>>();
            fields.reading(&places)?;
            let own = if followed.iter().any(|field| field.owed) {
                fields.own()?
            } else {
                None
            };
            Ok((followed, own))
        })?;
        let mut follows = Vec::with_capacity(followed.len());
        let mut named = BTreeSet::new();
        for field in followed {
            named.insert(field.reference.clone());
            if field.unanswered || field.owed {
                self.owed.insert(field.reference.clone());
            } else {
                self.owed.remove(&field.reference);
            }
            let behind =
                !self.read.contains(&field.reference) || self.behind.contains(&field.reference);
            self.pages
                .entry(field.reference.clone())
                .or_default()
                .insert(Arc::clone(page_id));
            self.references
                .insert(field.place.clone(), field.reference.clone());
            self.places.insert(field.reference.clone(), field.place);
            follows.push(Follows {
                field: field.reference,
                cursor: field.cursor,
                own: own.clone().filter(|_| field.owed),
                behind,
                up_to: field.bound,
            });
        }
        let before = self.named.remove(page_id).unwrap_or_default();
        for reference in before.difference(&named) {
            self.unname(page_id, reference);
        }
        if before != named {
            self.renamed.insert(Arc::clone(page_id));
        }
        self.named.insert(Arc::clone(page_id), named);
        if !follows.is_empty() {
            let at = self.turn % follows.len();
            follows.rotate_left(at);
            follows.sort_by_key(|follow| follow.up_to.is_none());
            self.turn = self.turn.wrapping_add(1);
        }
        Ok(follows)
    }

    #[cfg(feature = "bench")]
    pub(crate) fn named(&self, page: &str) -> usize {
        self.named.get(page).map_or(0, BTreeSet::len)
    }

    #[cfg(feature = "bench")]
    pub(crate) fn seen(&self) -> String {
        self.seen
            .iter()
            .map(|(field, (tails, rows, more, up_to))| {
                format!(
                    "{} tails={tails} last[rows={rows} more={more} upTo={up_to}] read={} behind={}",
                    &field[..field.len().min(12)],
                    self.read.contains(field),
                    self.behind.contains(field)
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// docs/spec/fields/feeds.yaml, Walked
    pub(crate) fn taken(&mut self, tails: Vec<PullTail>) -> (Vec<PageTail>, bool) {
        let mut taken = Vec::with_capacity(tails.len());
        let mut again = false;
        let walked = tails
            .first()
            .is_some_and(|first| first.tail.more && first.tail.rows.is_empty());
        for PullTail {
            field,
            tail,
            up_to,
            named,
            shown,
        } in tails
        {
            #[cfg(feature = "bench")]
            {
                let seen = self.seen.entry(field.clone()).or_default();
                *seen = (seen.0 + 1, tail.rows.len(), tail.more, up_to);
            }
            let Some(place) = self.places.get(&field).cloned() else {
                continue;
            };
            let asked = !self.read.contains(&field) || self.behind.contains(&field);
            self.read.insert(field.clone());
            again |= !tail.rows.is_empty() || (tail.more && !asked);
            if tail.more {
                self.behind.insert(field.clone());
            } else {
                self.behind.remove(&field);
            }
            if let Some(shown) = shown {
                self.shown.push((place.clone(), shown, tail.more));
            }
            taken.push(PageTail {
                table: place.0,
                row: place.1,
                field: place.2,
                tail,
                up_to,
                named,
                walked,
            });
        }
        (taken, again)
    }

    pub(crate) fn naming(&mut self, place: &Place) -> Vec<Arc<str>> {
        if let Some(reference) = self.references.get(place) {
            self.owed.insert(reference.clone());
        }
        self.references
            .get(place)
            .and_then(|reference| self.pages.get(reference))
            .map_or_else(Vec::new, |pages| pages.iter().cloned().collect())
    }

    pub(crate) fn park(&mut self, place: &Place) {
        if let Some(reference) = self.references.get(place) {
            self.behind.insert(reference.clone());
            self.parked.insert(reference.clone());
        }
    }

    pub(crate) fn unpark(&mut self) -> BTreeSet<Arc<str>> {
        let mut pages = BTreeSet::new();
        for reference in std::mem::take(&mut self.parked) {
            if let Some(naming) = self.pages.get(&reference) {
                pages.extend(naming.iter().cloned());
            }
        }
        pages
    }

    pub(crate) fn stalled(&mut self, place: &Place) {
        if let Some(reference) = self.references.get(place) {
            self.behind.insert(reference.clone());
        }
    }

    pub(crate) fn left(&mut self, page_id: &str) {
        let Some(named) = self.named.remove(page_id) else {
            return;
        };
        for reference in named {
            self.unname(page_id, &reference);
        }
    }

    fn unname(&mut self, page_id: &str, reference: &str) {
        let Some(pages) = self.pages.get_mut(reference) else {
            return;
        };
        pages.remove(page_id);
        if !pages.is_empty() {
            return;
        }
        self.pages.remove(reference);
        self.read.remove(reference);
        self.behind.remove(reference);
        self.parked.remove(reference);
        self.owed.remove(reference);
        if let Some(place) = self.places.remove(reference) {
            self.references.remove(&place);
            self.dropped.push(place);
        }
    }

    pub(crate) fn renamed(&mut self) -> BTreeSet<Arc<str>> {
        std::mem::take(&mut self.renamed)
    }

    pub(crate) fn knows(&self, page_id: &str) -> bool {
        self.named.contains_key(page_id)
    }

    pub(crate) fn naming_place(&self, place: &Place) -> Option<(&str, &BTreeSet<Arc<str>>)> {
        let reference = self.references.get(place)?;
        Some((reference, self.pages.get(reference)?))
    }

    /// docs/spec/sync/pages.yaml, Closing
    pub(crate) fn relist(&mut self, page_id: &str) {
        for reference in self.named.get(page_id).into_iter().flatten() {
            if let Some(place) = self.places.get(reference) {
                self.relisted.push(place.clone());
            }
        }
    }

    pub(crate) fn owes(&self, page_id: &str) -> bool {
        self.named
            .get(page_id)
            .is_some_and(|named| named.iter().any(|reference| self.owed.contains(reference)))
    }

    pub(crate) fn places_of(&self, page_id: &str) -> Vec<(String, Place)> {
        self.named
            .get(page_id)
            .into_iter()
            .flatten()
            .filter_map(|reference| Some((reference.clone(), self.places.get(reference)?.clone())))
            .collect()
    }

    pub(crate) fn owe(&mut self, place: &Place) {
        if let Some(reference) = self.references.get(place) {
            self.owed.insert(reference.clone());
        }
    }

    pub(crate) fn settle(&mut self, place: &Place) {
        if let Some(reference) = self.references.get(place) {
            self.owed.remove(reference);
        }
    }

    pub(crate) fn relisted(&mut self) -> Vec<Place> {
        std::mem::take(&mut self.relisted)
    }

    pub(crate) fn dropped(&mut self) -> Vec<Place> {
        std::mem::take(&mut self.dropped)
    }

    /// docs/spec/fields/log.yaml, Reread
    pub(crate) fn shown(&mut self) -> Vec<(Place, u64, bool)> {
        std::mem::take(&mut self.shown)
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}
