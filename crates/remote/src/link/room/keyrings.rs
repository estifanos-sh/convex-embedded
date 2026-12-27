//! docs/spec/sync/peers.yaml, Room, Keyrings

use storage::StorageError;
use storage::room::{Order, Room};

use super::draft::Draft;
use super::message::Message;
use super::peer::Greeted;
use super::{Moved, Out, Records, Stream, Tip, Told};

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
        let (links, moved) = self.lend(|draft, order| {
            draft
                .stream
                .links
                .keys()
                .copied()
                .filter(|link| draft.reaches(order.room, *link))
                .collect::<Vec<_>>()
        })?;
        self.tips = tips;
        if !self.tips.is_empty() {
            for link in links {
                let tips = self.tips_to(link);
                self.out
                    .push(Out::send(link, Message::Tips { tips, reply: false }));
            }
        }
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub fn tell(&mut self, link: u32, reply: bool) -> Result<Moved, StorageError> {
        Ok(self
            .lend(|draft, order| draft.tell_in(order.room, link, reply))?
            .1)
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub fn keys(&mut self, link: u32, records: Vec<Records>) -> Result<(), StorageError> {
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
        if records.is_empty() || !self.lend(|draft, order| draft.reaches(order.room, link))?.0 {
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

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    fn own(&self, link: u32) -> bool {
        let own = self.members.author(&self.key).map(|author| author.account);
        self.links
            .get(&link)
            .is_some_and(|peer| Some(peer.author.account) == own)
    }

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
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Keyrings
    pub(super) fn tell_in(&mut self, room: &Room, link: u32, reply: bool) {
        if (self.stream.tips.is_empty() && !reply) || !self.reaches(room, link) {
            return;
        }
        let tips = self.stream.tips_to(link);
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
        let own = self.stream.own(link);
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
    pub(super) fn brought(&mut self, link: u32, records: Vec<Records>) {
        let (ring, own) = (self.stream.ring, self.stream.own(link));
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
