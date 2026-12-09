//! The scope a hosted watch holds, and its enrolment.

use super::super::Watches;
use super::super::scope::{Held, Watch};
use crate::handlers::cursor::Cursor;
use crate::handlers::registry::{self, Placement};
use remote::RemoteSubscription;
use std::collections::BTreeSet;
use storage::StorageError;
use value::{Domain, Object, Value};

use super::{Described, Last, Lens, SPAN, unpaged};

impl Watches {
    /// Asks every watch its scope again and drops every formed subscription. A watch it scopes
    /// anew runs again, as does one healing.
    pub(super) fn forget(&mut self) {
        let watches: Vec<Watch> = self.watched.keys().copied().collect();
        for watch in watches {
            let was = self.hosts.scoped.contains(&watch);
            let scoped = self.rescope(watch, false);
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

    /// The watches that answer into the retained result `key`.
    pub(crate) fn holders(&self, key: &str) -> impl Iterator<Item = Watch> + use<'_> {
        self.hosts.scope.holders(key)
    }

    /// The host moved whether `watch` reads the deployment's copy: whether it reads that copy
    /// from now on where it did not, `None` for a watch it does not run. A watch that does
    /// publishes its next answer, whatever it last published, which was not that copy.
    pub(crate) fn scoped(&mut self, watch: Watch, hosted: bool, left: bool) -> Option<bool> {
        let entry = self.watched.get_mut(&watch)?;
        if entry.view.hosted == hosted {
            return Some(false);
        }
        entry.view.hosted = hosted;
        let was = self.hosts.scoped.contains(&watch);
        let scoped = self.rescope(watch, left);
        if scoped == was {
            return Some(false);
        }
        self.again(watch);
        if scoped && let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.last = Last::Unloaded;
        }
        Some(scoped)
    }

    /// Whether the store replicates, so a watch asked for the deployment's copy reads it.
    pub(crate) const fn replicating(&self) -> bool {
        self.hosts.replicates
    }

    /// Whether `watch` reads the deployment's copy now, enrolling it accordingly.
    pub(in super::super) fn rescope(&mut self, watch: Watch, left: bool) -> bool {
        let scoped = self.hosts.replicates
            && self
                .watched
                .get(&watch)
                .is_some_and(|entry| entry.view.hosted);
        self.enroll(watch, scoped, left);
        scoped
    }

    pub(super) fn enroll(&mut self, watch: Watch, scoped: bool, left: bool) {
        if scoped == self.hosts.scoped.contains(&watch) {
            return;
        }
        if scoped {
            // A done answer pinned while no hosted copy existed said only what the device held;
            // kept, it would pin the hosted page at the end of the range and pull the whole table.
            if let Some(entry) = self.watched.get_mut(&watch) {
                let before = entry.view.ends.clone();
                entry
                    .view
                    .ends
                    .retain(|_, end| Cursor::decode(end).is_some_and(|end| !end.is_end()));
                if entry.view.ends.len() != before.len() {
                    self.keep(watch, None);
                    self.ended(watch, &before);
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
            self.hosts.scope.release(watch, held, left);
        }
    }

    /// Replaces the subscription kept for `watch`, keeping the scope and its indexes in step.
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
        // A subscription formed again as it was holds as it did: the client hears nothing of it.
        let unmoved = matches!((old, new), (Some(old), Some(new)) if old.same(new));
        if scoped
            && !unmoved
            && let Some(held) = old
        {
            self.hosts.scope.release(watch, held, false);
        }
        let Some(described) = &entry.view.described else {
            if scoped {
                self.hosts.pending.insert(watch);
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
    }

    /// The hosted subscription `watch` forms in the partition the store stands in, kept when it
    /// could be formed; the result key it answers into, `None` for a function of the device
    /// alone or one not formed yet.
    pub(super) fn describe(
        &mut self,
        watch: Watch,
        lens: &Lens<'_>,
    ) -> Result<Option<String>, StorageError> {
        let Some(entry) = self.watched.get(&watch) else {
            return Ok(None);
        };
        if let Some(described) = &entry.view.described
            && described.whole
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
        let formed = self.form(watch, walk, &mut touched);
        // A watch's arguments and boundary name the same rows whatever their mappings, so it
        // stays filed under them until it closes; one not formed waits on their mapping.
        self.file(watch, touched);
        let Some(formed) = formed? else {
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
