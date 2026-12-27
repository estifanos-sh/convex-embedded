//! docs/spec/sync/peers.yaml, Scope

use std::collections::BTreeMap;

use remote::link::room::{Author, Device, Era, Member, Rule, Tables};
use value::Digest;

use super::Scope;
use crate::sealer::Seated;

/// docs/spec/sync/keys.yaml, Approved
pub(crate) enum Approval {
    Awaited,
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
            return Self::Awaited;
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
