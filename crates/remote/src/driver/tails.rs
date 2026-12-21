//! docs/spec/fields/feeds.yaml, Tail

use crate::store::Access::Partition;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use storage::PageTail;

use super::session::Session;
use crate::{
    RemoteResult,
    codec::Object,
    pull::PullTail,
    sync::{FunctionResult, QueryId, SubscriberId, Value},
};

/// docs/spec/fields/feeds.yaml, Tail
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Follows {
    pub(crate) table: String,
    pub(crate) hosted: String,
    pub(crate) name: String,
    pub(crate) field: String,
    pub(crate) grant: Option<(String, i64)>,
    pub(crate) cursor: Option<storage::Cursor>,
    pub(crate) own: Option<String>,
    pub(crate) behind: bool,
    pub(crate) up_to: Option<i64>,
}

impl Follows {
    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) fn value(&self) -> Value {
        let cursor = self.cursor.map_or(Value::Null, |cursor| {
            Object::default()
                .value("ts", Value::Int64(cursor.ts))
                .value(
                    "seq",
                    Value::Float64(crate::codec::Number::encode(cursor.seq)),
                )
                .finish()
        });
        let mut entry = Object::default()
            .text("table", &self.table)
            .text("rowId", &self.hosted)
            .text("name", &self.name)
            .text("field", &self.field)
            .value("cursor", cursor);
        if let Some((cap, up_to)) = &self.grant {
            entry = entry.text("cap", cap).value("upTo", Value::Int64(*up_to));
        }
        if let Some(own) = &self.own {
            entry = entry.text("own", own);
        }
        if let Some(bound) = self.up_to {
            entry = entry.value("bound", Value::Int64(bound));
        }
        entry.finish()
    }

    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) const fn asks(&self) -> bool {
        self.behind || self.own.is_some() || self.up_to.is_some()
    }
}

type Place = (String, String, String);

/// docs/spec/fields/feeds.yaml, Tail
struct Read {
    subscriber_id: SubscriberId,
    asked: BTreeMap<String, Follows>,
}

#[derive(Default)]
pub(crate) struct Tails {
    reads: BTreeMap<Arc<str>, Read>,
    reading: BTreeSet<(QueryId, Arc<str>)>,
    answered: BTreeSet<Arc<str>>,
    places: BTreeMap<String, Place>,
    references: BTreeMap<Place, String>,
    pages: BTreeMap<String, BTreeSet<Arc<str>>>,
    named: BTreeMap<Arc<str>, BTreeSet<String>>,
    renamed: BTreeSet<Arc<str>>,
    parked: BTreeSet<String>,
    dropped: Vec<Place>,
    relisted: Vec<Place>,
    read: BTreeSet<String>,
    behind: BTreeSet<String>,
    shown: Vec<(Place, u64, bool)>,
    turn: usize,
    #[cfg(feature = "counters")]
    seen: BTreeMap<String, (usize, usize, bool, i64)>,
}

impl Tails {
    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) fn tail(
        &mut self,
        session: &mut Session,
        page_id: &Arc<str>,
        members: &[storage::RemotePrint],
    ) -> RemoteResult<()> {
        let ordered = self
            .follows(session, page_id, members)?
            .into_iter()
            .filter(Follows::asks)
            .collect::<Vec<_>>();
        let asked = ordered
            .iter()
            .map(|follows| (follows.field.clone(), follows.clone()))
            .collect::<BTreeMap<_, _>>();
        if self
            .reads
            .get(page_id)
            .is_some_and(|read| read.asked == asked)
        {
            return Ok(());
        }
        self.close(session, page_id);
        if asked.is_empty() {
            return Ok(());
        }
        // docs/spec/fields/feeds.yaml, Tail
        let follows = Value::Array(ordered.iter().map(Follows::value).collect());
        let subscriber_id = session.pull(
            Object::default()
                .text("kind", "tail")
                .value("follows", follows)
                .request(),
        )?;
        self.reading
            .insert((subscriber_id.query(), Arc::clone(page_id)));
        self.reads.insert(
            Arc::clone(page_id),
            Read {
                subscriber_id,
                asked,
            },
        );
        Ok(())
    }

    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) fn close(&mut self, session: &mut Session, page_id: &Arc<str>) {
        if let Some(read) = self.reads.remove(page_id) {
            session.base.unsubscribe(read.subscriber_id);
            self.reading
                .remove(&(read.subscriber_id.query(), Arc::clone(page_id)));
        }
        self.answered.remove(page_id);
    }

    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) fn clear(&mut self, session: &mut Session) {
        for read in std::mem::take(&mut self.reads).into_values() {
            session.base.unsubscribe(read.subscriber_id);
        }
        self.reading.clear();
        self.answered.clear();
    }

    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) fn changed(&mut self, query: QueryId) {
        let pages = self
            .reading
            .range((query, Arc::default())..)
            .take_while(|(at, _)| *at == query)
            .map(|(_, page_id)| Arc::clone(page_id));
        self.answered.extend(pages);
    }

    /// docs/spec/fields/feeds.yaml, Tail, `CapabilityRefused`
    pub(crate) fn answers(
        &mut self,
        session: &mut Session,
    ) -> RemoteResult<Vec<(Arc<str>, Vec<PullTail>)>> {
        let mut answers = Vec::new();
        let mut asked = BTreeSet::new();
        for page_id in std::mem::take(&mut self.answered) {
            let Some(read) = self.reads.get(&page_id) else {
                continue;
            };
            if !asked.insert(read.subscriber_id.query()) {
                continue;
            }
            if !matches!(
                session.base.latest_results().get(&read.subscriber_id),
                Some(FunctionResult::Value(_))
            ) {
                continue;
            }
            let Some(FunctionResult::Value(value)) = session.base.lift(read.subscriber_id) else {
                continue;
            };
            answers.push((page_id, PullTail::answered(value.shared().bytes())?));
        }
        Ok(answers)
    }

    fn follows(
        &mut self,
        session: &Session,
        page_id: &Arc<str>,
        members: &[storage::RemotePrint],
    ) -> RemoteResult<Vec<Follows>> {
        let rows = members
            .iter()
            .map(|print| (&*print.table, &*print.id))
            .collect::<Vec<_>>();
        let (followed, own) = session.store.step(Partition, |store| {
            let fields = store.fields();
            let followed = fields.follows(&rows)?;
            let places = followed
                .iter()
                .map(|field| field.place.clone())
                .collect::<Vec<_>>();
            fields.reading(&places)?;
            let own = followed
                .iter()
                .map(|field| {
                    if field.owed {
                        fields.own(&field.place)
                    } else {
                        Ok(None)
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok((followed, own))
        })?;
        let mut follows = Vec::with_capacity(followed.len());
        let mut named = BTreeSet::new();
        for (field, own) in followed.into_iter().zip(own) {
            let (table, name) = (field.place.0.clone(), field.place.2.clone());
            named.insert(field.reference.clone());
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
                table,
                hosted: field.hosted,
                name,
                grant: field.grant,
                field: field.reference,
                cursor: field.cursor,
                own,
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
        if !named.is_empty() {
            self.named.insert(Arc::clone(page_id), named);
        }
        if !follows.is_empty() {
            let at = self.turn % follows.len();
            follows.rotate_left(at);
            follows.sort_by_key(|follow| follow.up_to.is_none());
            self.turn = self.turn.wrapping_add(1);
        }
        Ok(follows)
    }

    #[cfg(feature = "counters")]
    pub(crate) fn named(&self, page: &str) -> usize {
        self.named.get(page).map_or_default(BTreeSet::len)
    }

    #[cfg(feature = "counters")]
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
            #[cfg(feature = "counters")]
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
        if let Some(place) = self.places.remove(reference) {
            self.references.remove(&place);
            self.dropped.push(place);
        }
    }

    pub(crate) fn renamed(&mut self) -> BTreeSet<Arc<str>> {
        std::mem::take(&mut self.renamed)
    }

    pub(crate) fn naming_place(&self, place: &Place) -> Option<(&str, &BTreeSet<Arc<str>>)> {
        let reference = self.references.get(place)?;
        Some((reference, self.pages.get(reference)?))
    }

    /// docs/spec/sync/pages.yaml, Closed
    pub(crate) fn relist(&mut self, page_id: &str) {
        for reference in self.named.get(page_id).into_iter().flatten() {
            if let Some(place) = self.places.get(reference) {
                self.relisted.push(place.clone());
            }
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
}
