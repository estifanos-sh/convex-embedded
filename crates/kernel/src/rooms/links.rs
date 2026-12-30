//! docs/spec/sync/peers.yaml, Room, Seated, Dialed, Bounded

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use binding::CoreEffect;
use value::{Fault, Reader, Refusal as Unread, Writer};

use super::devices::Refusal;
use super::drain::Outbound;
use super::held::Held;
use super::{Rooms, Scope};
use crate::outbox::Outbox;

pub(super) struct Link {
    pub(super) key: [u8; 32],
    pub(super) dialed: bool,
    /// docs/spec/sync/peers.yaml, Seated
    root: Option<[u8; 32]>,
    /// docs/spec/sync/peers.yaml, Room
    holds: u32,
    pub(super) sessions: BTreeMap<Scope, Hold>,
    inbound: Inbound,
}

/// docs/spec/sync/peers.yaml, Room
pub(super) struct Hold {
    number: u32,
    pub(super) session: Session,
}

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Copy)]
pub(super) enum Session {
    Asked,
    Told { far: u32 },
    Joined { far: u32, handle: u32 },
}

/// docs/spec/sync/peers.yaml, Bounded
enum Inbound {
    Head(Vec<u8>),
    Body {
        to: Option<(Scope, u32)>,
        left: usize,
    },
}

/// docs/spec/sync/peers.yaml, Room
pub(super) enum Record {
    /// docs/spec/sync/peers.yaml, Seated
    Am {
        root: [u8; 32],
    },
    Hi {
        scope: Scope,
        hold: u32,
        answers: Option<u32>,
    },
    Said {
        scope: Scope,
        length: usize,
    },
}

/// docs/spec/sync/peers.yaml, Bounded
const HEAD: usize = remote::link::room::NAMED + 14;

impl Record {
    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn transmit(&self, link: u32, said: &[u8]) -> CoreEffect {
        let mut out = Writer::new();
        match self {
            Self::Hi {
                scope,
                hold,
                answers,
            } => {
                out.u64(0);
                scope.encode(&mut out);
                out.u32(*hold);
                out.option(answers.as_ref(), &mut |out, answers| out.u32(*answers));
            }
            Self::Said { scope, length } => {
                out.u64(1);
                scope.encode(&mut out);
                out.count(*length);
            }
            Self::Am { root } => {
                out.u64(2);
                out.raw(root);
            }
        }
        out.raw(said);
        CoreEffect::Transmit {
            link,
            bytes: out.finish(),
        }
    }

    /// docs/spec/sync/peers.yaml, Seated
    fn read(input: &mut Reader<'_>, unnamed: bool) -> Result<Self, Unread> {
        Ok(match input.tag(2 + u64::from(unnamed))? {
            0 => Self::Hi {
                scope: Scope::read(input)?,
                hold: input.u32()?,
                answers: input.option(&mut Reader::u32)?,
            },
            1 => Self::Said {
                scope: Scope::read(input)?,
                length: usize::try_from(input.u64()?).unwrap_or(usize::MAX),
            },
            _ => Self::Am {
                root: input.array()?,
            },
        })
    }
}

impl Session {
    const fn far(self) -> Option<u32> {
        match self {
            Self::Asked => None,
            Self::Told { far } | Self::Joined { far, .. } => Some(far),
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    fn end(self, held: &mut Held, scope: &Scope) {
        if let Self::Joined { handle, .. } = self
            && let Some(room) = held.lend(scope)
        {
            room.carriers.remove(&handle);
            room.stream.unlinked(handle);
        }
    }
}

impl Link {
    /// docs/spec/sync/peers.yaml, Room
    fn hold(&mut self, link: u32, scope: &Scope, outbound: &mut Outbound) {
        let Entry::Vacant(vacant) = self.sessions.entry(scope.clone()) else {
            return;
        };
        self.holds = self.holds.wrapping_add(1);
        vacant.insert(Hold {
            number: self.holds,
            session: Session::Asked,
        });
        let hi = Record::Hi {
            scope: scope.clone(),
            hold: self.holds,
            answers: None,
        };
        outbound.push(hi.transmit(link, &[]));
    }

    /// docs/spec/sync/peers.yaml, Room
    fn leave(&mut self, scope: &Scope, held: &mut Held) {
        if let Some(hold) = self.sessions.remove(scope) {
            hold.session.end(held, scope);
        }
    }

    /// docs/spec/sync/peers.yaml, Seated
    fn judge(&mut self, link: u32, scope: &Scope, held: &mut Held, outbound: &mut Outbound) {
        let room = held.get(scope).zip(self.root);
        if room
            .and_then(|(room, root)| room.far(&root, &self.key))
            .is_some()
        {
            self.hold(link, scope, outbound);
        } else {
            self.leave(scope, held);
        }
    }
}

impl Rooms {
    /// docs/spec/sync/peers.yaml, Room
    pub(crate) fn seats(&self, key: &[u8; 32]) -> bool {
        self.devices.holding(key).is_some()
    }

    fn unlink(&mut self, link: u32, refusal: Option<Refusal>) {
        self.outbound.push(CoreEffect::Unlink {
            link,
            refusal: refusal.map(|refusal| refusal.code().to_owned()),
        });
    }

    /// docs/spec/sync/peers.yaml, Dialed, Room
    pub(crate) fn linked(&mut self, link: u32, key: [u8; 32], dialed: bool) {
        let (Some(_), Some((_, account))) =
            (self.devices.holding(&key), self.held.accounts().next())
        else {
            self.unlink(link, Some(Refusal::Identity));
            return;
        };
        // docs/spec/sync/peers.yaml, Seated
        let am = Record::Am { root: account.root };
        self.outbound.push(am.transmit(link, &[]));
        let at = Link {
            key,
            dialed,
            root: None,
            holds: 0,
            sessions: BTreeMap::new(),
            inbound: Inbound::Head(Vec::new()),
        };
        self.links.insert(link, at);
        self.devices.linked(&key);
    }

    /// docs/spec/sync/peers.yaml, Room, Bounded
    pub(crate) fn received(&mut self, link: u32, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let Some(at) = self.links.get_mut(&link) else {
                return;
            };
            match &mut at.inbound {
                Inbound::Body { to, left } => {
                    let (body, rest) = bytes.split_at(bytes.len().min(*left));
                    if let Some((scope, handle)) = to
                        && let Some(room) = self.held.lend(scope)
                    {
                        room.stream.append(*handle, body);
                    }
                    *left -= body.len();
                    if *left == 0 {
                        at.inbound = Inbound::Head(Vec::new());
                    }
                    bytes = rest;
                }
                Inbound::Head(arrived) => {
                    let had = arrived.len();
                    arrived.extend_from_slice(&bytes[..bytes.len().min(HEAD - had)]);
                    let mut reader = Reader::new(arrived);
                    match Record::read(&mut reader, at.root.is_none()) {
                        Ok(record) => {
                            bytes = &bytes[reader.at() - had..];
                            arrived.clear();
                            self.take(link, record);
                        }
                        Err(refusal)
                            if refusal.fault == Fault::Truncated && arrived.len() < HEAD =>
                        {
                            return;
                        }
                        Err(_) => {
                            self.unlink(link, Some(Refusal::Limit));
                            return;
                        }
                    }
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    fn take(&mut self, link: u32, record: Record) {
        let Some(at) = self.links.get_mut(&link) else {
            return;
        };
        match record {
            // docs/spec/sync/peers.yaml, Seated
            Record::Am { root } => {
                at.root = Some(root);
                for scope in self.devices.holding(&at.key).into_iter().flatten() {
                    at.judge(link, scope, &mut self.held, &mut self.outbound);
                }
            }
            Record::Said { scope, length } => {
                let to = match at.sessions.get(&scope).map(|hold| hold.session) {
                    Some(Session::Joined { handle, .. }) => Some((scope, handle)),
                    Some(Session::Asked | Session::Told { .. }) | None => None,
                };
                at.inbound = Inbound::Body { to, left: length };
            }
            Record::Hi {
                scope,
                hold: far,
                answers,
            } => {
                let Some(hold) = at.sessions.get_mut(&scope) else {
                    return;
                };
                if hold.session.far() != Some(far) {
                    hold.session.end(&mut self.held, &scope);
                    hold.session = Session::Told { far };
                    let hi = Record::Hi {
                        scope: scope.clone(),
                        hold: hold.number,
                        answers: Some(far),
                    };
                    self.outbound.push(hi.transmit(link, &[]));
                }
                if answers == Some(hold.number)
                    && matches!(hold.session, Session::Told { .. })
                    && let Some(room) = self.held.lend(&scope)
                    && let Some(author) = at.root.and_then(|root| room.far(&root, &at.key))
                {
                    let handle = self.next;
                    self.next = self.next.wrapping_add(1);
                    if matches!(scope, Scope::Account(_)) {
                        self.refusal = None;
                    }
                    room.stream.join(handle, author);
                    room.carriers.insert(handle, link);
                    hold.session = Session::Joined { far, handle };
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn seated(&mut self, scope: &Scope) {
        for (&link, at) in &mut self.links {
            at.judge(link, scope, &mut self.held, &mut self.outbound);
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn unlink_unseated(&mut self) {
        for (&link, at) in &self.links {
            if !self.seats(&at.key) {
                self.outbound.push(CoreEffect::Unlink {
                    link,
                    refusal: Some(Refusal::Identity.code().to_owned()),
                });
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn part(&mut self, scope: &Scope) {
        for at in self.links.values_mut() {
            at.leave(scope, &mut self.held);
        }
    }

    pub(super) fn cut(&mut self) {
        for (at, link) in &mut self.links {
            if !link.sessions.is_empty() {
                self.outbound.push(CoreEffect::Unlink {
                    link: *at,
                    refusal: None,
                });
            }
            link.sessions.clear();
        }
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) fn unlinked(&mut self, link: u32, ended: &str) {
        let Some(at) = self.links.remove(&link) else {
            self.redial |= self.devices.undialed(link, ended);
            return;
        };
        if ended == "identity" {
            self.devices.refuse(at.key, Refusal::Identity);
        }
        self.redial = true;
        for (scope, hold) in at.sessions {
            hold.session.end(&mut self.held, &scope);
        }
    }

    /// docs/spec/sync/peers.yaml, Connection
    pub(crate) fn closed(&mut self) {
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.unlinked(link, "closed");
        }
        self.devices.closed();
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) fn dialed(&mut self, key: &[u8; 32], link: Option<u32>) {
        self.devices.dialed(key, link);
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) const fn reach(&mut self) {
        self.redial = true;
    }

    /// docs/spec/sync/peers.yaml, Homes, Dialed
    pub(super) fn dial(
        &mut self,
        store: &storage::Step<'_>,
        relay: Option<&str>,
        outbox: &mut Outbox,
    ) -> Result<(), storage::StorageError> {
        for link in self.links.values() {
            self.devices.unask(&link.key);
        }
        for key in self.devices.asked() {
            let addresses = store.rooms().addresses(&key)?;
            let relayed = relay.is_some() && self.devices.home(&key) == relay;
            if addresses.is_empty() && !relayed {
                continue;
            }
            self.devices.dialing(&key);
            outbox.effect(&CoreEffect::Dial {
                key: key.to_vec(),
                addresses: storage::Addresses::encode(&addresses),
                relay: relayed,
            });
        }
        Ok(())
    }
}
