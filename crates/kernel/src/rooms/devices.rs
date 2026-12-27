//! docs/spec/sync/peers.yaml, Dialed, Homes

use std::collections::{BTreeMap, BTreeSet};

use remote::link::room::Member;

use super::Scope;

/// docs/spec/sync/peers.yaml, Gated, Observed
#[derive(Clone, Copy)]
pub(super) enum Refusal {
    Identity,
    Limit,
}

impl Refusal {
    /// docs/spec/sync/peers.yaml, Observed
    pub(super) fn reported(refusal: &str) -> Self {
        if refusal == "limit" {
            Self::Limit
        } else {
            Self::Identity
        }
    }

    pub(super) const fn code(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::Limit => "limit",
        }
    }
}

/// docs/spec/sync/peers.yaml, Dialed
#[derive(Clone, Copy)]
enum Dial {
    Asked,
    Dialed {
        link: Answer,
    },
    Unasked {
        link: Answer,
    },
    /// docs/spec/sync/peers.yaml, Dialed
    Refused(Refusal),
}

#[derive(Clone, Copy)]
enum Answer {
    Awaited,
    Link(u32),
}

#[derive(Default)]
enum Home {
    #[default]
    Unlisted,
    Listed(Option<String>),
}

#[derive(Default)]
struct Peer {
    rooms: BTreeSet<Scope>,
    home: Home,
    dial: Option<Dial>,
}

impl Peer {
    fn idle(&self) -> bool {
        self.rooms.is_empty() && matches!((&self.home, self.dial), (Home::Unlisted, None))
    }

    fn unask(&mut self) {
        self.dial = match self.dial {
            Some(Dial::Dialed { link } | Dial::Unasked { link }) => Some(Dial::Unasked { link }),
            Some(Dial::Asked | Dial::Refused(_)) | None => None,
        };
    }
}

#[derive(Default)]
pub(super) struct Devices(BTreeMap<[u8; 32], Peer>);

impl Devices {
    fn prune(&mut self, key: &[u8; 32]) {
        if self.0.get(key).is_some_and(Peer::idle) {
            self.0.remove(key);
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn holding(&self, key: &[u8; 32]) -> Option<&BTreeSet<Scope>> {
        let rooms = &self.0.get(key)?.rooms;
        (!rooms.is_empty()).then_some(rooms)
    }

    pub(super) fn seated(&self) -> impl Iterator<Item = &[u8; 32]> {
        self.0
            .iter()
            .filter(|(_, peer)| !peer.rooms.is_empty())
            .map(|(key, _)| key)
    }

    pub(super) fn seat(&mut self, scope: &Scope, before: &[Member], after: &[Member]) -> bool {
        let keys = |members: &[Member]| -> BTreeSet<[u8; 32]> {
            members
                .iter()
                .flat_map(|member| member.devices.iter().map(|device| device.key))
                .collect()
        };
        let (before, after) = (keys(before), keys(after));
        let mut changed = false;
        for key in after.difference(&before) {
            let rooms = &mut self.0.entry(*key).or_default().rooms;
            changed |= rooms.is_empty();
            rooms.insert(scope.clone());
        }
        for key in before.difference(&after) {
            if let Some(peer) = self.0.get_mut(key)
                && peer.rooms.remove(scope)
                && peer.rooms.is_empty()
            {
                peer.home = Home::Unlisted;
                changed = true;
                self.prune(key);
            }
        }
        changed
    }

    pub(super) fn home(&self, key: &[u8; 32]) -> Option<&str> {
        match &self.0.get(key)?.home {
            Home::Listed(home) => home.as_deref(),
            Home::Unlisted => None,
        }
    }

    pub(super) fn house(&mut self, key: [u8; 32], home: Option<String>) -> bool {
        let peer = self.0.entry(key).or_default();
        let same = matches!(&peer.home, Home::Listed(held) if *held == home);
        peer.home = Home::Listed(home);
        !same
    }

    pub(super) fn rehouse(&mut self, homes: BTreeMap<[u8; 32], Option<String>>) -> bool {
        let listed = self.0.iter().filter_map(|(key, peer)| match &peer.home {
            Home::Listed(home) => Some((key, home)),
            Home::Unlisted => None,
        });
        if listed.eq(homes.iter()) {
            return false;
        }
        self.0.retain(|_, peer| {
            peer.home = Home::Unlisted;
            !peer.idle()
        });
        for (key, home) in homes {
            self.0.entry(key).or_default().home = Home::Listed(home);
        }
        true
    }

    pub(super) fn want(&mut self, key: [u8; 32]) {
        let peer = self.0.entry(key).or_default();
        peer.dial = Some(match peer.dial {
            None => Dial::Asked,
            Some(Dial::Unasked { link }) => Dial::Dialed { link },
            Some(dial @ (Dial::Asked | Dial::Dialed { .. } | Dial::Refused(_))) => dial,
        });
    }

    pub(super) fn asked(&self) -> Vec<[u8; 32]> {
        self.0
            .iter()
            .filter(|(_, peer)| matches!(peer.dial, Some(Dial::Asked)))
            .map(|(key, _)| *key)
            .collect()
    }

    pub(super) fn dialing(&mut self, key: &[u8; 32]) {
        if let Some(peer) = self.0.get_mut(key) {
            peer.dial = Some(Dial::Dialed {
                link: Answer::Awaited,
            });
        }
    }

    pub(super) fn dialed(&mut self, key: &[u8; 32], link: Option<u32>) {
        let Some(peer) = self.0.get_mut(key) else {
            return;
        };
        peer.dial = match (peer.dial, link) {
            (Some(Dial::Dialed { .. }), Some(link)) => Some(Dial::Dialed {
                link: Answer::Link(link),
            }),
            (Some(Dial::Unasked { .. }), Some(link)) => Some(Dial::Unasked {
                link: Answer::Link(link),
            }),
            (Some(Dial::Dialed { .. }), None) => Some(Dial::Asked),
            (Some(Dial::Unasked { .. }), None) => None,
            (dial @ (Some(Dial::Asked | Dial::Refused(_)) | None), _) => dial,
        };
        self.prune(key);
    }

    pub(super) fn undialed(&mut self, link: u32, ended: &str) -> bool {
        let found = self.0.iter_mut().find(|(_, peer)| {
            matches!(
                peer.dial,
                Some(Dial::Dialed { link: Answer::Link(at) } | Dial::Unasked { link: Answer::Link(at) })
                    if at == link
            )
        });
        let Some((&key, peer)) = found else {
            return false;
        };
        peer.dial = if ended == "identity" {
            Some(Dial::Refused(Refusal::Identity))
        } else if matches!(peer.dial, Some(Dial::Dialed { .. })) {
            Some(Dial::Asked)
        } else {
            None
        };
        self.prune(&key);
        true
    }

    pub(super) fn refuse(&mut self, key: [u8; 32], refusal: Refusal) {
        self.0.entry(key).or_default().dial = Some(Dial::Refused(refusal));
    }

    pub(super) fn linked(&mut self, key: &[u8; 32]) {
        if let Some(peer) = self.0.get_mut(key) {
            peer.dial = None;
            self.prune(key);
        }
    }

    pub(super) fn unask(&mut self, key: &[u8; 32]) {
        if let Some(peer) = self.0.get_mut(key) {
            peer.unask();
            self.prune(key);
        }
    }

    pub(super) fn unask_unseated(&mut self) {
        self.0.retain(|_, peer| {
            if peer.rooms.is_empty() {
                peer.unask();
            }
            !peer.idle()
        });
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear
    pub(super) fn unseat_all(&mut self) {
        self.0.retain(|_, peer| {
            peer.rooms.clear();
            peer.unask();
            !peer.idle()
        });
    }

    pub(super) fn restand(&mut self) -> bool {
        let mut dropped = false;
        self.0.retain(|_, peer| {
            if let Some(Dial::Refused(Refusal::Identity | Refusal::Limit)) = peer.dial {
                peer.dial = None;
                dropped = true;
            }
            !peer.idle()
        });
        dropped
    }

    /// docs/spec/sync/peers.yaml, Connection
    pub(super) fn closed(&mut self) {
        self.0.retain(|_, peer| {
            peer.dial = match peer.dial {
                Some(Dial::Dialed { .. }) => Some(Dial::Asked),
                Some(Dial::Unasked { .. }) => None,
                dial @ (Some(Dial::Asked | Dial::Refused(_)) | None) => dial,
            };
            !peer.idle()
        });
    }
}
