//! What the rooms report to the host: routes, rooms, convictions and removals.

use super::{
    Author, BTreeMap, BTreeSet, PeersPlace, PeersRemoval, PeersRoom, PeersRoute, PeersUser, Rooms,
    Route,
};

impl Rooms {
    /// docs/spec/sync/peers.yaml, Observed: each room author's route, `held`, `heard` and `via`,
    /// with its room, the audience row's id, and its member, the account and device places.
    pub(crate) fn routes(&self) -> Vec<PeersRoute> {
        self.held
            .iter()
            .flat_map(|((_, row), room)| {
                room.stream
                    .routes()
                    .into_iter()
                    .map(|(author, route)| PeersRoute {
                        author: 0,
                        link: route.via,
                        leaving: false,
                        held: i64::from(route.held),
                        heard: i64::from(route.heard),
                        room: Some(row.clone()),
                        member: Some(PeersPlace {
                            account: author.account,
                            device: author.device,
                        }),
                    })
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: each room's member accounts by the user its verified
    /// log roots, this device alone left out: the turns held and heard of its devices, summed, and
    /// the user whose device this end takes them from, the member itself where a device of its own
    /// carries one, none while no link does.
    pub(crate) fn rooms(&self) -> Vec<PeersRoom> {
        self.held
            .iter()
            .map(|((_, row), room)| {
                let routes: BTreeMap<Author, Route> = room.stream.routes().into_iter().collect();
                let through = |handle: u32| {
                    let carried = self.carried.get(&handle)?;
                    let (key, _) = self.links.get(&carried.link)?;
                    let member = room
                        .members
                        .iter()
                        .find(|member| member.devices.iter().any(|device| device.key == *key))?;
                    room.users.get(&member.root)
                };
                let members = room
                    .members
                    .iter()
                    .filter_map(|member| {
                        let user = room.users.get(&member.root)?;
                        let mut devices = member
                            .devices
                            .iter()
                            .filter(|device| device.author != room.me)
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
                        .room()
                        .deepest()
                        .and_then(|author| room.device(author)),
                    convicted: room
                        .stream
                        .room()
                        .convicted()
                        .filter_map(|author| room.device(author))
                        .collect(),
                }
            })
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Leave: the devices of this device's own account, other than
    /// itself, that a proof one of its rooms holds convicts, by key.
    pub(crate) fn convicted(&self) -> BTreeSet<[u8; 32]> {
        self.held
            .values()
            .flat_map(|room| {
                room.stream
                    .room()
                    .convicted()
                    .filter(|author| author.account == room.me.account && *author != room.me)
                    .filter_map(|author| {
                        room.members
                            .iter()
                            .flat_map(|member| member.devices.iter())
                            .find(|device| device.author == author)
                            .map(|device| device.key)
                    })
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: each membership removal pending at this device, with
    /// the count of the room's member devices whose frames show they hold it.
    pub(crate) fn removals(&self) -> Vec<PeersRemoval> {
        self.held
            .iter()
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
