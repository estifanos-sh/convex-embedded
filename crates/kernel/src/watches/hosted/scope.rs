//! docs/spec/runtime/dispatch.yaml, Scoped

use super::super::Watches;
use super::super::scope::{Held, Watch};
use crate::handlers::registry::{self, Placement};
use crate::outbox::Outbox;
use remote::RemoteSubscription;
use std::collections::BTreeSet;
use storage::StorageError;
use value::{Domain, Object, Value};

use super::{Described, Last, Lens, SPAN, unpaged};

impl Watches {
    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn forget(&mut self, outbox: &mut Outbox) {
        let watches: Vec<Watch> = self.watched.keys().copied().collect();
        for watch in watches {
            let was = self.hosts.scoped.contains(&watch);
            let scoped = self.rescope(watch, outbox);
            self.keep(watch, None);
            let healing = self
                .watched
                .get(&watch)
                .is_some_and(|entry| entry.view.healing);
            if (scoped && !was) || healing {
                self.again(watch);
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(crate) fn holders(&self, key: &str) -> impl Iterator<Item = Watch> + use<'_> {
        self.hosts.scope.holders(key)
    }

    /// docs/spec/runtime/dispatch.yaml, Reach, Scoped
    pub(crate) fn scoped(
        &mut self,
        watch: Watch,
        hosted: bool,
        outbox: &mut Outbox,
    ) -> Option<bool> {
        let entry = self.watched.get_mut(&watch)?;
        if entry.view.hosted == hosted {
            return Some(false);
        }
        entry.view.hosted = hosted;
        let was = self.hosts.scoped.contains(&watch);
        let scoped = self.rescope(watch, outbox);
        if scoped == was {
            return Some(false);
        }
        self.again(watch);
        if scoped && let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.last = Last::Unloaded;
        }
        Some(scoped)
    }

    /// docs/spec/runtime/dispatch.yaml, Reach, Scoped
    pub(crate) const fn replicating(&self) -> bool {
        self.hosts.replicates
    }

    /// docs/spec/runtime/dispatch.yaml, Reach, Scoped
    pub(in super::super) fn rescope(&mut self, watch: Watch, outbox: &mut Outbox) -> bool {
        let scoped = self.hosts.replicates
            && self
                .watched
                .get(&watch)
                .is_some_and(|entry| entry.view.hosted);
        self.enroll(watch, scoped, outbox);
        scoped
    }

    pub(super) fn enroll(&mut self, watch: Watch, scoped: bool, outbox: &mut Outbox) {
        if scoped == self.hosts.scoped.contains(&watch) {
            return;
        }
        if scoped {
            // docs/spec/runtime/dispatch.yaml, Pinned
            if let Some(entry) = self.watched.get_mut(&watch) {
                let before = entry.view.ends.clone();
                entry.view.ends.retain_open();
                if entry.view.ends != before {
                    self.keep(watch, None);
                    self.ended(watch, &before, outbox);
                }
            }
            self.hosts.scoped.insert(watch);
            match self
                .watched
                .get(&watch)
                .and_then(|entry| entry.view.described.as_ref())
            {
                None => {
                    self.hosts.pending.insert(watch);
                }
                Some(described) => {
                    if let Some(held) = &described.held {
                        self.hosts.scope.hold(watch, held);
                    }
                }
            }
            return;
        }
        self.hosts.scoped.remove(&watch);
        self.hosts.pending.remove(&watch);
        if let Some(held) = self
            .watched
            .get(&watch)
            .and_then(|entry| entry.view.described.as_ref())
            .and_then(|described| described.held.as_ref())
        {
            self.hosts.scope.release(watch, held);
        }
        if !self.stalled(watch) && self.late.remove(&watch) {
            self.again(watch);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(super) fn keep(&mut self, watch: Watch, described: Option<Described>) {
        let scoped = self.hosts.scoped.contains(&watch);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        let old = std::mem::replace(&mut entry.view.described, described);
        let old = old.as_ref().and_then(|old| old.held.as_ref());
        let new = entry
            .view
            .described
            .as_ref()
            .and_then(|described| described.held.as_ref());
        // docs/spec/runtime/dispatch.yaml, Scoped
        let unmoved = matches!((old, new), (Some(old), Some(new)) if old.same(new));
        if scoped
            && !unmoved
            && let Some(held) = old
        {
            self.hosts.scope.release(watch, held);
        }
        let Some(described) = &entry.view.described else {
            if scoped {
                self.hosts.pending.insert(watch);
            }
            if !unmoved && !self.stalled(watch) && self.late.remove(&watch) {
                self.again(watch);
            }
            return;
        };
        if !scoped {
            return;
        }
        self.hosts.pending.remove(&watch);
        if let (Some(held), false) = (&described.held, unmoved) {
            self.hosts.scope.hold(watch, held);
        }
        if !unmoved && !self.stalled(watch) && self.late.remove(&watch) {
            self.again(watch);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn describe(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        lens: &Lens<'_>,
    ) -> Result<Option<String>, StorageError> {
        let Some(entry) = self.watched.get(&watch) else {
            return Ok(None);
        };
        if let Some(described) = &entry.view.described
            && described.identity == lens.partition
        {
            return Ok(described.held.as_ref().map(|held| held.key().to_owned()));
        }
        let name = registry::canonical(&entry.request.name);
        let Some((registry, function)) = lens
            .registry
            .and_then(|registry| Some((registry, registry.get(name)?)))
        else {
            return Ok(None);
        };
        if function.placement == Placement::Local {
            self.keep(
                watch,
                Some(Described {
                    identity: lens.partition.to_owned(),
                    held: None,
                    whole: true,
                }),
            );
            return Ok(None);
        }
        let mut touched = BTreeSet::new();
        let walk = registry.declared(function)?.walk.as_ref();
        let formed = self.form(step, watch, walk, &mut touched)?;
        if formed.is_none() {
            for (table, id) in &touched {
                if Self::nameless(step, table, id)? {
                    (self.hosts.unnamed)
                        .insert((table.clone(), id.clone()), remote::Unpaired::Held);
                }
            }
        }
        // docs/spec/runtime/dispatch.yaml, Formed
        self.file(watch, touched);
        let Some(formed) = formed else {
            return Ok(None);
        };
        let Some(entry) = self.watched.get(&watch) else {
            return Ok(None);
        };
        let mut spanned = formed.args.clone();
        unpaged(&mut spanned);
        let mut keyed = Object::new();
        keyed.insert("functionPath", Value::String(entry.request.name.clone()));
        keyed.insert("args", spanned);
        keyed.insert("start", formed.start);
        keyed.insert("identity", Value::String(lens.partition.to_owned()));
        keyed.insert("schemaHash", Value::String(lens.hashes.0.to_owned()));
        keyed.insert("moduleGraphHash", Value::String(lens.hashes.1.to_owned()));
        let mut key =
            value::Hex::encode(&Domain::VALUE.hash(&Value::Object(keyed.clone()).encode()));
        key.truncate(SPAN);
        keyed.insert("args", formed.args.clone());
        let whole = value::Hex::encode(&Domain::VALUE.hash(&Value::Object(keyed).encode()));
        key.push_str(whole.get(SPAN..).unwrap_or_default());
        let whole =
            (entry.view.ends.is_empty() && entry.view.end.is_none()) || formed.end.is_some();
        let subscription = RemoteSubscription {
            pull_fn: entry.request.name.as_str().into(),
            pull_args: formed.args,
            result_cache_key: key.as_str().into(),
            cursor: formed.cursor.map(Box::new),
            end: formed.end.map(Box::new),
        };
        self.keep(
            watch,
            Some(Described {
                identity: lens.partition.to_owned(),
                held: Some(Held::new(subscription)),
                whole,
            }),
        );
        Ok(Some(key))
    }
}
