//! docs/spec/sync/peers.yaml, Scope

use super::{BTreeMap, Device, Digest, Era, Member, Scope, Seated};
use remote::link::room::{Author, Rule, Tables};

/// docs/spec/sync/peers.yaml, Scope; docs/spec/sync/keys.yaml, Approved
pub(crate) enum Approval {
    #[cfg_attr(
        not(feature = "counters"),
        expect(dead_code, reason = "docs/spec/principles.yaml, Explicit")
    )]
    Awaited {
        root: Digest,
        length: usize,
    },
    Approved(Box<Seated>),
}

impl Approval {
    /// docs/spec/sync/peers.yaml, Scope, Room
    pub(crate) fn seat(
        root: Digest,
        devices: &[([u8; 32], u32)],
        device: &[u8; 32],
        (log, removed, read): (Vec<(Digest, Era)>, Vec<Digest>, bool),
        (tables, rule): (Tables, Rule),
    ) -> Self {
        let author = |place: u32| Author {
            account: place,
            device: 1,
        };
        let Some(me) = devices
            .iter()
            .find(|(key, _)| key == device)
            .map(|(_, place)| author(*place))
        else {
            return Self::Awaited {
                root,
                length: log.len().saturating_sub(1),
            };
        };
        let members = devices
            .iter()
            .map(|(key, place)| Member {
                root: *key,
                admitted: usize::try_from(*place)
                    .ok()
                    .and_then(|at| log.get(at))
                    .map_or([0; 32], |(digest, _)| *digest),
                devices: vec![Device {
                    key: *key,
                    author: author(*place),
                }],
            })
            .collect();
        Self::Approved(Box::new(Seated {
            scope: Scope::Account { root },
            root,
            me,
            members,
            users: BTreeMap::new(),
            withheld: Vec::new(),
            removed,
            log,
            before: Vec::new(),
            read,
            deleted: Vec::new(),
            tables,
            rule,
        }))
    }
}

impl super::Rooms {
    /// docs/spec/sync/peers.yaml, Carried: the account scope told whether the lane is `up`; down,
    /// the device's queued records handed in counter order to the device of its account that
    /// takes them, up to the first that travels only with its author; and the records its account's
    /// devices handed it, with the room frames each one's author signed, for its host to push.
    pub(crate) fn custody(
        &mut self,
        store: &storage::EmbeddedStore,
        up: bool,
    ) -> Result<Vec<remote::Carry>, storage::StorageError> {
        let Some(room) = self
            .held
            .iter_mut()
            .find(|(scope, _)| matches!(scope, Scope::Account { .. }))
            .map(|(_, room)| room)
        else {
            self.custodied = None;
            return Ok(Vec::new());
        };
        room.stream.lane(up);
        if room.stream.returned() || up {
            self.custodied = None;
        }
        if !up {
            let replica = remote::link::wire::Replica {
                id: store.replica().id()?,
                root: store.replica().root()?,
            };
            let envelope = store.remote().envelope();
            while let Some(queued) = envelope.whole(
                self.custodied
                    .as_ref()
                    .map(|(seq, mutation)| (*seq, mutation.as_str())),
            )? {
                let push = queued.push;
                if !push.held.is_empty()
                    || !push.files.is_empty()
                    || push.uploads > 0
                    || !room.stream.hand(replica, &push)
                {
                    break;
                }
                self.custodied = Some((push.commit_seq, push.mutation_id));
            }
        }
        let carrying = room.stream.carrying();
        let (_, after) = store.remote().envelope().span()?;
        Ok(carrying
            .into_iter()
            .map(|(replica, push)| {
                let frames = self.carried(&replica.id, push.counter);
                remote::Carry {
                    replica,
                    push,
                    frames,
                    after,
                }
            })
            .collect())
    }

    /// docs/spec/sync/peers.yaml, Carried: the frames of the record `counter` of the replica
    /// `replica` the rooms hold, as its push carries them.
    fn carried(&self, replica: &[u8; 16], counter: u64) -> Vec<storage::room::Pushed> {
        let principal = remote::link::room::Principal::replica(replica, counter);
        self.held
            .values()
            .filter_map(|held| {
                let (header, signature, arrivals) = held.stream.carried(principal)?;
                Some(storage::room::Pushed {
                    room: held.stream.name().to_owned(),
                    header,
                    signature,
                    claims: Vec::new(),
                    arrivals,
                })
            })
            .collect()
    }
}
