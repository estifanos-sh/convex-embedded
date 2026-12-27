//! docs/spec/runtime/kernel.yaml, Journaled, Reopened; docs/spec/storage/end.md, Reopen

use binding::Sourced;
use std::collections::BTreeMap;

use binding::{CoreInput, PackFile, RemoteOptions};
use storage::StorageError;

/// docs/spec/runtime/kernel.yaml, Journaled, Dispatched
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asker {
    Host(u32),
    Replayed,
}

/// docs/spec/runtime/kernel.yaml, Journaled
#[derive(Clone)]
pub(crate) struct Install {
    pub(crate) call: Asker,
    pub(crate) root: String,
    pub(crate) files: Vec<PackFile>,
    pub(crate) icu: Option<String>,
    pub(crate) key: Option<String>,
    pub(crate) cache: Option<String>,
}

/// docs/spec/runtime/kernel.yaml, Journaled
pub(crate) enum Replayed {
    Install(Install),
    Jobs(bool),
    Start(RemoteOptions),
    /// docs/spec/mutations/online.yaml, Offline
    Stop,
}

/// docs/spec/runtime/kernel.yaml, Journaled; docs/spec/mutations/online.yaml, Offline
#[derive(Default)]
enum Started {
    #[default]
    Unset,
    Set(RemoteOptions),
    Stopped,
}

/// docs/spec/runtime/kernel.yaml, Journaled
pub(crate) enum Refused {
    /// docs/spec/runtime/kernel.yaml, Journaled
    Unserved,
    /// docs/spec/runtime/kernel.yaml, Journaled
    Serves,
    /// docs/spec/runtime/kernel.yaml, Journaled
    Moved,
}

/// docs/spec/runtime/pack/place.yaml, Kept
pub(crate) enum Replaced {
    /// docs/spec/runtime/pack/place.yaml, Bundled
    Unplaced,
    /// docs/spec/runtime/pack/place.yaml, Kept, Pruned
    Placed { before: Option<String> },
}

/// docs/spec/runtime/kernel.yaml, Journaled
struct Live {
    install: Install,
    generation: Option<i64>,
}

#[derive(Default)]
pub(crate) struct Journal {
    /// docs/spec/runtime/kernel.yaml, Journaled
    install: Option<Install>,
    /// docs/spec/runtime/kernel.yaml, Journaled
    serving: Option<Live>,
    jobs: Option<bool>,
    /// docs/spec/runtime/kernel.yaml, Journaled
    providers: BTreeMap<u32, bool>,
    /// docs/spec/runtime/kernel.yaml, Journaled
    sets: BTreeMap<u64, (u32, Sourced, bool, u32)>,
    /// docs/spec/runtime/kernel.yaml, Journaled
    placed: BTreeMap<u32, u64>,
    /// docs/spec/runtime/kernel.yaml, Journaled
    hidden: BTreeMap<u32, u64>,
    order: u64,
    start: Started,
}

/// docs/spec/runtime/kernel.yaml, Journaled
pub(crate) type Replay = (
    Vec<(u32, bool)>,
    Vec<u32>,
    Vec<(u32, Sourced, bool, u32)>,
    Vec<u32>,
    Vec<Replayed>,
);

impl Journal {
    /// docs/spec/runtime/kernel.yaml, Journaled
    pub(crate) fn note(&mut self, input: &CoreInput<'_>) {
        match input {
            CoreInput::Jobs { local } => self.jobs = Some(*local),
            CoreInput::Start { options, .. } => self.started(options),
            CoreInput::Stop { .. } => self.stopped(),
            _ => {}
        }
    }

    /// docs/spec/runtime/kernel.yaml, Journaled
    pub(crate) fn started(&mut self, options: &RemoteOptions) {
        self.start = Started::Set(options.clone());
    }

    /// docs/spec/runtime/kernel.yaml, Journaled
    pub(crate) fn installed(&mut self, install: Install) {
        self.install = Some(install);
    }

    /// docs/spec/runtime/kernel.yaml, Journaled; docs/spec/runtime/pack/place.yaml, Kept
    pub(crate) fn serves(&mut self, call: Asker, generation: Option<i64>) -> Replaced {
        let Some(install) = self.install.take_if(|install| install.call == call) else {
            return Replaced::Unplaced;
        };
        let placed = !install.files.is_empty();
        let before = self.serving.replace(Live {
            install,
            generation,
        });
        if placed {
            Replaced::Placed {
                before: before.map(|before| before.install.root),
            }
        } else {
            Replaced::Unplaced
        }
    }

    /// docs/spec/runtime/kernel.yaml, Journaled
    pub(crate) fn refused(
        &mut self,
        call: Asker,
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

    /// docs/spec/runtime/kernel.yaml, Journaled
    pub(crate) fn again(&mut self) -> Option<Install> {
        self.serving.take().map(|serving| Install {
            call: Asker::Replayed,
            ..serving.install
        })
    }

    pub(crate) fn arrived(&mut self, provider: u32, hosted: bool) {
        self.providers.insert(provider, hosted);
    }

    /// docs/spec/runtime/kernel.yaml, Journaled
    pub(crate) fn set(&mut self, provider: u32, source: Sourced, fresh: bool, generation: u32) {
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

    /// docs/spec/runtime/kernel.yaml, Journaled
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

    /// docs/spec/runtime/kernel.yaml, Journaled
    pub(crate) fn stopped(&mut self) {
        if matches!(self.start, Started::Set(_)) {
            self.start = Started::Stopped;
        }
    }

    /// docs/spec/runtime/kernel.yaml, Journaled; docs/spec/storage/end.md, Reopen
    pub(crate) fn replay(
        &mut self,
        owed: Option<Asker>,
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
        let mut serving = serving.map(|serving| Live {
            generation: serving.generation.filter(|_| !emptied),
            ..serving
        });
        let mut inputs = Vec::new();
        inputs.extend(match install {
            Some(install) if owed == Some(install.call) => {
                self.serving = serving.take();
                Some(Replayed::Install(install))
            }
            _ => serving
                .filter(|serving| active.is_ok_and(|active| active == serving.generation))
                .map(|serving| {
                    Replayed::Install(Install {
                        call: Asker::Replayed,
                        ..serving.install
                    })
                }),
        });
        if let Some(local) = jobs {
            inputs.push(Replayed::Jobs(local));
        }
        match start {
            Started::Unset => {}
            Started::Set(options) => inputs.push(Replayed::Start(options)),
            Started::Stopped => {
                self.start = Started::Stopped;
                inputs.push(Replayed::Stop);
            }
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
