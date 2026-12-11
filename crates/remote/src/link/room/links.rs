//! The stream's links: dialing, keyring tips, and the events that open and end a link.

use storage::room::{Order, Room};

use super::types::Message;
use super::wired::Told;
use super::{
    Author, BTreeMap, BTreeSet, Far, Greeted, Inbound, Key, Moved, Out, Records, Route, Stream,
    Tip, packed,
};

impl Stream {
    /// docs/spec/sync/peers.yaml, Fingers: the finger links this end holds no link to, dialed.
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

    /// One of this end's own session events: the witness's next account, dialed where no link
    /// reaches it, its step ended at once where one does.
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

    /// A link to `key` opened: a member's, which hears this end's vector; any other key's refused.
    pub fn linked(&mut self, link: u32, key: &Key) -> Moved {
        self.lend(|stream, order| stream.linking(order, link, key))
            .1
    }

    fn linking(&mut self, order: &Order<'_, '_>, link: u32, key: &Key) {
        let Some(author) = self
            .members
            .author(key)
            .filter(|author| !order.room.convicts(*author))
        else {
            self.out.push(Out::Refuse { link });
            return;
        };
        self.superseded(author);
        self.links.insert(
            link,
            Far {
                author,
                greeted: Greeted::Awaited,
                takes: BTreeSet::new(),
                vector: BTreeMap::new(),
                proved: BTreeMap::new(),
                ahead: BTreeSet::new(),
                inbound: Inbound::default(),
                lane: false,
            },
        );
        self.ended(author.account);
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

    /// docs/spec/sync/peers.yaml, Room, Keyrings: of `tips`, what this end holds of each keyring,
    /// the room's audience's, told to every link where it moved.
    pub fn keyrings(&mut self, tips: &[Tip]) -> Moved {
        let tips: Vec<Tip> = tips
            .iter()
            .filter(|tip| tip.root == self.ring)
            .copied()
            .collect();
        if tips == self.tips {
            return Moved::default();
        }
        self.tips = tips;
        self.lend(|stream, order| {
            let links: Vec<u32> = stream.links.keys().copied().collect();
            for link in links {
                stream.tell_in(order.room, link, false);
            }
        })
        .1
    }

    /// docs/spec/sync/peers.yaml, Keyrings: this end's tips to `link`, `reply` when they answer
    /// the far end's, which answers them with records alone. A link to an account a delete or
    /// `Remove` this end holds removed hears nothing of the keyring.
    pub fn tell(&mut self, link: u32, reply: bool) -> Moved {
        self.lend(|stream, order| stream.tell_in(order.room, link, reply))
            .1
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    fn tell_in(&mut self, room: &Room, link: u32, reply: bool) {
        if (self.tips.is_empty() && !reply) || !self.reaches(room, link) {
            return;
        }
        self.counts.tips += 1;
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Tips {
                tips: self.tips.clone(),
                reply,
            }),
        });
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings: the audience's key records the far end of `link`
    /// lacks: its log entries and sender records, never a wrap, which is to this end's own
    /// account, and the sender ranges this end answers it with.
    pub fn keys(&mut self, link: u32, records: Vec<Records>) {
        let records: Vec<Records> = records
            .into_iter()
            .filter(|records| records.root == self.ring)
            .map(|records| Records {
                wrap: None,
                ..records
            })
            .filter(|records| {
                !records.entries.is_empty()
                    || !records.senders.is_empty()
                    || !records.ranges.is_empty()
            })
            .collect();
        if records.is_empty()
            || !self
                .lend(|stream, order| stream.reaches(order.room, link))
                .0
                .unwrap_or_default()
        {
            return;
        }
        self.counts.keys += records.len() as u64;
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Keys { records }),
        });
    }

    /// The tips links told and the key records each link brought since this was last asked, for
    /// the host's one verifier to answer and take as the deployment's answers of the same reads
    /// (docs/spec/sync/keys.yaml, Held): never trusted by the link that carried them.
    pub fn asked(&mut self) -> (Vec<Told>, Vec<(u32, Records)>) {
        (
            std::mem::take(&mut self.asked),
            std::mem::take(&mut self.brought),
        )
    }

    /// docs/spec/sync/peers.yaml, Room: a link's tips of the room's audience keyring, which show
    /// how far the far end's log reaches at the successions its `hello` stated, releasing the
    /// frames held back from it there.
    pub(super) fn told(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        tips: Vec<Tip>,
        reply: bool,
    ) {
        let tips: Vec<Tip> = tips
            .into_iter()
            .filter(|tip| tip.root == self.ring)
            .collect();
        if let Some(length) = tips.iter().map(|tip| tip.length).max()
            && let Some(far) = self.links.get_mut(&link)
            && let Greeted::Held { log, .. } = &mut far.greeted
        {
            let length = u32::try_from(length).unwrap_or(u32::MAX);
            *log = (*log).max((log.0, length));
            self.release(order, link);
        }
        if !tips.is_empty() {
            self.asked.push((link, tips, reply));
        }
    }

    /// The frames held back from `link` that the log its far end showed now reaches, streamed in
    /// anchor order, so each author's in turn order.
    pub(super) fn release(&mut self, order: &mut Order<'_, '_>, link: u32) {
        let Some(far) = self.links.get_mut(&link) else {
            return;
        };
        let Greeted::Held {
            log: (successions, length),
            ..
        } = far.greeted
        else {
            return;
        };
        let past =
            far.ahead
                .split_off(&(successions, length.saturating_add(1), Author::default(), 0));
        let reached = std::mem::replace(&mut far.ahead, past);
        for (_, _, author, turn) in reached {
            if let Some(frame) = order.room.frame(author, turn) {
                self.cross(order, link, &frame);
            }
        }
    }

    pub(super) fn brought(&mut self, link: u32, records: Vec<Records>) {
        let ring = self.ring;
        self.brought.extend(
            records
                .into_iter()
                .filter(|records| records.root == ring)
                .map(|records| {
                    (
                        link,
                        Records {
                            wrap: None,
                            ..records
                        },
                    )
                }),
        );
    }

    pub(super) fn reaches(&self, room: &Room, link: u32) -> bool {
        self.links
            .get(&link)
            .is_some_and(|far| !self.withholds(room, far.author.account))
    }

    /// The link ended: a witness step over it ends with it.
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

    /// docs/spec/sync/peers.yaml, Observed: each author's route.
    #[must_use]
    pub fn routes(&self) -> Vec<(Author, Route)> {
        self.members
            .authors()
            .filter_map(|author| Some((*author, self.routes.route(packed(*author))?)))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: each delete held, its account and the member devices
    /// whose frames show they hold it.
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
