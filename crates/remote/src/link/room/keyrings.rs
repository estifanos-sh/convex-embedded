//! docs/spec/sync/peers.yaml, Room, Keyrings

use storage::StorageError;
use storage::room::Order;

use super::draft::Draft;
use super::message::Message;
use super::peer::Greeted;
use super::{Author, Moved, Out, Records, Stream, Tip, Told};

impl Stream {
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub fn keyrings(&mut self, tips: &[Tip]) -> Result<Moved, StorageError> {
        let tips: Vec<Tip> = tips
            .iter()
            .filter(|tip| tip.root == self.ring)
            .copied()
            .collect();
        if tips == self.tips {
            return Ok(Moved::default());
        }
        let (links, moved) = self.lend(|draft, _| {
            draft
                .stream
                .links
                .keys()
                .copied()
                .filter(|link| draft.connected(*link))
                .collect::<Vec<_>>()
        })?;
        self.tips = tips;
        if !self.tips.is_empty() {
            let me = self.me();
            for link in links {
                let tips = self.tips_to(me, link);
                self.out
                    .push(Out::send(link, Message::Tips { tips, reply: false }));
            }
        }
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub fn tell(&mut self, link: u32, reply: bool) -> Result<Moved, StorageError> {
        Ok(self
            .lend(|draft, order| draft.tell_in(order, link, reply))?
            .1)
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub fn keys(&mut self, link: u32, records: Vec<Records>) -> Result<(), StorageError> {
        let own = self.own(self.me(), link);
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
        if records.is_empty() || !self.lend(|draft, _| draft.connected(link))?.0 {
            return Ok(());
        }
        self.out.push(Out::send(link, Message::Keys { records }));
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Held
    pub fn asked(&mut self) -> (Vec<Told>, Vec<(u32, Records)>) {
        (
            std::mem::take(&mut self.asked),
            std::mem::take(&mut self.brought),
        )
    }

    /// docs/spec/sync/peers.yaml, Seated
    #[must_use]
    pub fn far(&self, link: u32) -> Option<Author> {
        self.links.get(&link).map(|peer| peer.author)
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings, Seated
    fn own(&self, me: Option<Author>, link: u32) -> bool {
        me.zip(self.far(link))
            .is_some_and(|(me, far)| me.account == far.account)
    }

    /// docs/spec/sync/peers.yaml, Room
    fn tips_to(&self, me: Option<Author>, link: u32) -> Vec<Tip> {
        let own = self.own(me, link);
        self.tips
            .iter()
            .map(|tip| Tip {
                wrapless: tip.wrapless && own,
                ..*tip
            })
            .collect()
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Keyrings
    pub(super) fn tell_in(&mut self, order: &Order<'_, '_>, link: u32, reply: bool) {
        if (self.stream.tips.is_empty() && !reply) || !self.connected(link) {
            return;
        }
        let tips = self.stream.tips_to(Some(order.room.me()), link);
        self.send(link, Message::Tips { tips, reply });
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn told_tips(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        tips: Vec<Tip>,
        reply: bool,
    ) {
        let own = self.stream.own(Some(order.room.me()), link);
        let tips: Vec<Tip> = tips
            .into_iter()
            .filter(|tip| tip.root == self.stream.ring)
            .map(|tip| Tip {
                wrapless: tip.wrapless && own,
                ..tip
            })
            .collect();
        if let Some(length) = tips.iter().map(|tip| tip.length).max()
            && let Some(Greeted::Held { log, first }) = self.greeted(link)
        {
            let length = u32::try_from(length).unwrap_or(u32::MAX);
            let log = log.max((log.0, length));
            self.greeted_as(link, Greeted::Held { log, first });
            self.release(order, link);
        }
        if !tips.is_empty() {
            self.delta.asked.push((link, tips, reply));
        }
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub(super) fn brought(&mut self, order: &Order<'_, '_>, link: u32, records: Vec<Records>) {
        let own = self.stream.own(Some(order.room.me()), link);
        let ring = self.stream.ring;
        self.delta.brought.extend(
            records
                .into_iter()
                .filter(|records| records.root == ring)
                .map(|records| {
                    let records = Records {
                        wrap: records.wrap.filter(|_| own),
                        ..records
                    };
                    (link, records)
                }),
        );
    }
}
