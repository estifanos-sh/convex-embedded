//! docs/spec/sync/peers.yaml, Room, Lent; docs/spec/storage/durability.md, Savepoint

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use remote::link::room::Moved;
use storage::{EmbeddedStore, Owed, StorageError};
use value::Digest;

use crate::broken::{Broken, Took};
use crate::sealer::Seen;

mod account;
mod carried;
mod devices;
mod drain;
mod held;
mod homes;
mod links;
mod placed;
mod report;
mod seating;

pub(crate) use self::account::Approval;
pub(crate) use self::seating::{Place, Seats};

/// docs/spec/sync/peers.yaml, Room
type Audience = (String, String);

/// docs/spec/sync/peers.yaml, Scope
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scope {
    Account { root: Digest },
    Audience { audience: Audience },
}

impl Scope {
    fn ordered(&self) -> remote::link::room::Scope {
        match self {
            Self::Account { root } => remote::link::room::Scope::Account { root: *root },
            Self::Audience { audience } => remote::link::room::Scope::Audience {
                audience: audience.1.clone(),
            },
        }
    }
}

/// docs/spec/sync/peers.yaml, Dialed
#[derive(Clone, Copy)]
pub enum Reach<'a> {
    Closed,
    Open(Option<&'a str>),
}

#[must_use]
#[derive(Default)]
pub(crate) struct Delta(Vec<(Scope, remote::link::room::Delta)>);

#[derive(Default)]
pub(crate) struct Rooms {
    held: held::Held,
    devices: devices::Devices,
    links: BTreeMap<u32, links::Link>,
    next: u32,
    signer: Option<seating::Signer>,
    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) audiences: Arc<BTreeMap<String, binding::AudienceDef>>,
    outbound: drain::Outbound,
    /// docs/spec/sync/peers.yaml, Homes
    unhanded: BTreeSet<Digest>,
    /// docs/spec/sync/peers.yaml, Dialed
    redial: bool,
    /// docs/spec/sync/peers.yaml, Dialed
    dials_owed: bool,
    /// docs/spec/sync/peers.yaml, Homes
    moved: bool,
    observation: report::Observation,
    convicts: report::Convicts,
    /// docs/spec/sync/peers.yaml, Keyrings
    told: Option<Seen>,
    /// docs/spec/sync/peers.yaml, Keyrings
    untold: BTreeSet<Digest>,
    /// docs/spec/sync/peers.yaml, Observed
    refusal: Option<devices::Refusal>,
    /// docs/spec/sync/peers.yaml, Carried
    custodied: Option<i64>,
    unanswered: drain::Unanswered,
    /// docs/spec/storage/end.md, Failed
    unshown: Moved,
    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/ids.yaml, Owner
    #[cfg(feature = "counters")]
    pub(crate) miswritten: Option<[u8; 32]>,
}

impl Rooms {
    pub(crate) fn publish(&mut self, landing: Delta) {
        for (scope, landing) in landing.0 {
            self.held.publish(&scope, landing);
        }
    }

    /// docs/spec/sync/peers.yaml, Lent; docs/spec/principles.yaml, Cost
    fn event<T>(
        &mut self,
        store: &storage::Step<'_>,
        only: Option<&BTreeSet<Scope>>,
        work: impl FnOnce(
            &storage::room::Event<'_, '_>,
            &mut [(Scope, remote::link::room::Draft<'_>)],
            Option<&seal::Seed>,
        ) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut streams: Vec<_> = match only {
            Some(only) => only
                .iter()
                .filter_map(|scope| Some((scope.clone(), self.held.get(scope)?.stream.reading())))
                .collect(),
            None => self
                .held
                .iter()
                .map(|(scope, room)| (scope.clone(), room.stream.reading()))
                .collect(),
        };
        let seed = self.signer.as_ref().map(seating::Signer::seed);
        let result = store
            .rooms()
            .event(|event| work(event, &mut streams, seed))?;
        let landing = streams
            .into_iter()
            .map(|(scope, reading)| (scope, reading.finish()))
            .collect();
        self.publish(Delta(landing));
        Ok(result)
    }

    /// docs/spec/sync/peers.yaml, Due
    pub(crate) fn drive(
        &mut self,
        store: &EmbeddedStore,
        covers: Option<&dyn storage::room::Covers>,
        broken: &mut Broken,
    ) {
        for scope in self.held.due() {
            let Some(room) = self.held.lend(&scope) else {
                continue;
            };
            let pending: Vec<_> = room.stream.pending().collect();
            for link in pending {
                let Some(owed) = room.stream.incoming(link) else {
                    continue;
                };
                match broken.step(store, owed, &mut &room.stream, |input, stream, _| {
                    stream.read_incoming(link, input, covers)
                }) {
                    Took::Landed(input, (moved, landing)) => {
                        room.stream.returned_incoming(link, Owed::Fresh(input));
                        room.stream.publish(landing);
                        self.unshown.join(moved);
                    }
                    Took::Owed(owed) | Took::Refused { owed, .. } => {
                        room.stream.returned_incoming(link, owed);
                        return;
                    }
                    Took::Answer(_) | Took::Broke => return,
                }
            }
            self.held.settle(&scope);
        }
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) fn framing(&self) -> bool {
        self.signer.is_some() && !self.held.is_empty()
    }
}
