//! docs/spec/sync/peers.yaml, Scope

use std::collections::BTreeMap;

use remote::link::room::{Era, Members, Rule, Tables};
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
        members: Members,
        device: &[u8; 32],
        (log, read): (Vec<(Digest, Era)>, bool),
        (tables, rule): (Tables, Rule),
    ) -> Self {
        let Some(me) = members.seat(&root, device) else {
            return Self::Awaited;
        };
        Self::Approved(Box::new(Seated {
            scope: Scope::Account(root),
            table: None,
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
