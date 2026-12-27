//! docs/spec/sync/peers.yaml, Carried

use std::collections::BTreeMap;

use storage::push::Push;

use super::draft::Draft;
use super::message::Message;
use super::{Author, Out, Stream};
use crate::link::wire::Replica;

/// docs/spec/sync/peers.yaml, Carried
pub(super) enum Custody {
    Up {
        carrying: Vec<(Replica, Push)>,
    },
    Down {
        handed: BTreeMap<([u8; 16], u64), u32>,
        returned: bool,
    },
}

impl Default for Custody {
    fn default() -> Self {
        Self::Down {
            handed: BTreeMap::new(),
            returned: false,
        }
    }
}

impl Custody {
    pub(super) const fn up(&self) -> bool {
        matches!(self, Self::Up { .. })
    }

    pub(super) fn unhand(&mut self, link: u32) {
        if let Self::Down { handed, returned } = self {
            let before = handed.len();
            handed.retain(|_, to| *to != link);
            *returned |= handed.len() != before;
        }
    }

    pub(super) fn brought(&mut self, replica: Replica, push: Push) {
        if let Self::Up { carrying } = self
            && !carrying
                .iter()
                .any(|(held, kept)| *held == replica && kept.counter == push.counter)
        {
            carrying.push((replica, push));
        }
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Carried
    pub fn lane(&mut self, up: bool) {
        if self.custody.up() == up {
            return;
        }
        self.custody = if up {
            Custody::Up {
                carrying: Vec::new(),
            }
        } else {
            Custody::default()
        };
        for link in self.links.keys() {
            self.out.push(Out::send(*link, Message::Lane { up }));
        }
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub fn hand(&mut self, replica: Replica, push: &Push) -> bool {
        let Custody::Down { handed, .. } = &mut self.custody else {
            return false;
        };
        let links = &self.links;
        let taker = handed
            .values()
            .copied()
            .find(|link| links.get(link).is_some_and(|peer| peer.lane))
            .or_else(|| {
                links
                    .iter()
                    .filter(|(_, peer)| peer.lane)
                    .min_by_key(|(_, peer)| peer.author)
                    .map(|(link, _)| *link)
            });
        let Some(link) = taker else {
            return false;
        };
        if handed.insert((replica.id, push.counter), link).is_none() {
            // docs/spec/storage/durability.md, Sent
            self.out.push(Out::Fence);
            self.out.push(Out::send(
                link,
                Message::Carried {
                    replica,
                    push: Box::new(push.clone()),
                },
            ));
        }
        true
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub fn returned(&mut self) -> bool {
        match &mut self.custody {
            Custody::Down { returned, .. } => std::mem::take(returned),
            Custody::Up { .. } => false,
        }
    }

    /// docs/spec/sync/peers.yaml, Carried
    #[must_use]
    pub fn carries(&self) -> &[(Replica, Push)] {
        match &self.custody {
            Custody::Up { carrying } => carrying,
            Custody::Down { .. } => &[],
        }
    }

    pub fn carrying(&mut self) -> Vec<(Replica, Push)> {
        match &mut self.custody {
            Custody::Up { carrying } => std::mem::take(carrying),
            Custody::Down { .. } => Vec::new(),
        }
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Carried
    pub(super) fn superseded(&mut self, author: Author) {
        let stream = self.stream;
        for (&link, peer) in &stream.links {
            if peer.author == author && self.connected(link) {
                self.laned(link, false);
            }
        }
    }
}
