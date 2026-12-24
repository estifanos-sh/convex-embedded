//! docs/spec/sync/peers.yaml, Scope

use std::ops::Bound;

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
        (devices, vacated): (&[([u8; 32], u32)], &[u32]),
        device: &[u8; 32],
        (log, read): (Vec<(Digest, Era)>, bool),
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
                // docs/spec/sync/peers.yaml, Room
                removed: vacated
                    .iter()
                    .filter(|_| key == device)
                    .map(|place| author(*place))
                    .collect(),
            })
            .collect();
        Self::Approved(Box::new(Seated {
            scope: Scope::Account { root },
            root,
            me,
            members,
            users: BTreeMap::new(),
            withheld: Vec::new(),
            removed: Vec::new(),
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
    /// docs/spec/sync/peers.yaml, Carried
    pub(crate) fn custody(
        &mut self,
        store: &storage::Step<'_>,
        up: bool,
    ) -> Result<Vec<remote::Carry>, storage::StorageError> {
        let Some(scope) = self
            .held
            .keys()
            .find(|scope| matches!(scope, Scope::Account { .. }))
            .cloned()
        else {
            self.custodied = None;
            return Ok(Vec::new());
        };
        let Some(room) = self.held.lend(&scope) else {
            return Ok(Vec::new());
        };
        room.stream.lane(up);
        if room.stream.returned() || up {
            self.custodied = None;
        }
        if !up {
            let (current, origin) = (store.replica().own()?, store.replica().root()?);
            // docs/spec/sync/reclaim.yaml, Fresh, Owners
            let retired = store.replica().retired()?;
            let envelope = store.remote().envelope();
            let barrier = store.barrier().read();
            while let Some(queued) =
                envelope.whole(self.custodied.map_or(Bound::Unbounded, Bound::Excluded))?
            {
                let push = queued.push;
                // docs/spec/runtime/kernel.yaml, Barred
                if barrier.is_some_and(|barrier| push.commit_seq > barrier) {
                    break;
                }
                let writer = retired
                    .iter()
                    .find(|(_, through)| push.commit_seq <= *through)
                    .map_or(current, |(replica, _)| *replica);
                let replica = remote::link::wire::Replica {
                    id: writer.id,
                    root: origin,
                    key: writer.key,
                };
                // docs/spec/files/upload.yaml, Order
                if !push.held.is_empty()
                    || !queued.sealed.is_empty()
                    || !push.files.is_empty()
                    || push.uploads > 0
                    || store.upload().waits(
                        &push.args,
                        &push.files,
                        push.revision_checkpoints
                            .iter()
                            .filter_map(|checkpoint| checkpoint.revision.as_ref()),
                    )?
                    // docs/spec/sync/keys.yaml, Withheld
                    || !remote::unfiled(store, &storage::handles(&push.args, &[], &[]))?.is_empty()
                    || !room.stream.hand(replica, &push)
                {
                    break;
                }
                self.custodied = Some(push.commit_seq);
            }
        }
        if room.stream.carries().is_empty() {
            return Ok(Vec::new());
        }
        let scope = scope.clone();
        let (_, after) = store.remote().envelope().span()?;
        let Some(room) = self.held.get(&scope) else {
            return Ok(Vec::new());
        };
        let frames = room
            .stream
            .carries()
            .iter()
            .map(|(replica, push)| self.carried(&replica.writer(), push.counter))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(room) = self.held.lend(&scope) else {
            return Ok(Vec::new());
        };
        Ok(room
            .stream
            .carrying()
            .into_iter()
            .zip(frames)
            .map(|((replica, push), frames)| remote::Carry {
                replica,
                push,
                frames,
                after,
            })
            .collect())
    }

    /// docs/spec/sync/peers.yaml, Carried
    fn carried(
        &self,
        replica: &storage::Replica,
        counter: u64,
    ) -> Result<Vec<storage::room::Pushed>, storage::StorageError> {
        let principal = remote::link::room::Principal::replica(replica, counter);
        self.held
            .values()
            .filter_map(|held| {
                let carried = held.stream.carried(principal).transpose()?;
                Some(carried.map(|(header, signature)| storage::room::Pushed {
                    room: held.stream.name().to_owned(),
                    header,
                    signature,
                    claims: Vec::new(),
                }))
            })
            .collect()
    }
}
