//! docs/spec/sync/peers.yaml, Observed; docs/spec/runtime/dispatch.yaml, Reported

use std::collections::{BTreeMap, BTreeSet};

use binding::{
    PeersLink, PeersPart, PeersPlace, PeersRemoval, PeersRoom, PeersRoute, PeersScope, PeersUser,
};
use remote::link::fingers::Route;
use remote::link::room::{Author, Room as Order};
use value::Hex;

use super::held::Room;
use super::links::{Channel, Link, Side};
use super::{Rooms, Scope};

/// docs/spec/runtime/dispatch.yaml, Reported; docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(super) struct Observation {
    seen: u64,
    left: BTreeSet<Scope>,
}

impl Observation {
    pub(super) fn leave(&mut self, scope: Scope) {
        self.left.insert(scope);
    }
}

/// docs/spec/sync/keys.yaml, Leave; docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(super) struct Convicts {
    seen: u64,
    rooms: BTreeMap<Scope, BTreeSet<[u8; 32]>>,
}

impl Convicts {
    pub(super) fn forget(&mut self, scope: &Scope) {
        self.rooms.remove(scope);
    }
}

impl Rooms {
    pub(crate) fn reported(&mut self) -> (Vec<PeersPart>, Vec<PeersScope>) {
        let (seen, rooms) = self.held.moved(self.observation.seen);
        let parts: Vec<(Scope, PeersPart)> = rooms
            .filter_map(|(scope, room)| {
                let part = part(&self.links, scope, room);
                (room.reported.as_ref() != Some(&part)).then(|| (scope.clone(), part))
            })
            .collect();
        self.observation.seen = seen;
        let mut moved = Vec::with_capacity(parts.len());
        for (scope, part) in parts {
            if let Some(room) = self.held.quiet(&scope) {
                moved.push(part.clone());
                room.reported = Some(part);
            }
        }
        let left = std::mem::take(&mut self.observation.left)
            .iter()
            .filter(|scope| {
                self.held
                    .get(scope)
                    .is_none_or(|room| room.reported.is_none())
            })
            .map(named)
            .collect();
        (moved, left)
    }

    /// docs/spec/runtime/kernel.yaml, Reported
    pub(crate) fn unobserved(&mut self) {
        self.observation = Observation::default();
        self.held.unreport();
    }

    /// docs/spec/sync/keys.yaml, Leave; docs/spec/sync/peers.yaml, Scope
    pub(crate) fn convicts(&mut self) -> BTreeSet<[u8; 32]> {
        let (seen, rooms) = self.held.moved(self.convicts.seen);
        for (scope, room) in rooms {
            let convicted = convicted(scope, room);
            if !convicted.is_empty() {
                self.convicts.rooms.insert(scope.clone(), convicted);
            } else if !self.convicts.rooms.is_empty() {
                self.convicts.rooms.remove(scope);
            }
        }
        self.convicts.seen = seen;
        self.convicts.rooms.values().flatten().copied().collect()
    }

    /// docs/spec/sync/peers.yaml, Observed
    pub(crate) fn refusal(&self) -> Option<&'static str> {
        self.refusal.map(super::devices::Refusal::code)
    }

    /// docs/spec/sync/peers.yaml, Scope, Observed
    pub(crate) fn accounted(&self) -> u32 {
        let links: BTreeSet<u32> = self
            .held
            .accounts()
            .flat_map(|(_, room)| room.carriers.values())
            .map(|carrier| carrier.link)
            .collect();
        u32::try_from(links.len()).unwrap_or(u32::MAX)
    }

    /// docs/spec/sync/peers.yaml, Observed
    pub(crate) fn devices(&self) -> Vec<([u8; 32], Option<String>, Option<PeersLink>)> {
        let mut linked: BTreeMap<&[u8; 32], (u32, &Link)> = BTreeMap::new();
        for (at, link) in &self.links {
            linked.entry(&link.key).or_insert((*at, link));
        }
        self.held
            .accounts()
            .flat_map(|(_, room)| room.members.keys())
            .map(|(key, _)| *key)
            .filter(|device| self.signer.as_ref().is_none_or(|own| own.me() != device))
            .map(|device| {
                let link = linked.get(&device).map(|&(at, link)| lived(at, link));
                (device, self.devices.home(&device).map(str::to_owned), link)
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed
    pub(crate) fn strangers(&self) -> Vec<PeersLink> {
        self.links
            .iter()
            .filter(|(_, link)| !self.seats(&link.key))
            .map(|(at, link)| lived(*at, link))
            .collect()
    }
}

fn lived(at: u32, link: &Link) -> PeersLink {
    let carries = link
        .channels
        .values()
        .any(|channel| matches!(channel, Channel::Carried { .. }));
    PeersLink {
        link: at,
        key: link.key.to_vec(),
        dialed: matches!(link.side, Side::Dialed(_)),
        state: if carries { "opened" } else { "linked" }.to_owned(),
    }
}

/// docs/spec/sync/peers.yaml, Observed
fn part(links: &BTreeMap<u32, Link>, scope: &Scope, room: &Room) -> PeersPart {
    let name = room.stream.name();
    let routes = room.stream.routes();
    let (reported, removals) = match scope {
        Scope::Audience { audience } => (
            Some(audience_part(links, &audience.1, room, &routes)),
            room.stream
                .removals()
                .into_iter()
                .map(|(account, holders)| PeersRemoval {
                    table: audience.0.clone(),
                    row: audience.1.clone(),
                    account,
                    holders,
                })
                .collect(),
        ),
        Scope::Account { .. } => (None, Vec::new()),
    };
    PeersPart {
        scope: named(scope),
        routes: routes
            .into_iter()
            .map(|(author, route)| PeersRoute {
                link: route.via,
                held: i64::from(route.held),
                heard: i64::from(route.heard),
                room: name.to_owned(),
                member: PeersPlace {
                    account: author.account,
                    device: author.device,
                },
            })
            .collect(),
        room: reported,
        removals,
    }
}

/// docs/spec/sync/peers.yaml, Observed
fn audience_part(
    links: &BTreeMap<u32, Link>,
    row: &str,
    room: &Room,
    routes: &[(Author, Route)],
) -> PeersRoom {
    let routes: BTreeMap<Author, &Route> = routes
        .iter()
        .map(|(author, route)| (*author, route))
        .collect();
    let seated: BTreeMap<(u32, &[u8; 32]), Author> = room
        .members
        .authors()
        .filter_map(|author| Some(((author.account, room.members.key(*author)?), *author)))
        .collect();
    let through = |handle: u32| {
        let link = links.get(&room.carriers.get(&handle)?.link)?;
        room.users.get(room.holder(&link.key)?)
    };
    let me = room.stream.me();
    let members = room
        .members
        .seats()
        .filter_map(|(root, account)| {
            let user = room.users.get(root)?;
            let mut devices = seated
                .range((account.place, &[0; 32])..=(account.place, &[u8::MAX; 32]))
                .map(|(_, author)| author)
                .filter(|author| Some(**author) != me)
                .peekable();
            devices.peek()?;
            let (mut held, mut heard) = (0_i64, 0_i64);
            let mut via: Option<&String> = None;
            for device in devices {
                let Some(route) = routes.get(device) else {
                    continue;
                };
                held = held.saturating_add(i64::from(route.held));
                heard = heard.saturating_add(i64::from(route.heard));
                if let Some(carrier) = route.via.and_then(through)
                    && (via.is_none() || carrier == user)
                {
                    via = Some(carrier);
                }
            }
            Some(PeersUser {
                user: user.clone(),
                held,
                heard,
                via: via.cloned(),
            })
        })
        .collect();
    PeersRoom {
        audience: row.to_owned(),
        members,
        deepest: room
            .stream
            .room(Order::deepest)
            .flatten()
            .and_then(|author| room.named(author)),
        convicted: room
            .stream
            .room(|order| order.convicted().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|author| room.named(author))
            .collect(),
    }
}

/// docs/spec/sync/peers.yaml, Observed
fn named(scope: &Scope) -> PeersScope {
    match scope {
        Scope::Account { root } => PeersScope {
            table: None,
            row: Hex::encode(root),
        },
        Scope::Audience { audience } => PeersScope {
            table: Some(audience.0.clone()),
            row: audience.1.clone(),
        },
    }
}

/// docs/spec/sync/keys.yaml, Leave; docs/spec/sync/peers.yaml, Scope
fn convicted(scope: &Scope, room: &Room) -> BTreeSet<[u8; 32]> {
    let account = matches!(scope, Scope::Account { .. });
    room.stream
        .room(|order| {
            let me = order.me();
            order
                .convicted()
                .filter(|author| (account || author.account == me.account) && *author != me)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
        .into_iter()
        .filter_map(|author| room.members.key(author).copied())
        .collect()
}
