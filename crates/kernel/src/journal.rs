//! What the host told the core that outlives a store instance: the pack it installed, whether
//! the store runs its jobs, the providers of the clients that arrived and the sources set on them,
//! and the replication it started; the
//! watches its subscribers share are the fan's (`fan.rs`), which the core opens again after these.
//! A failed durable sync, or a panic in a store job, ends the instance, and its
//! owner reopens the same path (docs/spec/storage/end.md, Reopen): the core is that owner, on every
//! host, and gives the reopened instance these inputs again, so the host serves on as it did.

use std::collections::BTreeMap;

use binding::{CoreInput, PackFile, RemoteOptions};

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

#[derive(Default)]
pub(crate) struct Journal {
    /// The install the core took last, which a reopen asks again only while it is owed.
    install: Option<Install>,
    /// The install answered done last, whose pack serves until another is: a refused install
    /// leaves it serving, on this instance and the reopened one.
    serving: Option<Install>,
    jobs: Option<bool>,
    /// The providers of the clients that arrived and have not left, numbered in the order they
    /// arrived, with whether each replicates.
    providers: BTreeMap<u32, bool>,
    /// The source last set on each of them, by the order they were set: whether it has one, was
    /// set fresh, and which of the provider's sources it is.
    sets: BTreeMap<u64, (u32, bool, bool, u32)>,
    /// Where each provider's set stands in `sets`.
    placed: BTreeMap<u32, u64>,
    order: u64,
    start: Option<RemoteOptions>,
}

/// What a reopened instance is asked again: the providers to enter, the sources to set on them,
/// then the inputs.
pub(crate) type Replay = (
    Vec<(u32, bool)>,
    Vec<(u32, bool, bool, u32)>,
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

    /// The install `call` answered done: its pack is the one that serves.
    pub(crate) fn serves(&mut self, call: u32) {
        if self
            .install
            .as_ref()
            .is_some_and(|install| install.call == call)
        {
            self.serving = self.install.take();
        }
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

    pub(crate) fn retired(&mut self, provider: u32) {
        self.providers.remove(&provider);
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
    /// answers it once; else the pack that served is installed again, never one the host heard
    /// refused (docs/spec/storage/end.md, Reopen).
    pub(crate) fn replay(self, owed: Option<u32>) -> Replay {
        let mut inputs = Vec::new();
        let install = match self.install {
            Some(install) if owed == Some(install.call) => Some(install),
            _ => self.serving.map(|serving| Install {
                call: REPLAYED,
                ..serving
            }),
        };
        if let Some(Install {
            call,
            root,
            files,
            icu,
            key,
            cache,
        }) = install
        {
            inputs.push(CoreInput::Install {
                call,
                root,
                files,
                icu,
                key,
                cache,
            });
        }
        if let Some(local) = self.jobs {
            inputs.push(CoreInput::Jobs { local });
        }
        if let Some(options) = self.start {
            inputs.push(CoreInput::Start {
                call: REPLAYED,
                options,
            });
        }
        (
            self.providers.into_iter().collect(),
            self.sets.into_values().collect(),
            inputs,
        )
    }
}
