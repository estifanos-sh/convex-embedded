//! docs/spec/sync/peers.yaml, Room, Projected, Fingers, Observed, Signed; docs/spec/sync/link.yaml, Framed

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use sequence::room::Header;
pub use sequence::room::{Author, Era, FrameId, Marks, Record, Reference, Scope};
pub use storage::room::{Named, Place, Projection, Proof, Room, Tables, Unit, Verdict};
use storage::{EmbeddedStore, StorageError};
use value::Value;

use self::custody::Custody;
use self::peer::Peer;
use self::verdicts::Rejection;
use super::Key;
use super::fingers::{Overlay, Route, Seat};
use super::wire::{Records, Tip};

mod changes;
mod custody;
mod deletes;
mod draft;
mod input;
mod keyrings;
mod landed;
mod lent;
mod members;
mod message;
mod peer;
mod project;
mod relay;
mod session;
mod types;
mod verdicts;

pub use self::draft::{Delta, Draft};
pub use self::input::Packet;
pub use self::landed::{landed, units};
pub use self::members::{Account, Members};
pub use self::message::{FRAME, KEYS, Message, TIPS, Told, body};
pub use self::project::{Claims, Framer, Ours, Ranker, Stood, concerned, frames};
pub use self::types::{Claim, Deletion, Motion, Principal, statement};
pub use storage::room::digest;

/// docs/spec/sync/peers.yaml, Projected
pub type Rule =
    std::rc::Rc<dyn Fn(&Resolve<'_>, &str, &str, Option<&Value>) -> Result<bool, StorageError>>;

/// docs/spec/storage/ids.md, Decoded
pub type Resolve<'r> = dyn Fn(&str, value::RowId<'_>) -> Result<Option<String>, StorageError> + 'r;

/// docs/spec/sync/peers.yaml, Carried
pub type Carried = (Vec<u8>, [u8; 64]);

/// docs/spec/sync/peers.yaml, Scope
pub const NAMED: usize = 64;

/// docs/spec/sync/peers.yaml, Scope
#[must_use]
pub fn named(scope: &Scope) -> String {
    match scope {
        Scope::Account(root) => value::Hex::encode(root),
        Scope::Audience(audience) => audience.clone(),
    }
}

/// docs/spec/sync/link.yaml, Driven
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Send {
        link: u32,
        message: Box<Message>,
    },
    /// docs/spec/storage/durability.md, Marker
    Fence,
    /// docs/spec/sync/peers.yaml, Fingers, Dialed
    Dial {
        key: Key,
    },
    /// docs/spec/sync/peers.yaml, Gated
    Refuse {
        link: u32,
    },
    /// docs/spec/sync/peers.yaml, Signed, Bounded
    Fault {
        link: u32,
    },
    /// docs/spec/storage/end.md, Failed
    Undecoded {
        link: u32,
    },
}

impl Out {
    // docs/spec/errors/codes.yaml, PeerRefused
    #[must_use]
    pub const fn refusal(&self) -> Option<&'static str> {
        match self {
            Self::Refuse { .. } | Self::Fault { .. } => Some("identity"),
            Self::Undecoded { .. } => Some("contract"),
            Self::Send { .. } | Self::Fence | Self::Dial { .. } => None,
        }
    }

    fn send(link: u32, message: Message) -> Self {
        Self::Send {
            link,
            message: Box::new(message),
        }
    }
}

/// docs/spec/sync/peers.yaml, Committed
#[derive(Clone, Debug, Default, PartialEq)]
#[must_use]
pub struct Moved {
    pub rows: Vec<(String, String)>,
    pub placed: Vec<storage::PlacedHeld>,
    pub left: Vec<storage::LeftHeld>,
    pub followed: Vec<String>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub paired: Vec<String>,
    pub changed: storage::Changed,
}

impl Moved {
    /// docs/spec/sync/peers.yaml, Committed
    pub fn join(&mut self, other: Self) {
        self.rows.extend(other.rows);
        self.placed.extend(other.placed);
        self.left.extend(other.left);
        self.followed.extend(other.followed);
        self.paired.extend(other.paired);
        self.changed.append(other.changed);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
            && self.placed.is_empty()
            && self.left.is_empty()
            && self.followed.is_empty()
            && self.paired.is_empty()
    }
}

/// docs/spec/sync/peers.yaml, Room
pub struct Stream {
    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    store: Arc<EmbeddedStore>,
    order: u64,
    /// docs/spec/sync/peers.yaml, Scope
    name: Arc<str>,
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    ring: Key,
    key: Key,
    seed: Option<seal::Seed>,
    /// docs/spec/sync/peers.yaml, Checked
    tables: Tables,
    /// docs/spec/sync/peers.yaml, Projected
    rule: Rule,
    members: Members,
    /// docs/spec/sync/peers.yaml, Room
    withheld: BTreeSet<u32>,
    /// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Learned
    places: BTreeMap<Key, u32>,
    overlay: Overlay,
    links: BTreeMap<u32, Peer>,
    /// docs/spec/sync/peers.yaml, Observed
    routes: BTreeMap<u64, Route>,
    /// docs/spec/sync/peers.yaml, Kept
    told: BTreeMap<FrameId, Rejection>,
    custody: Custody,
    /// docs/spec/sync/peers.yaml, Room
    tips: Vec<Tip>,
    asked: Vec<Told>,
    brought: Vec<(u32, Records)>,
    out: Vec<Out>,
}

fn seats(members: &Members) -> Vec<Seat> {
    members
        .seats()
        .map(|(root, account)| {
            let mut devices: Vec<Key> = members.devices(account.place).copied().collect();
            devices.sort_unstable();
            Seat {
                root: *root,
                admitted: account.admitted,
                devices,
            }
        })
        .collect()
}

fn seated_places(members: &Members) -> impl Iterator<Item = (Key, u32)> + '_ {
    members
        .seats()
        .filter_map(|(root, _)| Some((*root, members.seated(root)?)))
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn new(
        (store, scope): (Arc<EmbeddedStore>, Scope),
        ring: Key,
        key: Key,
        me: Author,
        secret: &Key,
        members: &Members,
        (tables, rule): (Tables, Rule),
    ) -> Self {
        let name = Arc::from(named(&scope));
        let order = store.rooms().seat(Room::new(me, scope));
        Self {
            store,
            order,
            name,
            ring,
            key,
            seed: seal::Seed::take(secret.to_vec()),
            tables,
            rule,
            members: members.clone(),
            withheld: BTreeSet::new(),
            places: seated_places(members).collect(),
            overlay: Overlay::new(ring, &seats(members)),
            links: BTreeMap::new(),
            routes: BTreeMap::new(),
            told: BTreeMap::new(),
            custody: Custody::default(),
            tips: Vec::new(),
            asked: Vec::new(),
            brought: Vec::new(),
            out: Vec::new(),
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub fn seat(
        &mut self,
        me: Author,
        members: &Members,
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<Moved, StorageError> {
        let withheld: BTreeSet<u32> = self
            .withheld
            .iter()
            .copied()
            .filter(|place| members.devices(*place).next().is_some())
            .collect();
        let mut draft = Draft::new(self, members, &withheld);
        draft.covers = covers;
        let moved = self.store.rooms().event(|event| {
            Ok(draft
                .lend_in(event, |draft, order| {
                    if order.room.me() != me {
                        let floor = order.facts.floor();
                        order.room.restore(me, floor);
                    }
                    draft.depart(order);
                    draft.retire_all(order);
                })?
                .1)
        })?;
        let delta = draft.finish();
        self.publish(delta);
        self.members = members.clone();
        self.withheld = withheld;
        self.places.extend(seated_places(members));
        self.overlay.seat(&seats(members));
        let seated: BTreeSet<Author> = self.members.authors().copied().collect();
        let out = &mut self.out;
        self.links.retain(|link, peer| {
            let stays = seated.contains(&peer.author);
            if !stays {
                out.push(Out::Refuse { link: *link });
            }
            stays
        });
        Ok(moved)
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// docs/spec/sync/peers.yaml, Projected
    #[must_use]
    pub fn merges(&self, table: &str) -> bool {
        self.tables.contains_key(table)
    }

    /// docs/spec/sync/peers.yaml, Projected
    #[must_use]
    pub fn rule(&self) -> Rule {
        std::rc::Rc::clone(&self.rule)
    }

    #[must_use]
    pub fn fencing(&self) -> bool {
        self.out.iter().any(|out| matches!(out, Out::Fence))
    }

    /// docs/spec/sync/peers.yaml, Due
    #[must_use]
    pub fn owes(&self) -> bool {
        !self.out.is_empty()
            || !self.asked.is_empty()
            || !self.brought.is_empty()
            || self.pending().next().is_some()
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub fn effects(&mut self) -> std::vec::Drain<'_, Out> {
        self.out.drain(..)
    }
}

impl Drop for Stream {
    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    fn drop(&mut self) {
        self.store.rooms().close(self.order);
    }
}
