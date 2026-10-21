//! What the host told the core that outlives a store instance: the pack it installed, whether
//! the store runs its jobs, the providers of the clients that arrived and the sources set on them,
//! and the replication it started; the
//! watches its subscribers share are the fan's (`fan.rs`), which the core opens again after these.
//! A failed durable sync, or a panic in a store job, ends the instance, and its
//! owner reopens the same path (docs/laws/settlement.md): the core is that owner, on every host,
//! and gives the reopened instance these inputs again, so the host serves on as it did.

use binding::{CoreInput, PackFile, RemoteOptions};

/// The call id the core's own replay of an input is answered under, which no host hears.
pub(crate) const REPLAYED: u32 = u32::MAX - 2;

#[derive(Default)]
pub(crate) struct Journal {
    install: Option<(String, Vec<PackFile>)>,
    jobs: Option<bool>,
    /// The providers of the clients that arrived and have not left, in the order they arrived,
    /// with whether each replicates.
    providers: Vec<(u32, bool)>,
    /// The source last set on each of them, in the order they were set: whether it has one, was
    /// set fresh, and which of the provider's sources it is.
    sets: Vec<(u32, bool, bool, u32)>,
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
    /// Notes what `input` asks of the store that a reopened instance must be asked again.
    pub(crate) fn note(&mut self, input: &CoreInput<'_>) {
        match input {
            CoreInput::Install { root, files, .. } => {
                self.install = Some((root.clone(), files.clone()));
            }
            CoreInput::Jobs { local } => self.jobs = Some(*local),
            CoreInput::Start { options, .. } => self.start = Some(options.clone()),
            CoreInput::Stop { .. } => self.start = None,
            _ => {}
        }
    }

    pub(crate) fn arrived(&mut self, provider: u32, hosted: bool) {
        self.providers.push((provider, hosted));
    }

    /// A carried source keeps the place and rank of the set before it, as `remote::Claims` does.
    pub(crate) fn set(&mut self, provider: u32, source: bool, fresh: bool, generation: u32) {
        let held = self.sets.iter_mut().find(|(held, ..)| *held == provider);
        match held {
            Some(set) if !fresh => {
                set.1 = source;
                set.3 = generation;
            }
            _ => {
                self.sets.retain(|(held, ..)| *held != provider);
                self.sets.push((provider, source, fresh, generation));
            }
        }
    }

    pub(crate) fn retired(&mut self, provider: u32) {
        self.providers.retain(|(held, _)| *held != provider);
        self.sets.retain(|(held, ..)| *held != provider);
    }

    /// Replication stopped with no client left that replicates.
    pub(crate) fn stopped(&mut self) {
        self.start = None;
    }

    /// What asks a reopened instance what this one was asked, in the order it set it up: the
    /// providers and their sources, then the pack, its jobs, and replication.
    pub(crate) fn replay(self) -> Replay {
        let mut inputs = Vec::new();
        if let Some((root, files)) = self.install {
            inputs.push(CoreInput::Install {
                call: REPLAYED,
                root,
                files,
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
        (self.providers, self.sets, inputs)
    }
}
