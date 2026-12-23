//! docs/spec/fields/log.yaml, Followed, Seeded; docs/spec/fields/feeds.yaml, Tail

use crate::store::Access::Partition;
use std::collections::{BTreeMap, BTreeSet};

use storage::{Follow, WIRE_ENDPOINT_PUSH};

use super::{
    ops::Waiter,
    session::{Session, capability_refused, function_result_error},
    tails::{Place, Ungranted},
};
use crate::{
    RemoteMutationCause, RemoteResult, RemoteTick,
    codec::Object,
    fields::Spans,
    protocol,
    pull::decode_grant,
    sync::{FunctionResult, Value},
};

/// docs/spec/sync/driver.yaml, Seed; docs/spec/fields/feeds.yaml, Unrevoked
struct Open {
    name: String,
    grant: Option<(String, i64)>,
}

/// docs/spec/fields/log.yaml, Seeded
#[derive(Clone, Copy)]
// docs/spec/sync/driver.yaml, Seed
enum Seed {
    /// docs/spec/sync/driver.yaml, Seed
    Unopened,
    /// docs/spec/sync/driver.yaml, Seed; docs/spec/fields/feeds.yaml, Unrevoked
    Wire {
        open: u32,
        current: bool,
        unseeded: bool,
    },
    /// docs/spec/sync/driver.yaml, Seed
    Opened,
}

impl Seed {
    const fn opened(self) -> bool {
        matches!(self, Self::Opened | Self::Wire { current: true, .. })
    }

    /// docs/spec/sync/driver.yaml, Seed
    const fn settle(&mut self) {
        *self = match *self {
            Self::Unopened | Self::Opened => Self::Opened,
            Self::Wire { open, unseeded, .. } => Self::Wire {
                open,
                current: true,
                unseeded,
            },
        };
    }

    /// docs/spec/sync/driver.yaml, Seed
    const fn stale(&mut self) {
        *self = match *self {
            Self::Unopened | Self::Opened => Self::Unopened,
            Self::Wire { open, unseeded, .. } => Self::Wire {
                open,
                current: false,
                unseeded,
            },
        };
    }
}

struct Held {
    follow: Follow,
    seed: Seed,
    /// docs/spec/fields/log.yaml, Reread
    shown: u64,
    passed: Option<(u64, Option<i64>)>,
}

#[derive(Default)]
pub(crate) struct Feeds {
    held: BTreeMap<String, Held>,
    restored: bool,
    /// docs/spec/sync/driver.yaml, Seed
    opens: BTreeMap<u32, Open>,
    /// docs/spec/fields/log.yaml, Seeded
    owed: BTreeSet<String>,
    next: u32,
    /// docs/spec/fields/sequencer.yaml, Lag
    landing: BTreeSet<String>,
    passed: BTreeSet<String>,
}

impl Feeds {
    /// docs/spec/sync/pages.yaml, `CatchUp`
    pub(crate) fn restore(&mut self, session: &Session) -> RemoteResult<()> {
        if self.restored {
            return Ok(());
        }
        let followed = session.store.step(Partition, |store| {
            let fields = store.fields();
            fields.unfollowed_all()?;
            let mut followed = Vec::new();
            for follow in fields.followed()? {
                if follow.stand.unlanded() {
                    fields.unlisting(&follow.table, &follow.row)?;
                }
                let owed = fields.owed(&place(&follow))?.is_some();
                followed.push((follow, owed));
            }
            Ok(followed)
        })?;
        self.restored = true;
        for (follow, owed) in followed {
            if owed {
                self.landing.insert(follow.name.clone());
            }
            self.track(follow);
        }
        for (open, opening) in &self.opens {
            if let Some(held) = self.held.get_mut(&opening.name) {
                held.seed = Seed::Wire {
                    open: *open,
                    current: true,
                    unseeded: false,
                };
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
        let changed = session.store.step(Partition, |store| {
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
        let (owed, disclosing) = session.store.step(Partition, |store| {
            let fields = store.fields();
            let mut pages = Vec::new();
            let mut owed = Vec::with_capacity(changed.len());
            for follow in &changed {
                let moving = self.moves(follow);
                let owing = fields.owed(&place(follow))?.is_some();
                let disclosers = if moving || owing {
                    fields.disclosers(&follow.table, &follow.row)?
                } else {
                    Vec::new()
                };
                owed.push(owing && disclosers.iter().any(|page| awake(page)));
                if moving {
                    pages.extend(disclosers);
                }
            }
            Ok((owed, pages))
        })?;
        let mut capless = Vec::new();
        let mut owing = Vec::new();
        let mut reopened = Vec::new();
        for (follow, owed) in changed.into_iter().zip(owed) {
            let name = follow.name.clone();
            if owed {
                if self.landing.insert(name.clone()) {
                    owing.push(place(&follow));
                }
            } else {
                self.landing.remove(&name);
            }
            let bare = follow.cap.is_none();
            let at = place(&follow);
            if self.track(follow) {
                reopened.push(at.clone());
            }
            moved.push(at);
            if let Some(held) = self.held.get_mut(&name)
                && bare
                && !held.seed.opened()
            {
                held.seed.settle();
                capless.push(name);
            }
        }
        let unprinted = self.unreached(session, capless.iter())?;
        pages.extend(disclosing);
        Ok(Followed {
            pages,
            owing,
            reopened,
            moved,
            unprinted,
        })
    }

    /// docs/spec/fields/feeds.yaml, Walked
    fn left(&mut self, session: &Session) -> RemoteResult<(Vec<String>, Vec<Place>)> {
        let gone = session
            .store
            .step(Partition, |store| Ok(store.fields().ended()?))?;
        let left = gone
            .iter()
            .filter_map(|name| self.gone(name))
            .collect::<Vec<_>>();
        if left.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let pages = session.store.step(Partition, |store| {
            let fields = store.fields();
            let mut pages = Vec::new();
            for follow in &left {
                pages.extend(fields.disclosers(&follow.table, &follow.row)?);
            }
            Ok(pages)
        })?;
        Ok((pages, left.iter().map(place).collect()))
    }

    /// docs/spec/sync/pages.yaml, Closed
    pub(crate) fn relist(
        &mut self,
        session: &Session,
        places: &[Place],
        awake: &dyn Fn(&str) -> bool,
    ) -> RemoteResult<()> {
        if places.is_empty() {
            return Ok(());
        }
        let owed = session.store.step(Partition, |store| {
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
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Reread
    pub(crate) fn shown(&mut self, at: &Place, shown: u64, more: bool) {
        let name = storage::reference(&at.0, &at.1, &at.2);
        let Some(held) = self.held.get_mut(&name) else {
            return;
        };
        held.shown = shown;
        let at = Some((shown, held.follow.up_to));
        if !more && held.passed != at {
            held.passed = at;
            self.passed.insert(name);
        }
    }

    pub(crate) fn unbound(
        &mut self,
        session: &Session,
        awake: &dyn Fn(&str) -> bool,
    ) -> RemoteResult<Vec<(String, String, String)>> {
        let mut unpassed = Vec::new();
        let found = session.store.step(Partition, |store| {
            let fields = store.fields();
            let mut found = Vec::new();
            for name in &self.passed {
                let Some(held) = self.held.get(name) else {
                    continue;
                };
                let follow = &held.follow;
                let bare = follow.cap.is_none();
                let page = if self.landing.contains(name)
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
                    unpassed.push(name.clone());
                }
            }
            Ok(found)
        })?;
        self.passed.clear();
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
        let held = self.held.remove(name)?;
        if let Seed::Wire { open, .. } = held.seed {
            self.opens.remove(&open);
        }
        Some(held.follow)
    }

    /// docs/spec/fields/feeds.yaml, Tail; docs/spec/fields/log.yaml, Unrendered
    fn moves(&self, follow: &Follow) -> bool {
        self.held.get(&follow.name).is_none_or(|held| {
            (held.follow.cap.is_none() && follow.cap.is_some())
                || Self::reopens(&held.follow, follow)
                || (held.follow.stand.unlanded() && !follow.stand.unlanded())
                || held.follow.waits != follow.waits
        })
    }

    fn reopens(was: &Follow, now: &Follow) -> bool {
        (was.up_to != now.up_to || was.stand != now.stand)
            && now.stand.unlanded()
            && now.cap.is_some()
    }

    fn track(&mut self, follow: Follow) -> bool {
        let name = follow.name.clone();
        let Some(held) = self.held.get_mut(&name) else {
            self.held.insert(
                name,
                Held {
                    follow,
                    seed: Seed::Unopened,
                    shown: 0,
                    passed: None,
                },
            );
            return false;
        };
        let anew = held.follow.up_to != follow.up_to
            || held.follow.stand.unlanded() != follow.stand.unlanded();
        let reopened = Self::reopens(&held.follow, &follow);
        held.follow = follow;
        if anew && held.follow.cap.is_some() {
            held.seed.stale();
        }
        reopened
    }

    #[cfg(feature = "counters")]
    pub(crate) fn stall(&self) -> String {
        let shown = self
            .held
            .iter()
            .filter(|(_, held)| !held.follow.stand.landed())
            .map(|(name, held)| {
                format!(
                    "{name} opened={} cap={} upTo={} landed={}",
                    held.seed.opened(),
                    held.follow.cap.is_some(),
                    held.follow.up_to.unwrap_or(-1),
                    held.follow.stand.landed()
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

    /// docs/spec/fields/feeds.yaml, Tail
    pub(crate) fn owing(&self) -> usize {
        self.opens.len()
    }

    pub(crate) fn landing(&self) -> usize {
        self.landing.len()
    }

    /// docs/spec/fields/log.yaml, Seeded
    pub(crate) fn unseeded(&mut self, at: &Place) {
        let name = storage::reference(&at.0, &at.1, &at.2);
        let owed = self
            .held
            .get_mut(&name)
            .is_some_and(|held| match held.seed {
                Seed::Unopened => true,
                Seed::Opened => held.follow.stand.unlanded(),
                Seed::Wire { open, current, .. } => {
                    held.seed = Seed::Wire {
                        open,
                        current,
                        unseeded: true,
                    };
                    false
                }
            });
        if owed {
            self.owed.insert(name);
        }
    }

    /// docs/spec/fields/log.yaml, Seeded
    pub(crate) fn open_owed(&mut self, session: &mut Session) -> RemoteResult<()> {
        while let Some(name) = self.owed.first().cloned() {
            self.open(session, &name)?;
            self.owed.remove(&name);
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Seeded
    fn open(&mut self, session: &mut Session, name: &str) -> RemoteResult<()> {
        let Some(epoch) = session.epoch()? else {
            if let Some(held) = self.held.get_mut(name) {
                held.seed = Seed::Unopened;
            }
            return Ok(());
        };
        let Some(held) = self.held.get_mut(name) else {
            return Ok(());
        };
        let follow = &held.follow;
        let at = place(follow);
        let digest = session
            .store
            .step(Partition, |store| Ok(store.fields().proof(&at)?))?;
        let row = session.store.step(Partition, |store| {
            Ok(store.fields().hosted(&follow.table, &follow.row)?)
        })?;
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
            .text("contract", &session.config.runtime.contract_id)
            .value("epoch", crate::push::epoch(&epoch))
            .value("fields", Value::Array(vec![field.finish()]))
            .request();
        let number = self.next;
        self.next = self.next.wrapping_add(1);
        held.seed = Seed::Wire {
            open: number,
            current: true,
            unseeded: false,
        };
        let grant = held.follow.cap.clone().zip(held.follow.up_to);
        self.opens.insert(
            number,
            Open {
                name: name.to_owned(),
                grant,
            },
        );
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
        (tick, ungranted): (&mut RemoteTick, &mut Ungranted),
    ) -> RemoteResult<Vec<(String, [u8; 8])>> {
        let Some(Open { name, grant }) = self.opens.remove(&number) else {
            return Ok(Vec::new());
        };
        let (mut stale, mut unseeded) = (false, false);
        if let Some(held) = self.held.get_mut(&name) {
            stale = held.follow.cap.clone().zip(held.follow.up_to) != grant;
            if let Seed::Wire {
                open,
                current,
                unseeded: asked,
            } = held.seed
                && open == number
            {
                unseeded = asked;
                held.seed = if current && !stale {
                    Seed::Opened
                } else {
                    Seed::Unopened
                };
            }
        }
        match &result {
            FunctionResult::Value(_) => {}
            refused => {
                let Some((refusal, _)) = capability_refused(refused) else {
                    return Err(function_result_error(WIRE_ENDPOINT_PUSH, refused));
                };
                tick.notice(RemoteMutationCause::new(
                    Some("EMBEDDED_INVALID_ARGUMENT"),
                    refusal,
                ));
            }
        }
        // docs/spec/fields/feeds.yaml, Unrevoked
        if stale {
            let reopens = unseeded
                && self.held.get(&name).is_some_and(|held| {
                    held.follow.cap.is_some() && matches!(held.seed, Seed::Unopened)
                });
            if reopens {
                self.open(session, &name)?;
            }
            return Ok(Vec::new());
        }
        let FunctionResult::Value(value) = result else {
            self.spent(&name, grant.as_ref(), ungranted);
            return self.ungrant(session, &name, grant);
        };
        let answer = Spans::exact(value.bytes(), "open answer", &["fields"])?;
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
            session.store.step(Partition, move |store| {
                Ok(store.fields().grant_all(&grants)?)
            })?;
        }
        if answered {
            return Ok(Vec::new());
        }
        self.spent(&name, grant.as_ref(), ungranted);
        self.unreached(session, [&name])
    }

    /// docs/spec/fields/feeds.yaml, Unrevoked, Durable
    fn spent(&self, name: &str, grant: Option<&(String, i64)>, ungranted: &mut Ungranted) {
        if let (Some(held), Some(grant)) = (self.held.get(name), grant) {
            ungranted.insert(place(&held.follow), grant.clone());
        }
    }

    /// docs/spec/fields/feeds.yaml, Unrevoked
    fn ungrant(
        &mut self,
        session: &mut Session,
        name: &str,
        refused: Option<(String, i64)>,
    ) -> RemoteResult<Vec<(String, [u8; 8])>> {
        let Some(held) = self.held.get_mut(name) else {
            return Ok(Vec::new());
        };
        held.follow.cap = None;
        held.follow.up_to = None;
        held.seed = Seed::Opened;
        let at = place(&held.follow);
        session.store.step(Partition, move |store| {
            let refused = refused.as_ref().map(|(cap, up_to)| (cap.as_str(), *up_to));
            Ok(store.fields().ungrant(&at, refused)?)
        })
    }

    fn unreached<'a>(
        &mut self,
        session: &mut Session,
        names: impl IntoIterator<Item = &'a String>,
    ) -> RemoteResult<Vec<(String, [u8; 8])>> {
        let mut unprinted = Vec::new();
        for name in names {
            if let Some(held) = self.held.get(name) {
                let at = place(&held.follow);
                unprinted.extend(
                    session
                        .store
                        .step(Partition, move |store| Ok(store.fields().unreached(&at)?))?,
                );
            }
        }
        Ok(unprinted)
    }
}

#[derive(Default)]
pub(crate) struct Followed {
    pub pages: Vec<String>,
    pub owing: Vec<Place>,
    pub reopened: Vec<Place>,
    pub moved: Vec<Place>,
    /// docs/spec/sync/pages.yaml, Rewritten
    pub unprinted: Vec<(String, [u8; 8])>,
}

fn place(follow: &Follow) -> Place {
    (
        follow.table.clone(),
        follow.row.clone(),
        follow.field.clone(),
    )
}
