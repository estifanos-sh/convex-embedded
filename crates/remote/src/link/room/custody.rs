//! docs/spec/sync/peers.yaml, Carried: the account scope's custody. With its lane down an end
//! hands each own record its host would push to one linked device of its account that takes
//! them, the one it already hands to or else the least author; an end takes them only while its
//! own lane is up, and a record handed over a link that ends comes back.

use storage::push::Push;

use super::types::Message;
use super::{Out, Stream};
use crate::link::wire::Replica;

impl Stream {
    /// This end's lane to the deployment rose or fell, told to every link when it moved. Down, it
    /// takes no record and drops those handed it its host has not taken; up, it hands no more and
    /// its host pushes the rest itself.
    pub fn lane(&mut self, up: bool) {
        if self.lane == up {
            return;
        }
        self.lane = up;
        if up {
            self.handed.clear();
        } else {
            self.carrying.clear();
        }
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Lane { up }),
            });
        }
    }

    pub(super) fn laned(&mut self, link: u32, up: bool) {
        if let Some(far) = self.links.get_mut(&link) {
            far.lane = up;
        }
        if !up {
            self.unhand(link);
        }
    }

    /// A link to `author` opened: an older one to it, which may be half open, takes no more.
    pub(super) fn superseded(&mut self, author: super::Author) {
        let older: Vec<u32> = self
            .links
            .iter_mut()
            .filter(|(_, far)| far.author == author)
            .map(|(link, far)| {
                far.lane = false;
                *link
            })
            .collect();
        for link in older {
            self.unhand(link);
        }
    }

    pub(super) fn unhand(&mut self, link: u32) {
        let before = self.handed.len();
        self.handed.retain(|_, to| *to != link);
        self.unhanded |= self.handed.len() != before;
    }

    pub(super) fn handed(&mut self, replica: Replica, push: Push) {
        if self.lane
            && !self
                .carrying
                .iter()
                .any(|(held, kept)| *held == replica && kept.counter == push.counter)
        {
            self.carrying.push((replica, push));
        }
    }

    /// Hands the own record `push` to the link that takes this end's records, once; answers
    /// whether a link takes them.
    pub fn hand(&mut self, replica: Replica, push: &Push) -> bool {
        if self.lane {
            return false;
        }
        let taker = self
            .handed
            .values()
            .copied()
            .find(|link| self.links.get(link).is_some_and(|far| far.lane))
            .or_else(|| {
                self.links
                    .iter()
                    .filter(|(_, far)| far.lane)
                    .min_by_key(|(_, far)| far.author)
                    .map(|(link, _)| *link)
            });
        let Some(link) = taker else {
            return false;
        };
        if self.handed.insert(push.counter, link).is_none() {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Carried {
                    replica,
                    push: Box::new(push.clone()),
                }),
            });
        }
        true
    }

    /// Whether a record handed over a link came back since this was last asked.
    pub fn returned(&mut self) -> bool {
        std::mem::take(&mut self.unhanded)
    }

    /// The records links handed this end since its host last took them.
    pub fn carrying(&mut self) -> Vec<(Replica, Push)> {
        std::mem::take(&mut self.carrying)
    }
}
