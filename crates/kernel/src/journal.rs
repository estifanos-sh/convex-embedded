//! What the host told the core that outlives a store instance: the pack it installed, whether
//! the store runs its jobs, the token providers it installed and the replication it started; the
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
    /// The providers installed and not retired, in the order they were, with whether each has a
    /// source and a deployment that can accept its identity.
    providers: Vec<(u32, bool, bool)>,
    start: Option<RemoteOptions>,
}

impl Journal {
    /// Notes what `input` asks of the store that a reopened instance must be asked again.
    pub(crate) fn note(&mut self, input: &CoreInput<'_>) {
        match input {
            CoreInput::Install { root, files, .. } => {
                self.install = Some((root.clone(), files.clone()));
            }
            CoreInput::Jobs { local } => self.jobs = Some(*local),
            CoreInput::Auth {
                provider,
                source,
                replaces,
                hosted,
            } => {
                self.providers
                    .retain(|(held, ..)| Some(*held) != *replaces && held != provider);
                self.providers.push((*provider, *source, *hosted));
            }
            CoreInput::Retire { provider } => {
                self.providers.retain(|(held, ..)| held != provider);
            }
            CoreInput::Start { options, .. } => self.start = Some(options.clone()),
            CoreInput::Stop { .. } => self.start = None,
            _ => {}
        }
    }

    /// The inputs that ask a reopened instance what this one was asked, in the order they set it
    /// up: the pack, its jobs, the providers, then replication.
    pub(crate) fn replay(self) -> Vec<CoreInput<'static>> {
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
        for (provider, source, hosted) in self.providers {
            inputs.push(CoreInput::Auth {
                provider,
                source,
                replaces: None,
                hosted,
            });
        }
        if let Some(options) = self.start {
            inputs.push(CoreInput::Start {
                call: REPLAYED,
                options,
            });
        }
        inputs
    }
}
