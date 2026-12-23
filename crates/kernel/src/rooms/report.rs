//! docs/spec/runtime/dispatch.yaml, Reported

use super::{
    Author, BTreeMap, BTreeSet, Hex, PeersPart, PeersPlace, PeersRemoval, PeersRoom, PeersRoute,
    PeersScope, PeersUser, Room, Rooms, Route, Scope,
};

/// docs/spec/runtime/dispatch.yaml, Reported; docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(super) struct Reported {
    seen: u64,
    parts: BTreeMap<Scope, PeersPart>,
    /// docs/spec/sync/peers.yaml, Observed
    left: BTreeSet<Scope>,
}

/// docs/spec/sync/keys.yaml, Leave; docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(super) struct Convicts {
    seen: u64,
    rooms: BTreeMap<Scope, BTreeSet<[u8; 32]>>,
}

/// docs/spec/runtime/dispatch.yaml, Harness, Reported
#[cfg(feature = "counters")]
pub static REPORTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Rooms {
    /// docs/spec/runtime/dispatch.yaml, Reported
    pub(crate) fn reported(&mut self) -> (Vec<PeersPart>, Vec<PeersScope>) {
        let mut reported = std::mem::take(&mut self.reported);
        let mut moved = Vec::new();
        let (seen, rooms) = self.held.moved(reported.seen);
        for (scope, room) in rooms {
            #[cfg(feature = "counters")]
            REPORTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let part = self.part(scope, room);
            if reported.parts.get(scope) != Some(&part) {
                moved.push(part.clone());
                reported.parts.insert(scope.clone(), part);
            }
        }
        reported.seen = seen;
        let left = std::mem::take(&mut reported.left);
        let left = left
            .iter()
            .filter(|scope| !reported.parts.contains_key(scope));
        let left = left.map(named).collect();
        self.reported = reported;
        (moved, left)
    }

    /// docs/spec/runtime/kernel.yaml, Reported
    pub(crate) fn unobserved(&mut self) {
        self.reported = Reported::default();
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

    /// docs/spec/runtime/dispatch.yaml, Reported
    pub(super) fn unreport(&mut self, scope: &Scope) {
        self.convicts.rooms.remove(scope);
        if self.reported.parts.remove(scope).is_some() {
            self.reported.left.insert(scope.clone());
        }
    }

    /// docs/spec/sync/peers.yaml, Observed
    fn part(&self, scope: &Scope, room: &Room) -> PeersPart {
        let name = room.stream.name();
        let routes = room.stream.routes();
        let (reported, removals) = match scope {
            Scope::Audience { audience } => (
                Some(self.audience(&audience.1, room, &routes)),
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
    fn audience(&self, row: &str, room: &Room, routes: &[(Author, Route)]) -> PeersRoom {
        let routes: BTreeMap<Author, &Route> = routes
            .iter()
            .map(|(author, route)| (*author, route))
            .collect();
        let through = |handle: u32| {
            let carried = self.carried.get(&handle)?;
            let link = self.links.get(&carried.link)?;
            room.users.get(&room.holder(&link.key)?.root)
        };
        let me = room.stream.me();
        let members = room
            .members
            .iter()
            .filter_map(|member| {
                let user = room.users.get(&member.root)?;
                let mut devices = member
                    .devices
                    .iter()
                    .filter(|device| Some(device.author) != me)
                    .peekable();
                devices.peek()?;
                let (mut held, mut heard) = (0_i64, 0_i64);
                let mut via: Option<&String> = None;
                for device in devices {
                    let Some(route) = routes.get(&device.author) else {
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
                .room(super::Order::deepest)
                .flatten()
                .and_then(|author| room.device(author)),
            convicted: room
                .stream
                .room(|order| order.convicted().collect::<Vec<_>>())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|author| room.device(author))
                .collect(),
        }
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
        .filter_map(|author| room.member(author).map(|(_, device)| device.key))
        .collect()
}
