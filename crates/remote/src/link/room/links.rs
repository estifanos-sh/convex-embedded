//! docs/spec/sync/peers.yaml, Link, Gated

use storage::room::{Order, Room};

use super::reading::{Draft, Effect};
use super::types::Message;
use super::wired::Told;
use super::{
    Author, BTreeMap, BTreeSet, Far, Greeted, Key, Moved, Out, Owed, Packet, Records, Route,
    Stream, Tip,
};

impl Stream {
    /// docs/spec/sync/peers.yaml, Fingers
    pub fn dial(&mut self) {
        let linked: BTreeSet<Author> = self.links.values().map(|far| far.author).collect();
        let convicted: BTreeSet<Author> = self
            .room(|room| room.convicted().collect())
            .unwrap_or_default();
        for key in self.overlay.links(&self.key) {
            if self
                .members
                .author(&key)
                .is_some_and(|author| !linked.contains(&author) && !convicted.contains(&author))
            {
                self.out.push(Out::Dial { key });
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn event(&mut self) {
        let Some(root) = self.witness.event() else {
            return;
        };
        let me = self.me();
        let Some(account) = self
            .members
            .seated(&root)
            .filter(|account| me.is_some_and(|me| *account != me.account))
        else {
            self.witness.ended(&root);
            return;
        };
        if self.links.values().any(|far| far.author.account == account) {
            self.witness.ended(&root);
            return;
        }
        let key = self.members.devices(account).next().copied();
        match key {
            Some(key) => self.out.push(Out::Dial { key }),
            None => self.witness.ended(&root),
        }
    }

    /// docs/spec/sync/peers.yaml, Link, Gated
    pub fn linked(&mut self, link: u32, key: &Key) -> Result<Moved, storage::StorageError> {
        self.join(link, key);
        self.bytes(link, &[])
    }

    pub fn join(&mut self, link: u32, key: &Key) {
        let Some(author) = self.members.author(key) else {
            self.out.push(Out::Refuse { link });
            return;
        };
        self.links.insert(
            link,
            Far {
                author,
                greeted: Greeted::Unopened,
                takes: BTreeSet::new(),
                vector: BTreeMap::new(),
                proved: BTreeMap::new(),
                ahead: BTreeSet::new(),
                inbound: Owed::Fresh(Packet::default()),
                lane: false,
            },
        );
    }
}

impl Draft<'_> {
    pub(super) fn linking(&mut self, order: &Order<'_, '_>, link: u32) {
        let Some(author) = self
            .links
            .get(&link)
            .map(|far| far.author)
            .filter(|author| !order.room.convicts(*author))
        else {
            self.out.push(Out::Refuse { link });
            self.unlinked(link);
            return;
        };
        self.out.edit(Effect::Superseded(author));
        self.greeting(link, Greeted::Awaited);
        self.out.edit(Effect::Ended(author.account));
        if self.withholds(order.room, author.account) {
            self.counts.withheld += 1;
            return;
        }
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Hello {
                vector: order
                    .room
                    .vector()
                    .into_iter()
                    .map(|(author, turn)| {
                        let chain = order.room.chained(author, turn).unwrap_or_default();
                        (author, turn, chain)
                    })
                    .collect(),
                log: (order.room.successions(), order.room.length()),
                first: order.room.first(),
            }),
        });
        for deletion in self.deletions(order.room) {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Delete { deletion }),
            });
        }
        let me = order.room.me();
        let shown: Vec<(Author, u32)> = order
            .room
            .shown()
            .filter(|(author, _)| *author != me)
            .collect();
        for page in shown.chunks(value::Limits::ARRAY_ITEMS) {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Undecided {
                    records: page.to_vec(),
                }),
            });
        }
        self.tell_in(order.room, link, false);
        if self.lane {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Lane { up: true }),
            });
        }
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub fn keyrings(&mut self, tips: &[Tip]) -> Result<Moved, storage::StorageError> {
        let tips: Vec<Tip> = tips
            .iter()
            .filter(|tip| tip.root == self.ring)
            .copied()
            .collect();
        if tips == self.tips {
            return Ok(Moved::default());
        }
        let (links, moved) = self.lend(|stream, order| {
            stream
                .links
                .keys()
                .copied()
                .filter(|link| stream.reaches(order.room, *link))
                .collect::<Vec<_>>()
        })?;
        self.tips = tips;
        if !self.tips.is_empty() {
            for link in links {
                self.counts.tips += 1;
                let tips = self.tips_to(link);
                self.out.push(Out::Send {
                    link,
                    message: Box::new(Message::Tips { tips, reply: false }),
                });
            }
        }
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub fn tell(&mut self, link: u32, reply: bool) -> Result<Moved, storage::StorageError> {
        Ok(self
            .lend(|stream, order| stream.tell_in(order.room, link, reply))?
            .1)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Keyrings
    fn tell_in(&mut self, room: &Room, link: u32, reply: bool) {
        if (self.tips.is_empty() && !reply) || !self.reaches(room, link) {
            return;
        }
        self.send_tips(link, reply);
    }

    fn send_tips(&mut self, link: u32, reply: bool) {
        self.counts.tips += 1;
        let tips = self.tips_to(link);
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Tips { tips, reply }),
        });
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Room
    fn tips_to(&self, link: u32) -> Vec<Tip> {
        let own = self.own(link);
        self.tips
            .iter()
            .map(|tip| Tip {
                wrapless: tip.wrapless && own,
                ..*tip
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    fn own(&self, link: u32) -> bool {
        let own = self.members.author(&self.key).map(|author| author.account);
        self.links
            .get(&link)
            .is_some_and(|far| Some(far.author.account) == own)
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub fn keys(&mut self, link: u32, records: Vec<Records>) -> Result<(), storage::StorageError> {
        let own = self.own(link);
        let records: Vec<Records> = records
            .into_iter()
            .filter(|records| records.root == self.ring)
            .map(|records| Records {
                wrap: records.wrap.filter(|_| own),
                ..records
            })
            .filter(|records| {
                !records.entries.is_empty()
                    || records.wrap.is_some()
                    || !records.senders.is_empty()
                    || !records.ranges.is_empty()
            })
            .collect();
        if records.is_empty()
            || !self
                .lend(|stream, order| stream.reaches(order.room, link))?
                .0
        {
            return Ok(());
        }
        self.counts.keys += records.len() as u64;
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Keys { records }),
        });
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Held
    pub fn asked(&mut self) -> (Vec<Told>, Vec<(u32, Records)>) {
        (
            std::mem::take(&mut self.asked),
            std::mem::take(&mut self.brought),
        )
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn told(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        tips: Vec<Tip>,
        reply: bool,
    ) {
        let own = self.own(link);
        let tips: Vec<Tip> = tips
            .into_iter()
            .filter(|tip| tip.root == self.ring)
            .map(|tip| Tip {
                wrapless: tip.wrapless && own,
                ..tip
            })
            .collect();
        if let Some(length) = tips.iter().map(|tip| tip.length).max()
            && let Some(Greeted::Held { log, first }) = self.greeted(link)
        {
            let length = u32::try_from(length).unwrap_or(u32::MAX);
            self.greeting(
                link,
                Greeted::Held {
                    log: log.max((log.0, length)),
                    first,
                },
            );
            self.release(order, link);
        }
        if !tips.is_empty() {
            self.out.edit(Effect::Asked((link, tips, reply)));
        }
    }

    /// docs/spec/sync/peers.yaml, Room, Fingers
    pub(super) fn release(&mut self, order: &mut Order<'_, '_>, link: u32) {
        let Some(Greeted::Held {
            log: (successions, length),
            ..
        }) = self.greeted(link)
        else {
            return;
        };
        let reached = self.reached(
            link,
            (successions, length.saturating_add(1), Author::default(), 0),
        );
        for key @ (_, _, author, turn) in reached {
            self.ahead(link, key, false);
            if let Some(frame) = order.room.frame(author, turn) {
                self.cross(order, link, &frame);
            }
        }
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub(super) fn brought(&mut self, link: u32, records: Vec<Records>) {
        let (ring, own) = (self.ring, self.own(link));
        self.brought.extend(
            records
                .into_iter()
                .filter(|records| records.root == ring)
                .map(|records| {
                    (
                        link,
                        Records {
                            wrap: records.wrap.filter(|_| own),
                            ..records
                        },
                    )
                }),
        );
    }
}

impl Draft<'_> {
    pub(super) fn reaches(&self, room: &Room, link: u32) -> bool {
        self.connected(link)
            && self
                .links
                .get(&link)
                .is_some_and(|far| !self.withholds(room, far.author.account))
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Fingers
    pub fn unlinked(&mut self, link: u32) {
        if let Some(far) = self.links.remove(&link) {
            self.ended(far.author.account);
        }
        self.unhand(link);
        self.heads.closed(link);
    }

    pub(super) fn ended(&mut self, account: u32) {
        if let Some(root) = self.witness.stepped()
            && self.members.seated(&root) == Some(account)
        {
            self.witness.ended(&root);
        }
    }

    /// docs/spec/sync/peers.yaml, Observed
    #[must_use]
    pub fn routes(&self) -> Vec<(Author, Route)> {
        self.members
            .authors()
            .filter_map(|author| Some((*author, self.routes.route(author.packed())?)))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed
    #[must_use]
    pub fn removals(&self) -> Vec<(u32, u32)> {
        self.room(|room| {
            let carried: Vec<[u8; 32]> = room
                .vector()
                .into_iter()
                .filter_map(|(author, past)| room.header(author, past.saturating_sub(1)))
                .flat_map(|(header, _)| header.deletes.iter().copied())
                .collect();
            room.deletes()
                .map(|(digest, account, _)| {
                    let holders = carried.iter().filter(|held| *held == digest).count();
                    (account, u32::try_from(holders).unwrap_or(u32::MAX))
                })
                .collect()
        })
        .unwrap_or_default()
    }
}
