//! docs/spec/fields/log.yaml, Followed, Seeded; docs/spec/fields/feeds.yaml, Tail

use std::collections::{BTreeMap, BTreeSet};

use storage::{Fed, Follow, WIRE_ENDPOINT_PUSH};

use super::{
    ops::Waiter,
    session::{capability_refused, function_result_error, Session},
};
use crate::{
    codec::Object,
    fields::Fields,
    protocol,
    pull::decode_grant,
    sync::{FunctionResult, Value},
    RemoteResult,
};

type Place = (String, String, String);

struct Held {
    follow: Follow,
    opened: bool,
    seeding: bool,
    /// docs/spec/fields/log.yaml, Reread
    shown: u64,
    passed: Option<(u64, Option<i64>)>,
}

#[derive(Default)]
pub(crate) struct Feeds {
    held: BTreeMap<String, Held>,
    restored: bool,
    /// Each `open` on the wire, by the number it went under, and the field it names.
    opens: BTreeMap<u32, String>,
    next: u32,
    /// docs/spec/fields/sequencer.yaml, Lag
    landing: BTreeSet<String>,
    passed: BTreeSet<String>,
    forwarding: BTreeSet<String>,
    barred: bool,
}

impl Feeds {
    /// The fields a store followed before this driver stood up, or before a `reset`.
    /// docs/spec/sync/pages.yaml, `CatchUp`
    pub(crate) fn restore(&mut self, session: &Session) -> RemoteResult<()> {
        if self.restored {
            return Ok(());
        }
        self.restored = true;
        let followed = session.store.read(|store| {
            let fields = store.fields();
            fields.unfollowed_all()?;
            let mut followed = Vec::new();
            for follow in fields.followed()? {
                if follow.unlanded {
                    fields.unlisting(&follow.table, &follow.row)?;
                }
                let owed = fields.owed(&place(&follow))?.is_some();
                followed.push((follow, owed));
            }
            Ok(followed)
        })?;
        for (follow, owed) in followed {
            if owed {
                self.landing.insert(follow.name.clone());
            }
            self.track(follow);
        }
        for name in self.opens.values() {
            if let Some(held) = self.held.get_mut(name) {
                held.opened = true;
                held.seeding = true;
            }
        }
        Ok(())
    }

    /// docs/spec/fields/feeds.yaml, Tail; docs/spec/fields/log.yaml, Reread, Seeded, Unlisted
    pub(crate) fn follow(
        &mut self,
        session: &mut Session,
        through: Option<i64>,
        awake: &dyn Fn(&str) -> bool,
    ) -> RemoteResult<Followed> {
        let changed = session.store.read(|store| {
            let fields = store.fields();
            if let Some(through) = through {
                fields.unlisted(through)?;
            }
            Ok(fields.changed()?)
        })?;
        let (mut pages, mut moved) = self.left(session)?;
        if changed.is_empty() {
            return Ok(Followed {
                pages,
                moved,
                ..Followed::default()
            });
        }
        let (owed, disclosing) = session.store.read(|store| {
            let fields = store.fields();
            let mut pages = Vec::new();
            for follow in changed.iter().filter(|follow| self.moves(follow)) {
                pages.extend(fields.disclosers(&follow.table, &follow.row)?);
            }
            let mut owed = Vec::with_capacity(changed.len());
            for follow in &changed {
                let pending = fields.owed(&place(follow))?.is_some()
                    && fields
                        .disclosers(&follow.table, &follow.row)?
                        .iter()
                        .any(|page| awake(page));
                owed.push(pending);
            }
            Ok((owed, pages))
        })?;
        let mut capless = Vec::new();
        let mut owing = Vec::new();
        let mut reopened = Vec::new();
        for (follow, owed) in changed.into_iter().zip(owed) {
            let name = follow.name.clone();
            if owed {
                if self.barred {
                    self.forwarding.insert(name.clone());
                }
                if self.landing.insert(name.clone()) {
                    owing.push(place(&follow));
                }
            } else {
                self.landing.remove(&name);
                self.forwarding.remove(&name);
            }
            let bare = follow.cap.is_none();
            let at = place(&follow);
            if self.track(follow) {
                reopened.push(at.clone());
            }
            moved.push(at);
            if let Some(held) = self.held.get_mut(&name) {
                if bare && !held.opened {
                    held.opened = true;
                    capless.push(name);
                }
            }
        }
        self.unreached(session, capless.iter())?;
        pages.extend(disclosing);
        Ok(Followed {
            pages,
            owing,
            reopened,
            moved,
        })
    }

    /// docs/spec/fields/feeds.yaml, Walked: the held pages of each field the store let go.
    fn left(&mut self, session: &Session) -> RemoteResult<(Vec<String>, Vec<Place>)> {
        let gone = session.store.read(|store| Ok(store.fields().ended()?))?;
        let left = gone
            .iter()
            .filter_map(|name| self.gone(name))
            .collect::<Vec<_>>();
        if left.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let pages = session.store.read(|store| {
            let fields = store.fields();
            let mut pages = Vec::new();
            for follow in &left {
                pages.extend(fields.disclosers(&follow.table, &follow.row)?);
            }
            Ok(pages)
        })?;
        Ok((pages, left.iter().map(place).collect()))
    }

    /// docs/spec/sync/pages.yaml, Closing
    pub(crate) fn relist(
        &mut self,
        session: &Session,
        places: &[Place],
        awake: &dyn Fn(&str) -> bool,
    ) -> RemoteResult<()> {
        if places.is_empty() {
            return Ok(());
        }
        let owed = session.store.read(|store| {
            let fields = store.fields();
            let mut owed = Vec::with_capacity(places.len());
            for at in places {
                let pending = fields.owed(at)?.is_some()
                    && fields
                        .disclosers(&at.0, &at.1)?
                        .iter()
                        .any(|page| awake(page));
                owed.push(pending);
            }
            Ok(owed)
        })?;
        for (at, owes) in places.iter().zip(owed) {
            let name = storage::reference(&at.0, &at.1, &at.2);
            if !self.held.contains_key(&name) {
                continue;
            }
            if owes {
                self.landing.insert(name);
            } else {
                self.landing.remove(&name);
                self.forwarding.remove(&name);
            }
        }
        Ok(())
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub(crate) fn forward(&mut self, session: &Session) -> RemoteResult<()> {
        let barred = session
            .store
            .read(|store| Ok(store.remote().envelope().barrier()))?
            .is_some();
        if barred == self.barred {
            return Ok(());
        }
        self.barred = barred;
        if !barred {
            self.forwarding.clear();
            return Ok(());
        }
        let deferred = session.store.read(|store| Ok(store.fields().deferred()?))?;
        for name in deferred {
            if self.held.contains_key(&name) && !self.landing.contains(&name) {
                self.forwarding.insert(name);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Reread
    pub(crate) fn shown(
        &mut self,
        session: &Session,
        at: &Place,
        shown: u64,
        more: bool,
    ) -> RemoteResult<()> {
        let name = storage::reference(&at.0, &at.1, &at.2);
        let Some(held) = self.held.get_mut(&name) else {
            return Ok(());
        };
        held.shown = shown;
        if self.forwarding.contains(&name) {
            let through = session
                .store
                .read(|store| Ok(store.fields().through(at)?))?;
            if through.is_none_or(|last| last <= shown) {
                self.forwarding.remove(&name);
            }
        }
        let at = Some((shown, held.follow.up_to));
        if !more && held.passed != at {
            held.passed = at;
            self.passed.insert(name);
        }
        Ok(())
    }

    pub(crate) fn unbound(
        &mut self,
        session: &Session,
        awake: &dyn Fn(&str) -> bool,
    ) -> RemoteResult<Vec<(String, String, String)>> {
        let names = std::mem::take(&mut self.passed);
        let mut unpassed = Vec::new();
        let found = session.store.read(|store| {
            let fields = store.fields();
            let mut found = Vec::new();
            for name in names {
                let Some(held) = self.held.get(&name) else {
                    continue;
                };
                let follow = &held.follow;
                let bare = follow.cap.is_none();
                let page = if self.landing.contains(&name)
                    && fields
                        .owed(&place(follow))?
                        .is_some_and(|first| bare || first <= held.shown)
                {
                    fields
                        .disclosers(&follow.table, &follow.row)?
                        .into_iter()
                        .find(|page| awake(page))
                } else {
                    None
                };
                if let Some(page) = page {
                    let row = fields.hosted(&follow.table, &follow.row)?;
                    found.push((page, follow.table.clone(), row));
                } else {
                    unpassed.push(name);
                }
            }
            Ok(found)
        })?;
        for name in unpassed {
            if let Some(held) = self.held.get_mut(&name) {
                held.passed = None;
            }
        }
        Ok(found)
    }

    pub(crate) fn passing(&self) -> bool {
        !self.passed.is_empty()
    }

    fn gone(&mut self, name: &str) -> Option<Follow> {
        self.landing.remove(name);
        self.passed.remove(name);
        self.forwarding.remove(name);
        self.held.remove(name).map(|held| held.follow)
    }

    /// docs/spec/fields/feeds.yaml, Tail: whether `follow` changes what a page holding its row
    /// names of it: it begins, its capability arrives, its bound is handed anew while a write of
    /// it waits, or the writes that waited land.
    fn moves(&self, follow: &Follow) -> bool {
        self.held.get(&follow.name).is_none_or(|held| {
            (held.follow.cap.is_none() && follow.cap.is_some())
                || Self::reopens(&held.follow, follow)
                || (held.follow.unlanded && !follow.unlanded)
        })
    }

    fn reopens(was: &Follow, now: &Follow) -> bool {
        (was.up_to != now.up_to || was.unlanded != now.unlanded || was.opened != now.opened)
            && now.unlanded
            && now.cap.is_some()
    }

    fn track(&mut self, follow: Follow) -> bool {
        let name = follow.name.clone();
        let Some(held) = self.held.get_mut(&name) else {
            self.held.insert(
                name,
                Held {
                    follow,
                    opened: false,
                    seeding: false,
                    shown: 0,
                    passed: None,
                },
            );
            return false;
        };
        let anew = held.follow.up_to != follow.up_to || held.follow.unlanded != follow.unlanded;
        let reopened = Self::reopens(&held.follow, &follow);
        held.follow = follow;
        if anew && held.follow.cap.is_some() {
            held.opened = false;
        }
        reopened
    }

    /// A partition move or a cleared store: the next turn reads what the store follows anew.
    pub(crate) fn reset(&mut self) {
        self.held.clear();
        self.landing.clear();
        self.passed.clear();
        self.forwarding.clear();
        self.barred = false;
        self.restored = false;
    }

    #[cfg(feature = "bench")]
    pub(crate) fn stall(&self) -> String {
        let shown = self
            .held
            .iter()
            .filter(|(_, held)| !held.follow.landed)
            .map(|(name, held)| {
                format!(
                    "{name} opened={} cap={} upTo={} landed={}",
                    held.opened,
                    held.follow.cap.is_some(),
                    held.follow.up_to.unwrap_or(-1),
                    held.follow.landed
                )
            })
            .collect::<Vec<_>>();
        format!(
            "held={} opens={} [{}]",
            self.held.len(),
            self.opens.len(),
            shown.join("; ")
        )
    }

    /// How many answers the host still owes a followed field.
    pub(crate) fn owing(&self) -> usize {
        self.opens.len()
    }

    pub(crate) fn landing(&self) -> usize {
        self.landing.len() + self.forwarding.len()
    }

    /// docs/spec/fields/log.yaml, Seeded
    pub(crate) fn fed(&mut self, session: &mut Session, at: &Place, fed: &Fed) -> RemoteResult<()> {
        if !matches!(fed, Fed::Unseeded) {
            return Ok(());
        }
        let name = storage::reference(&at.0, &at.1, &at.2);
        let owed = self.held.get_mut(&name).is_some_and(|held| {
            let owed = !held.seeding && (held.follow.unlanded || !held.opened);
            held.opened |= owed;
            owed
        });
        if owed {
            self.open(session, &name)?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Seeded: `embedded:push open` of `name`, naming the digest of the
    /// value the device holds as its proof.
    fn open(&mut self, session: &mut Session, name: &str) -> RemoteResult<()> {
        let Some(epoch) = session.epoch()? else {
            if let Some(held) = self.held.get_mut(name) {
                held.opened = false;
            }
            return Ok(());
        };
        let Some(held) = self.held.get_mut(name) else {
            return Ok(());
        };
        let follow = &held.follow;
        let at = place(follow);
        let digest = session.store.read(|store| Ok(store.fields().proof(&at)?))?;
        let row = session
            .store
            .read(|store| Ok(store.fields().hosted(&follow.table, &follow.row)?))?;
        let mut field = Object::default()
            .text("table", &follow.table)
            .text("rowId", &row)
            .text("field", &follow.field)
            .text("digest", &digest);
        if let (Some(cap), Some(up_to)) = (&follow.cap, follow.up_to) {
            field = field.text("cap", cap).value("upTo", Value::Int64(up_to));
        }
        let args = Object::default()
            .text("kind", "open")
            .value("runtime", session.config.runtime.value())
            .value("epoch", crate::push::epoch(&epoch))
            .value("fields", Value::Array(vec![field.finish()]))
            .request();
        held.seeding = true;
        let number = self.next;
        self.next = self.next.wrapping_add(1);
        self.opens.insert(number, name.to_owned());
        session.mutation(
            Waiter::Seed { open: number },
            protocol::push_function()?,
            args,
        )?;
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Seeded; docs/spec/fields/feeds.yaml, Unrevoked
    pub(crate) fn opened(
        &mut self,
        session: &mut Session,
        number: u32,
        result: FunctionResult,
    ) -> RemoteResult<()> {
        let Some(name) = self.opens.remove(&number) else {
            return Ok(());
        };
        if let Some(held) = self.held.get_mut(&name) {
            held.seeding = false;
        }
        let value = match result {
            FunctionResult::Value(value) => value,
            refused => {
                if capability_refused(&refused).is_some() {
                    return self.ungrant(session, &name);
                }
                return Err(function_result_error(WIRE_ENDPOINT_PUSH, &refused));
            }
        };
        let mut answer = Fields::exact(value, "open answer", &["fields"])?;
        let mut grants = Vec::new();
        let mut answered = false;
        for grant in answer.array("fields")? {
            let (granted, cap, up_to) = decode_grant(grant)?;
            answered |= granted == name;
            if let Some(held) = self.held.get(&granted) {
                grants.push((
                    held.follow.table.clone(),
                    held.follow.row.clone(),
                    held.follow.field.clone(),
                    cap,
                    up_to,
                ));
            }
        }
        if !grants.is_empty() {
            session
                .store
                .write(move |store| Ok(store.fields().grant_all(&grants)?))?;
        }
        if !answered {
            self.unreached(session, [&name])?;
        }
        Ok(())
    }

    /// docs/spec/fields/feeds.yaml, Unrevoked
    fn ungrant(&mut self, session: &mut Session, name: &str) -> RemoteResult<()> {
        let Some(held) = self.held.get_mut(name) else {
            return Ok(());
        };
        held.follow.cap = None;
        held.follow.up_to = None;
        held.opened = true;
        let at = place(&held.follow);
        session
            .store
            .write(move |store| Ok(store.fields().ungrant(&at)?))
    }

    fn unreached<'a>(
        &mut self,
        session: &mut Session,
        names: impl IntoIterator<Item = &'a String>,
    ) -> RemoteResult<()> {
        for name in names {
            if let Some(held) = self.held.get(name) {
                let at = place(&held.follow);
                session
                    .store
                    .write(move |store| Ok(store.fields().unreached(&at)?))?;
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Followed {
    pub pages: Vec<String>,
    pub owing: Vec<Place>,
    pub reopened: Vec<Place>,
    pub moved: Vec<Place>,
}

fn place(follow: &Follow) -> Place {
    (
        follow.table.clone(),
        follow.row.clone(),
        follow.field.clone(),
    )
}
