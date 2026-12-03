//! What the host told the core that outlives a store instance: the pack it installed, whether
//! the store runs its jobs, the providers of the clients that arrived, the sources set on them and
//! which pages are hidden, and the replication it started; the
//! watches its subscribers share are the fan's (`fan.rs`), which the core opens again after these.
//! A failed durable sync, or a panic in a store job, ends the instance, and its
//! owner reopens the same path (docs/spec/storage/end.md, Reopen): the core is that owner, on every
//! host, and gives the reopened instance these inputs again, so the host serves on as it did.

use std::collections::BTreeMap;

use binding::{CoreInput, PackFile, RemoteOptions};
use storage::StorageError;

/// The call id the core's own replay of an input is answered under, which no host hears.
pub(crate) const REPLAYED: u32 = u32::MAX - 2;

/// The pack the host installed, as `CoreInput::Install` named it, and the call it asked under.
struct Install {
    call: u32,
    root: String,
    files: Vec<PackFile>,
    icu: Option<String>,
    key: Option<String>,
    cache: Option<String>,
}

/// What an install's refusal leaves serving.
pub(crate) enum Refused {
    /// No pack served before it, or the refused install is not the one the core took.
    Unserved,
    /// The pack that served before it serves on.
    Serves,
    /// A cutover moved the store off the generation the serving pack was answered on.
    Moved,
}

/// The install whose pack serves, and the generation the store stood on when it was answered:
/// `None` once an emptying took that store.
struct Serving {
    install: Install,
    generation: Option<i64>,
}

#[derive(Default)]
pub(crate) struct Journal {
    /// The install the core took last, which a reopen asks again only while it is owed.
    install: Option<Install>,
    /// The install answered done last, whose pack serves until another is: a refused install
    /// leaves it serving, on this instance and the reopened one.
    serving: Option<Serving>,
    jobs: Option<bool>,
    /// The providers of the clients that arrived and have not left, numbered in the order they
    /// arrived, with whether each replicates.
    providers: BTreeMap<u32, bool>,
    /// The source last set on each of them, by the order they were set: whether it has one, was
    /// set fresh, and which of the provider's sources it is.
    sets: BTreeMap<u64, (u32, bool, bool, u32)>,
    /// Where each provider's set stands in `sets`.
    placed: BTreeMap<u32, u64>,
    /// The providers whose pages are hidden: since their place among the sets where the hide was
    /// stamped, 0 where it was not, as `remote::Claims` stamps it.
    hidden: BTreeMap<u32, u64>,
    order: u64,
    start: Option<RemoteOptions>,
}

/// What a reopened instance is asked again: the providers to enter, the pages hidden before any
/// claim, the sources to set on them, the pages hidden since, in order, then the inputs.
pub(crate) type Replay = (
    Vec<(u32, bool)>,
    Vec<u32>,
    Vec<(u32, bool, bool, u32)>,
    Vec<u32>,
    Vec<CoreInput<'static>>,
);

impl Journal {
    /// Notes what `input` asks of the store that a reopened instance must be asked again. An
    /// install is noted once the core takes it (`installed`).
    pub(crate) fn note(&mut self, input: &CoreInput<'_>) {
        match input {
            CoreInput::Jobs { local } => self.jobs = Some(*local),
            CoreInput::Start { options, .. } => self.start = Some(options.clone()),
            CoreInput::Stop { .. } => self.start = None,
            _ => {}
        }
    }

    /// The install `input` the core took, which replaces any taken before it.
    pub(crate) fn installed(&mut self, input: &CoreInput<'_>) {
        if let CoreInput::Install {
            call,
            root,
            files,
            icu,
            key,
            cache,
        } = input
        {
            self.install = Some(Install {
                call: *call,
                root: root.clone(),
                files: files.clone(),
                icu: icu.clone(),
                key: key.clone(),
                cache: cache.clone(),
            });
        }
    }

    /// The install `call` answered done, the store standing on `generation`: its pack is the one
    /// that serves.
    pub(crate) fn serves(&mut self, call: u32, generation: Option<i64>) {
        if self
            .install
            .as_ref()
            .is_some_and(|install| install.call == call)
        {
            self.serving = self.install.take().map(|install| Serving {
                install,
                generation,
            });
        }
    }

    /// The install `call` the core took was refused, the store standing on `active`: the pack
    /// that serves serves on while that is the generation it was answered on; once a cutover moved
    /// the store, no pack serves, for none may migrate it back. A store that cannot answer leaves
    /// it to the reopened one (`replay`).
    pub(crate) fn refused(
        &mut self,
        call: u32,
        active: Result<Option<i64>, StorageError>,
    ) -> Refused {
        if self
            .install
            .as_ref()
            .is_none_or(|install| install.call != call)
        {
            return Refused::Unserved;
        }
        self.install = None;
        let (Some(serving), Ok(active)) = (&self.serving, active) else {
            return Refused::Unserved;
        };
        if active == serving.generation {
            Refused::Serves
        } else {
            self.serving = None;
            Refused::Moved
        }
    }

    /// The pack that serves, installed again under the core's own call; it serves no more until
    /// that install is answered done.
    pub(crate) fn again(&mut self) -> Option<CoreInput<'static>> {
        self.serving
            .take()
            .map(|serving| serving.install.input(REPLAYED))
    }

    pub(crate) fn arrived(&mut self, provider: u32, hosted: bool) {
        self.providers.insert(provider, hosted);
    }

    /// A carried source keeps the place and rank of the set before it, as `remote::Claims` does.
    pub(crate) fn set(&mut self, provider: u32, source: bool, fresh: bool, generation: u32) {
        let placed = self.placed.get(&provider).copied();
        if let Some(set) = placed.and_then(|order| self.sets.get_mut(&order))
            && !fresh
        {
            set.1 = source;
            set.3 = generation;
            return;
        }
        if let Some(order) = placed {
            self.sets.remove(&order);
        }
        self.order += 1;
        self.sets
            .insert(self.order, (provider, source, fresh, generation));
        self.placed.insert(provider, self.order);
    }

    /// The page of `provider` was shown or hidden, the hide `stamped` as its claim stood.
    pub(crate) fn shown(&mut self, provider: u32, visible: bool, stamped: bool) {
        if !self.providers.contains_key(&provider) {
            return;
        }
        if visible {
            self.hidden.remove(&provider);
            return;
        }
        let at = if stamped {
            self.order += 1;
            self.order
        } else {
            0
        };
        self.hidden.insert(provider, at);
    }

    pub(crate) fn retired(&mut self, provider: u32) {
        self.providers.remove(&provider);
        self.hidden.remove(&provider);
        if let Some(order) = self.placed.remove(&provider) {
            self.sets.remove(&order);
        }
    }

    /// Replication stopped with no client left that replicates.
    pub(crate) fn stopped(&mut self) {
        self.start = None;
    }

    /// What asks a reopened instance what this one was asked, in the order it set it up: the
    /// providers and their sources, then the pack, its jobs, and replication. The install the
    /// host still waits on, `owed`, is asked under the host's call, so the reopened instance
    /// answers it once, and the pack that served stays the journal's, to serve again should the
    /// reopened instance refuse that install; else the pack that served is installed again while
    /// the reopened store stands, `active`, on the generation it was answered on, never one the
    /// host heard refused (docs/spec/storage/end.md, Reopen). An `emptied` store holds no generation
    /// the serving pack was answered on.
    pub(crate) fn replay(
        &mut self,
        owed: Option<u32>,
        emptied: bool,
        active: Result<Option<i64>, StorageError>,
    ) -> Replay {
        let Self {
            install,
            serving,
            jobs,
            providers,
            sets,
            hidden,
            start,
            ..
        } = std::mem::take(self);
        let mut serving = serving.map(|serving| Serving {
            generation: serving.generation.filter(|_| !emptied),
            ..serving
        });
        let mut inputs = Vec::new();
        inputs.extend(match install {
            Some(install) if owed == Some(install.call) => {
                self.serving = serving.take();
                let call = install.call;
                Some(install.input(call))
            }
            _ => serving
                .filter(|serving| active.is_ok_and(|active| active == serving.generation))
                .map(|serving| serving.install.input(REPLAYED)),
        });
        if let Some(local) = jobs {
            inputs.push(CoreInput::Jobs { local });
        }
        if let Some(options) = start {
            inputs.push(CoreInput::Start {
                call: REPLAYED,
                options,
            });
        }
        let mut stamped = hidden
            .iter()
            .filter(|(_, at)| **at > 0)
            .map(|(provider, at)| (*at, *provider))
            .collect::<Vec<_>>();
        stamped.sort_unstable();
        (
            providers.into_iter().collect(),
            hidden
                .into_iter()
                .filter(|(_, at)| *at == 0)
                .map(|(provider, _)| provider)
                .collect(),
            sets.into_values().collect(),
            stamped.into_iter().map(|(_, provider)| provider).collect(),
            inputs,
        )
    }
}

impl Install {
    /// The install asked again under `call`.
    fn input(self, call: u32) -> CoreInput<'static> {
        CoreInput::Install {
            call,
            root: self.root,
            files: self.files,
            icu: self.icu,
            key: self.key,
            cache: self.cache,
        }
    }
}
