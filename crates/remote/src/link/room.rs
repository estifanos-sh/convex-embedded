//! One room's stream at this end (docs/spec/sync/peers.yaml, Room, Projected, Fingers, Observed):
//! the room order (`storage::room`) its frames place in, the links to the room's members, which a
//! member's key alone opens, and what crosses each of them. A frame this end wrote or took crosses
//! a link only to a member account no membership delete this end holds removed (Room), the delete
//! streamed before the first frame carrying it; its body only within the far member's lease, else
//! its signed header alone (Projected). Each link takes an author's frames from the one link it
//! chose as the author's upstream and hears the author's heads from every other, so a withholder
//! is passed on evidence (Fingers), and the witness steps through the room's accounts on this end's
//! own session events. The machine keeps no timer: every move is an input's (Principle 3).

use std::collections::{BTreeMap, BTreeSet};

pub use sequence::room::Author;
use sequence::room::Header;
use storage::push::{Image, Push};
use storage::room::{Effect, Frame, Room, Taken, Write};
use value::Value;

use super::fingers::{Head, Heads, Overlay, Route, Routes, Seat, Witness};
use super::tree::Key;

/// docs/spec/sync/peers.yaml, Projected: the deployment's last answer to a member, as the lease it
/// signed: whether every write of `frame`'s body is an edit the member's query would show as that
/// answer with the body applied.
pub trait Lease {
    fn covers(&self, account: u32, frame: &Frame) -> bool;
}

/// A room member device as the verified logs name it: its key and its room author.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub key: Key,
    pub author: Author,
}

/// A room member account as the verified logs name it: its root, the digest of the audience-log
/// entry that admitted it, and its devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub root: Key,
    pub admitted: Key,
    pub devices: Vec<Device>,
}

/// What a room stream carries, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// The turn past the greatest this end holds of each author.
    Hello { vector: Vec<(Author, u32)> },
    /// A membership delete this end holds, by its digest, and the account it removes.
    Delete { digest: [u8; 32], account: u32 },
    /// A frame's signed header, with its writes where the far end's lease covers them.
    Frame {
        header: Header,
        writes: Option<Vec<Write>>,
    },
    /// Turns of authors the far end does not take from this end.
    Heads { heads: Vec<Head> },
    /// The far end took the last `Heads`.
    Acked,
    /// Stream `author`'s frames from `from` on: this link is now the author's upstream.
    Take { author: Author, from: u32 },
}

/// What the stream asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    Send {
        link: u32,
        message: Message,
    },
    /// docs/spec/storage/durability.md, Marker: the store syncs its room frames before the bytes
    /// queued after this leave.
    Fence,
    /// Dial this member device: a finger, or the witness's step.
    Dial {
        key: Key,
    },
    /// The link's key is no member's: closed `identity`.
    Refuse {
        link: u32,
    },
}

/// What the stream counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub bodies: u64,
    pub headers: u64,
    /// Frames this end would have sent to an account a delete or `Remove` it holds removed.
    pub withheld: u64,
    pub heads: u64,
    pub taken: u64,
    /// Frames the room refused or convicted.
    pub refused: u64,
}

struct Far {
    author: Author,
    takes: BTreeSet<Author>,
}

/// docs/spec/sync/peers.yaml, Room: one room's stream.
pub struct Stream {
    room: Room,
    me: Author,
    id: Key,
    key: Key,
    secret: Key,
    members: BTreeMap<Key, Author>,
    accounts: BTreeMap<u32, Vec<Key>>,
    roots: BTreeMap<Key, u32>,
    /// The account the witness's step in flight dialed.
    stepping: Option<u32>,
    overlay: Overlay,
    witness: Witness,
    links: BTreeMap<u32, Far>,
    routes: Routes,
    heads: Heads,
    /// The membership deletes this end holds that no ordered `Remove` has yet replaced.
    deletes: BTreeMap<[u8; 32], u32>,
    /// The accounts a delete this end holds or an ordered `Remove` removed.
    withheld: BTreeSet<u32>,
    /// docs/spec/sync/peers.yaml, Observed: the member devices whose frames show each delete held.
    carriers: BTreeMap<[u8; 32], BTreeSet<Author>>,
    out: Vec<Out>,
    pub counts: Counts,
}

fn packed(author: Author) -> u64 {
    (u64::from(author.account) << 32) | u64::from(author.device)
}

fn unpacked(author: u64) -> Author {
    Author {
        account: u32::try_from(author >> 32).unwrap_or(u32::MAX),
        device: u32::try_from(author & u64::from(u32::MAX)).unwrap_or(u32::MAX),
    }
}

impl Stream {
    /// The stream of the room `room` at the device `key`, whose author the verified logs make
    /// `me`, among `members`; `secret` keys the witness's order.
    #[must_use]
    pub fn new(room: Key, key: Key, me: Author, secret: &Key, members: &[Member]) -> Self {
        let mut stream = Self {
            room: Room::new(me),
            me,
            id: room,
            key,
            secret: *secret,
            members: BTreeMap::new(),
            accounts: BTreeMap::new(),
            roots: BTreeMap::new(),
            stepping: None,
            overlay: Overlay::new(room, &[]),
            witness: Witness::new(secret, &[]),
            links: BTreeMap::new(),
            routes: Routes::default(),
            heads: Heads::default(),
            deletes: BTreeMap::new(),
            withheld: BTreeSet::new(),
            carriers: BTreeMap::new(),
            out: Vec::new(),
            counts: Counts::default(),
        };
        stream.seat(me, members);
        stream
    }

    /// The verified logs name `members` now, and this device `me` among them: the ring, the
    /// fingers and the witness's order follow them, a link to a device they no longer name refused,
    /// and the room order kept. A device the logs seat as a new author, as a re-add makes it, writes
    /// from turn 0 under it, its first frame naming its last as `prev` (docs/spec/sync/peers.yaml,
    /// Ranked).
    pub fn seat(&mut self, me: Author, members: &[Member]) {
        if self.me != me {
            self.me = me;
            self.room.restore(me);
        }
        let seats: Vec<Seat> = members
            .iter()
            .map(|member| Seat {
                root: member.root,
                admitted: member.admitted,
                devices: member.devices.iter().map(|device| device.key).collect(),
            })
            .collect();
        let roots: Vec<Key> = members.iter().map(|member| member.root).collect();
        self.members.clear();
        self.accounts.clear();
        self.roots.clear();
        for member in members {
            for device in &member.devices {
                self.members.insert(device.key, device.author);
                self.roots.insert(member.root, device.author.account);
                self.accounts
                    .entry(device.author.account)
                    .or_default()
                    .push(device.key);
            }
        }
        self.overlay = Overlay::new(self.id, &seats);
        self.witness = Witness::new(&self.secret, &roots);
        self.stepping = None;
        let seated: BTreeSet<Author> = self.members.values().copied().collect();
        let gone: Vec<u32> = self
            .links
            .iter()
            .filter(|(_, far)| !seated.contains(&far.author))
            .map(|(link, _)| *link)
            .collect();
        for link in gone {
            self.links.remove(&link);
            self.heads.closed(link);
            self.out.push(Out::Refuse { link });
        }
    }

    pub fn effects(&mut self) -> std::vec::Drain<'_, Out> {
        self.out.drain(..)
    }

    #[must_use]
    pub const fn room(&self) -> &Room {
        &self.room
    }

    pub const fn order(&mut self) -> &mut Room {
        &mut self.room
    }

    /// docs/spec/sync/peers.yaml, Fingers: the finger links this end holds no link to, dialed.
    pub fn dial(&mut self) {
        let linked: BTreeSet<Author> = self.links.values().map(|far| far.author).collect();
        for key in self.overlay.links(&self.key) {
            if self
                .members
                .get(&key)
                .is_some_and(|author| !linked.contains(author))
            {
                self.out.push(Out::Dial { key });
            }
        }
    }

    /// One of this end's own session events: the witness's next account, dialed where no link
    /// reaches it, its step ended at once where one does.
    pub fn event(&mut self) {
        let Some(root) = self.witness.event() else {
            return;
        };
        let Some(account) = self
            .roots
            .get(&root)
            .copied()
            .filter(|account| *account != self.me.account)
        else {
            self.witness.ended();
            return;
        };
        if self.links.values().any(|far| far.author.account == account) {
            self.witness.ended();
            return;
        }
        match self.accounts.get(&account).and_then(|keys| keys.first()) {
            Some(key) => {
                self.stepping = Some(account);
                self.out.push(Out::Dial { key: *key });
            }
            None => self.witness.ended(),
        }
    }

    /// A link to `key` opened: a member's, which hears this end's vector; any other key's refused.
    pub fn linked(&mut self, link: u32, key: &Key) {
        let Some(author) = self.members.get(key).copied() else {
            self.out.push(Out::Refuse { link });
            return;
        };
        self.links.insert(
            link,
            Far {
                author,
                takes: BTreeSet::new(),
            },
        );
        self.ended(author.account);
        for (digest, account) in &self.deletes {
            self.out.push(Out::Send {
                link,
                message: Message::Delete {
                    digest: *digest,
                    account: *account,
                },
            });
        }
        self.out.push(Out::Send {
            link,
            message: Message::Hello {
                vector: self.room.vector(),
            },
        });
    }

    /// The link ended: a witness step over it ends with it.
    pub fn unlinked(&mut self, link: u32) {
        if let Some(far) = self.links.remove(&link) {
            self.ended(far.author.account);
        }
        self.heads.closed(link);
    }

    fn ended(&mut self, account: u32) {
        if self.stepping == Some(account) {
            self.stepping = None;
            self.witness.ended();
        }
    }

    /// docs/spec/sync/peers.yaml, Room: this end holds the membership delete `digest` of
    /// `account`, which withholds every frame from that account at once.
    pub fn delete(&mut self, digest: [u8; 32], account: u32) {
        if self.deletes.insert(digest, account).is_some() {
            return;
        }
        self.withheld.insert(account);
        self.silence(account);
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.out.push(Out::Send {
                link,
                message: Message::Delete { digest, account },
            });
        }
    }

    /// The heads queued for `account`'s links are dropped: the next acknowledgement would send them
    /// to an account every frame is withheld from.
    fn silence(&mut self, account: u32) {
        for (link, far) in &self.links {
            if far.author.account == account {
                self.heads.closed(*link);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Room: this end holds a membership delete of `account` whose
    /// digest no frame brought it: every frame is withheld from that account at once.
    pub fn withhold(&mut self, account: u32) {
        if self.withheld.insert(account) {
            self.silence(account);
        }
    }

    /// docs/spec/sync/peers.yaml, Room: the audience log ordered the `Remove` of `account`.
    pub fn removed(&mut self, account: u32) {
        self.room.remove(account);
        self.withheld.insert(account);
        self.deletes.retain(|_, removed| *removed != account);
        self.silence(account);
    }

    /// This end's own write, built in the commit of its write, carrying every delete it holds
    /// unordered, then sent behind its burst's fence to every link that takes its author.
    pub fn write(
        &mut self,
        writes: Vec<Write>,
        body: [u8; 32],
        sign: &mut dyn FnMut(&Header) -> [u8; 32],
        lease: &dyn Lease,
    ) -> Frame {
        let deletes: Vec<[u8; 32]> = self.deletes.keys().copied().collect();
        let frame = self.room.write(writes, body, deletes, sign);
        self.carry(&frame.header);
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.cross(link, &frame, lease);
        }
        frame
    }

    fn carry(&mut self, header: &Header) {
        for digest in &header.deletes {
            if self.deletes.contains_key(digest) {
                self.carriers
                    .entry(*digest)
                    .or_default()
                    .insert(header.author);
            }
        }
    }

    /// `frame` to `link`'s far end: nothing to an account this end withholds from, else the body
    /// within the far end's lease and the header alone outside it; an own frame first behind the
    /// fence of its burst.
    fn cross(&mut self, link: u32, frame: &Frame, lease: &dyn Lease) {
        let Some(far) = self.links.get(&link) else {
            return;
        };
        if self.withheld.contains(&far.author.account) {
            self.counts.withheld += 1;
            return;
        }
        let account = far.author.account;
        if self.room.send(frame.header.author, frame.header.turn) {
            self.out.push(Out::Fence);
        }
        let writes = if lease.covers(account, frame) {
            self.counts.bodies += 1;
            Some(frame.writes.clone())
        } else {
            self.counts.headers += 1;
            None
        };
        self.out.push(Out::Send {
            link,
            message: Message::Frame {
                header: frame.header.clone(),
                writes,
            },
        });
    }

    /// A frame another end sent or relayed, over `link` or from the deployment's lane: placed,
    /// then streamed to the links that take its author and headed to the others.
    pub fn take(&mut self, link: Option<u32>, frame: &Frame, lease: &dyn Lease) -> Taken {
        self.counts.taken += 1;
        let taken = self.room.take(frame);
        let header = &frame.header;
        match taken {
            Taken::Placed | Taken::Waits => {}
            Taken::Held => return taken,
            Taken::Split | Taken::Convicted => {
                self.counts.refused += 1;
                return taken;
            }
        }
        self.carry(header);
        if !self.room.relays(header) {
            return taken;
        }
        let author = packed(header.author);
        if let Some(link) = link
            && self
                .routes
                .route(author)
                .is_none_or(|route| route.via.is_none())
        {
            self.routes.chose(author, Some(link));
        }
        self.routes.placed(author, header.turn);
        let others: Vec<u32> = self
            .links
            .keys()
            .copied()
            .filter(|other| Some(*other) != link)
            .collect();
        for other in others {
            let Some(far) = self.links.get(&other) else {
                continue;
            };
            if self.withheld.contains(&far.author.account) {
                self.counts.withheld += 1;
                continue;
            }
            if far.takes.contains(&header.author) {
                self.cross(other, frame, lease);
            } else if let Some(heads) = self.heads.durable(
                other,
                Head {
                    author,
                    turn: header.turn,
                },
            ) {
                self.counts.heads += 1;
                self.out.push(Out::Send {
                    link: other,
                    message: Message::Heads { heads },
                });
            }
        }
        taken
    }

    /// A message over `link`.
    pub fn received(&mut self, link: u32, message: Message, lease: &dyn Lease) {
        if !self.links.contains_key(&link) {
            return;
        }
        match message {
            Message::Hello { vector } => {
                let held: BTreeMap<Author, u32> = vector.into_iter().collect();
                for frame in self.room.lacks(&held) {
                    self.cross(link, &frame, lease);
                }
            }
            Message::Delete { digest, account } => self.delete(digest, account),
            Message::Frame { header, writes } => match writes {
                Some(writes) => {
                    self.take(Some(link), &Frame { header, writes }, lease);
                }
                None => self.counts.headers += 1,
            },
            Message::Heads { heads } => {
                for head in heads {
                    if let Some(moved) = self.routes.heard(link, head) {
                        self.out.push(Out::Send {
                            link: moved.link,
                            message: Message::Take {
                                author: unpacked(moved.author),
                                from: moved.from.saturating_add(1),
                            },
                        });
                    }
                }
                self.out.push(Out::Send {
                    link,
                    message: Message::Acked,
                });
            }
            Message::Acked => {
                if let Some(heads) = self.heads.acked(link) {
                    self.out.push(Out::Send {
                        link,
                        message: Message::Heads { heads },
                    });
                }
            }
            Message::Take { author, from } => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.takes.insert(author);
                }
                for frame in self.room.chain(author, from) {
                    self.cross(link, &frame, lease);
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Observed: each author's route.
    #[must_use]
    pub fn routes(&self) -> Vec<(Author, Route)> {
        self.members
            .values()
            .filter_map(|author| Some((*author, self.routes.route(packed(*author))?)))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: each delete held, its account and the member devices
    /// whose frames show they hold it.
    #[must_use]
    pub fn removals(&self) -> Vec<(u32, u32)> {
        self.deletes
            .iter()
            .map(|(digest, account)| {
                let holders = self.carriers.get(digest).map_or_default(BTreeSet::len);
                (*account, u32::try_from(holders).unwrap_or(u32::MAX))
            })
            .collect()
    }
}

/// docs/spec/sync/peers.yaml, Projected: the cells of one room's rows, each a fold unit's: a row's
/// plain fields one unit, each collaborative field its own.
#[derive(Default)]
pub struct Cells {
    units: BTreeMap<(String, String, Option<String>), u32>,
    cells: BTreeMap<(String, String, String), (u32, u32)>,
}

impl Cells {
    fn cell(&mut self, table: &str, row: &str, field: &str, own: bool) -> (u32, u32) {
        let key = (table.to_owned(), row.to_owned(), field.to_owned());
        if let Some(held) = self.cells.get(&key) {
            return *held;
        }
        let unit = (
            table.to_owned(),
            row.to_owned(),
            own.then(|| field.to_owned()),
        );
        let next = u32::try_from(self.units.len()).unwrap_or(u32::MAX);
        let unit = *self.units.entry(unit).or_insert(next);
        let cell = u32::try_from(self.cells.len()).unwrap_or(u32::MAX);
        self.cells.insert(key, (unit, cell));
        (unit, cell)
    }

    /// A record's room frame writes: its writes to rows `ours` answers are this room's, given the
    /// row's value where the record holds it, and nothing of another table or room. A row's plain
    /// fields reset their cells, a deleted row its row cell, and a collaborative field's rows its
    /// field's cell.
    pub fn project(
        &mut self,
        push: &Push,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Write> {
        let mut writes = Vec::new();
        let mut rows: BTreeSet<(&str, &str)> = BTreeSet::new();
        for image in &push.after_images {
            match image {
                Image::Value {
                    table,
                    row_id,
                    value,
                    collaborative,
                    ..
                } if ours(table, row_id, Some(value)) => {
                    rows.insert((table, row_id));
                    let Value::Object(object) = value else {
                        continue;
                    };
                    for (field, _) in object.iter() {
                        if field.starts_with('_') || collaborative.iter().any(|held| held == field)
                        {
                            continue;
                        }
                        writes.push(self.reset(table, row_id, field, false));
                    }
                }
                Image::Deleted { table, row_id } if ours(table, row_id, None) => {
                    writes.push(self.reset(table, row_id, "", false));
                }
                Image::Value { .. } | Image::Deleted { .. } => {}
            }
        }
        let fielded = push
            .fields
            .iter()
            .map(|field| (&field.table, &field.row_id, &field.field))
            .chain(
                push.held
                    .iter()
                    .map(|held| (&held.table, &held.row_id, &held.field)),
            );
        for (table, row, field) in fielded {
            if rows.contains(&(table.as_str(), row.as_str())) || ours(table, row, None) {
                writes.push(self.reset(table, row, field, true));
            }
        }
        writes
    }

    fn reset(&mut self, table: &str, row: &str, field: &str, own: bool) -> Write {
        let (unit, cell) = self.cell(table, row, field, own);
        Write {
            unit,
            cell,
            effect: Effect::Reset,
        }
    }
}
