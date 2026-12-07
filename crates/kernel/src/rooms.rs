//! The device's rooms (docs/spec/sync/peers.yaml, Room, Projected, Observed): one session for each
//! audience this device trusts whose verified log admits its account, its members and this device's
//! room author read from the logs its keys verified alone, never from a directory row. A record's
//! room frame is built and signed in the commit of its write, one for each room the record wrote
//! rows of, carrying nothing of another table or room; a frame crosses to a member only within the
//! lease of that member's last answer, as its header alone otherwise, and never to an account a
//! membership delete this device holds removed.

use std::collections::BTreeMap;

use binding::PeersRemoval;
use remote::link::room::{Author, Cells, Lease, Member, Stream};
use storage::push::Push;
use storage::room::Frame;
use value::{Digest, Domain, Hasher, Value, Writer};

use crate::sealer::Seated;

/// docs/spec/sync/peers.yaml, Projected: the leases the deployment's answers signed for each
/// member, by room and account. None is held until an answer carries one, so every body stays on
/// this device and a frame crosses as its signed header alone.
#[derive(Default)]
pub(crate) struct Leases {
    held: BTreeMap<Audience, Leased>,
}

/// An audience row: its table and hosted id.
type Audience = (String, String);

/// Each member account's lease in one room: the `(unit, cell)`s it names.
type Leased = BTreeMap<u32, Vec<(u32, u32)>>;

/// Whether a row, given its value where the record holds it, is the audience's.
pub(crate) type Ours<'a> = &'a dyn Fn(&Audience, &str, &str, Option<&Value>) -> bool;

struct Covered<'a> {
    cells: Option<&'a Leased>,
}

impl Lease for Covered<'_> {
    /// A body crosses where each of its writes is a cell the member's lease names.
    fn covers(&self, account: u32, frame: &Frame) -> bool {
        let Some(leased) = self.cells.and_then(|cells| cells.get(&account)) else {
            return false;
        };
        frame
            .writes
            .iter()
            .all(|write| leased.contains(&(write.unit, write.cell)))
    }
}

struct Room {
    root: Digest,
    me: Author,
    members: Vec<Member>,
    stream: Stream,
    cells: Cells,
}

#[derive(Default)]
pub(crate) struct Rooms {
    rooms: BTreeMap<(String, String), Room>,
    leases: Leases,
}

impl Rooms {
    /// The rooms the keys seat this device `key` in now: each opened, its members followed as the
    /// logs move them, a delete it holds withholding at once; a room it is no longer seated in
    /// closed. `secret` keys each room's witness order.
    pub(crate) fn stand(&mut self, seated: Vec<Seated>, key: &[u8; 32], secret: &[u8; 32]) {
        let mut kept = BTreeMap::new();
        for seat in seated {
            let room = match self.rooms.remove(&seat.audience) {
                Some(mut room) if room.root == seat.root => {
                    if room.members != seat.members || room.me != seat.me {
                        room.stream.seat(seat.me, &seat.members);
                        room.members = seat.members;
                        room.me = seat.me;
                    }
                    room
                }
                _ => {
                    let mut stream = Stream::new(seat.root, *key, seat.me, secret, &seat.members);
                    stream.dial();
                    Room {
                        root: seat.root,
                        me: seat.me,
                        members: seat.members,
                        stream,
                        cells: Cells::default(),
                    }
                }
            };
            let mut room = room;
            for account in seat.withheld {
                room.stream.withhold(account);
            }
            kept.insert(seat.audience, room);
        }
        self.rooms = kept;
    }

    /// docs/spec/sync/peers.yaml, Ranked: the commit of the record `push` wrote these rows; each
    /// room it wrote rows of frames its projection, signed in this commit. `ours` answers whether
    /// a row, given its value where the record holds it, is the room's.
    pub(crate) fn committed(&mut self, push: &Push, ours: Ours<'_>) {
        for (audience, room) in &mut self.rooms {
            let writes = room
                .cells
                .project(push, &|table, row, value| ours(audience, table, row, value));
            if writes.is_empty() {
                continue;
            }
            let mut hasher = Hasher::new(Domain::ROOM_BODY);
            hasher.fixed(&room.root).written(&mut |out| {
                out.str(&push.mutation_id);
                out.u64(push.counter);
                out.count(writes.len());
                for write in &writes {
                    out.raw(&write.unit.to_le_bytes());
                    out.raw(&write.cell.to_le_bytes());
                }
            });
            let body = hasher.finish();
            let id = room.root;
            let lease = Covered {
                cells: self.leases.held.get(audience),
            };
            room.stream.write(
                writes,
                body,
                &mut |header| {
                    let mut bytes = Writer::new();
                    header.encode(&mut bytes);
                    let mut hasher = Hasher::new(Domain::ROOM_FRAME);
                    hasher.fixed(&id).bytes(&bytes.finish());
                    hasher.finish()
                },
                &lease,
            );
        }
    }

    /// docs/spec/sync/peers.yaml, Observed: each membership removal pending at this device, with
    /// the count of the room's member devices whose frames show they hold it.
    pub(crate) fn removals(&self) -> Vec<PeersRemoval> {
        self.rooms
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
