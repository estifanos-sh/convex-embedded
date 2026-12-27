//! docs/spec/runtime/kernel.yaml, Owned

use std::sync::Arc;

use storage::{EmbeddedStore, Owed, StorageError};
use value::{Entropy, Time};

use crate::asks::Asks;
use crate::broken::{self, Broken};
use crate::calls::{Calls, Tenure};
use crate::client::ClientState;
use crate::files::Files;
use crate::handlers::Handlers;
use crate::host::Opened;
use crate::hosted::Hosted;
use crate::identity::Identity;
use crate::install::Install;
use crate::journal::Journal;
use crate::peers::Peers;
use crate::reads::Tally;
use crate::reconcile::Carrier;
use crate::replication::Replication;
use crate::report::Reports;
use crate::runs::Fetches;
use crate::schedule::Schedule;
use crate::sealer::Sealer;
use crate::slot::Slot;
use crate::tabs::Tabs;
use crate::watches::Watches;

pub(crate) struct Open {
    pub(crate) store: Arc<EmbeddedStore>,
    pub(crate) identity: Identity,
    pub(crate) client: ClientState,
    pub(crate) calls: Calls,
    pub(crate) watches: Watches,
    /// docs/spec/runtime/kernel.yaml, Gauged
    pub(crate) tally: Tally,
    /// docs/spec/runtime/kernel.yaml, Opened
    pub(crate) handlers: Option<Handlers>,
    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fetches: Fetches,
    pub(crate) replication: Replication,
    /// docs/spec/fields/sealed.yaml, Delivered
    pub(crate) sealer: Sealer,
    /// docs/spec/sync/keys.yaml, Entropy
    pub(crate) sealing: seal::Entropy,
    /// docs/spec/sync/peers.yaml, Members
    pub(crate) peers: Peers,
    pub(crate) schedule: Schedule,
    pub(crate) files: Files,
    /// docs/spec/sync/keys.yaml, Slot
    pub(crate) slot: Slot,
    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) tabs: Tabs,
    /// docs/spec/runtime/kernel.yaml, Stored
    pub(crate) asks: Asks,
    /// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/end.md, Sync, Watches
    pub(crate) carry: Carrier,
    /// docs/spec/runtime/kernel.yaml, Journaled
    pub(crate) journal: Journal,
    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) hosted: Hosted,
    /// docs/spec/sync/peers.yaml, Observed
    pub(crate) reports: Reports,
    /// docs/spec/runtime/kernel.yaml, Installed
    pub(crate) install: Install,
    #[cfg(feature = "counters")]
    pub(crate) counters: crate::probe::Counters,
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Owned, Broken; docs/spec/storage/end.md, Corrupt;
    /// docs/spec/storage/lifecycle.yaml, Owed
    #[expect(
        clippy::arc_with_non_send_sync,
        reason = "docs/spec/runtime/kernel.yaml, Owned"
    )]
    #[expect(
        clippy::self_named_constructors,
        reason = "docs/engineering/shape.yaml, Records"
    )]
    pub(crate) fn open(
        opened: &Opened,
        entropy: &mut Entropy,
        (now, emptied): (Time, bool),
        broken: &mut Broken,
    ) -> Result<Self, StorageError> {
        let open = if emptied {
            EmbeddedStore::open_emptied
        } else {
            EmbeddedStore::open
        };
        let store = Arc::new(open(
            &opened.path,
            &opened.selector_key,
            &opened.default_identity_key,
            entropy.read(),
            opened.key,
            now,
        )?);
        let sealing = seal::Entropy::new(entropy.read());
        // docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/lifecycle.yaml, Owed
        let mut owed = Owed::Fresh(());
        let (key, identity) = loop {
            match broken::run(&store, owed.input(), &mut (), |(), (), step| {
                step.identity().read()
            }) {
                broken::Attempt::Landed(standing) => break standing,
                broken::Attempt::Failed(error) | broken::Attempt::Joined(error) => {
                    owed = owed.unread(error)?;
                    if let Owed::Again { first, .. } = &owed {
                        broken.noted(&first.clone().into());
                    }
                }
                broken::Attempt::Refused(reason) => return Err(reason.error()),
            }
        };
        Ok(Self {
            identity: Identity::new(opened.default_identity_key.clone()),
            client: ClientState::default(),
            calls: Calls::new(Tenure { key, identity }),
            watches: Watches::new(Arc::clone(&store)),
            tally: Tally::default(),
            handlers: None,
            fetches: Fetches::default(),
            replication: Replication::default(),
            sealer: Sealer::default(),
            sealing,
            peers: Peers::default(),
            schedule: Schedule::default(),
            files: Files::default(),
            slot: Slot::new(&opened.selector_key),
            tabs: Tabs::default(),
            asks: Asks::default(),
            carry: Carrier::default(),
            journal: Journal::default(),
            hosted: Hosted::default(),
            reports: Reports::default(),
            install: Install::default(),
            #[cfg(feature = "counters")]
            counters: crate::probe::Counters::default(),
            store,
        })
    }
}
