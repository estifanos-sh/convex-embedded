//! docs/spec/sync/peers.yaml, Scope

use super::{BTreeMap, Device, Digest, Era, Member, Scope, Seated};
use remote::link::room::{Author, Rule, Tables};

/// docs/spec/sync/peers.yaml, Scope; docs/spec/sync/keys.yaml, Approved
pub(crate) enum Approval {
    Awaited { root: Digest, length: usize },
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
