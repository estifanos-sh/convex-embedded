//! What the rooms report to the host: routes, rooms, convictions and removals, built again only
//! once an input moved the rooms since the last build.

use super::{
    Author, BTreeMap, BTreeSet, PeersPlace, PeersRemoval, PeersRoom, PeersRoute, PeersUser, Rooms,
    Route, Scope,
};

/// docs/spec/sync/peers.yaml, Observed: the rooms' part of the `peers` report and the devices of
/// this account their proofs convict, as the last input that moved the rooms left them.
#[derive(Default)]
pub(crate) struct Reported {
    pub(crate) routes: Vec<PeersRoute>,
    pub(crate) rooms: Vec<PeersRoom>,
    pub(crate) removals: Vec<PeersRemoval>,
    pub(crate) convicted: BTreeSet<[u8; 32]>,
}

/// For the bench alone: how many times the rooms' report was built.
#[cfg(feature = "counters")]
pub static REPORTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Rooms {
    /// The report as the rooms stand, built again where an input moved them since the last build.
    pub(crate) fn reported(&mut self) -> &Reported {
        if self.reported.is_none() {
            #[cfg(feature = "counters")]
            REPORTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.reported = Some(Reported {
                routes: self.routes(),
                rooms: self.rooms(),
                removals: self.removals(),
                convicted: self.convicted(),
            });
        }
        self.reported.get_or_insert_default()
    }

    /// docs/spec/sync/peers.yaml, Observed: each room author's route, `held`, `heard` and `via`,
    /// with its room, the audience row's id, and its member, the account and device places.
    fn routes(&self) -> Vec<PeersRoute> {
        self.held
            .values()
            .flat_map(|room| {
                room.stream
                    .routes()
                    .into_iter()
                    .map(|(author, route)| PeersRoute {
                        author: 0,
                        link: route.via,
                        leaving: false,
                        held: i64::from(route.held),
                        heard: i64::from(route.heard),
                        room: Some(room.stream.name().to_owned()),
                        member: Some(PeersPlace {
                            account: author.account,
                            device: author.device,
                        }),
                    })
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: each audience room's member accounts by the user its
    /// verified log roots, this device alone left out: the turns held and heard of its devices,
    /// summed, and the user whose device this end takes them from, the member itself where a device
    /// of its own carries one, none while no link does.
    fn rooms(&self) -> Vec<PeersRoom> {
        self.held
            .iter()
            .filter_map(|(scope, room)| match scope {
                Scope::Audience { audience: (_, row) } => Some((row, room)),
                Scope::Account { .. } => None,
            })
            .map(|(row, room)| {
                let routes: BTreeMap<Author, Route> = room.stream.routes().into_iter().collect();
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
                    audience: row.clone(),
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
            })
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Leave; docs/spec/sync/peers.yaml, Scope: the devices of this
    /// device's own account, other than itself, that a proof one of its rooms holds convicts.
    fn convicted(&self) -> BTreeSet<[u8; 32]> {
        self.held
            .iter()
            .flat_map(|(scope, room)| {
                let account = matches!(scope, Scope::Account { .. });
                room.stream
                    .room(|order| {
                        let me = order.me();
                        order
                            .convicted()
                            .filter(|author| {
                                (account || author.account == me.account) && *author != me
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|author| room.member(author).map(|(_, device)| device.key))
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: each membership removal pending at this device, with
    /// the count of the room's member devices whose frames show they hold it.
    fn removals(&self) -> Vec<PeersRemoval> {
        self.held
            .iter()
            .filter_map(|(scope, room)| match scope {
                Scope::Audience { audience } => Some((audience, room)),
                Scope::Account { .. } => None,
            })
            .flat_map(|((table, row), room)| {
                room.stream
                    .removals()
                    .into_iter()
                    .map(|(account, holders)| PeersRemoval {
                        table: table.clone(),
                        row: row.clone(),
                        account,
                        holders,
                    })
            })
            .collect()
    }
}
