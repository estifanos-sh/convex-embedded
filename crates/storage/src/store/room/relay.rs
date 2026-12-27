//! docs/spec/sync/peers.yaml, Link, Room, Projected

use std::collections::BTreeMap;

use sequence::room::{Author, Header};

use super::frame::{Frame, Held};
use super::key::FrameId;
use super::state::Room;

impl Room {
    #[must_use]
    pub fn relays(&self, header: &Header) -> bool {
        !self.gone(header.author)
            && !self.cut(header.author, header.turn)
            && self
                .frames
                .get(&FrameId::new(header.author, header.turn))
                .is_none_or(|held| {
                    held.withdrawn.is_none() || held.stage.bodied() && !Self::settled(held)
                })
            && self.entry(header).is_some_and(|(log, _)| log == header.log)
    }

    /// docs/spec/sync/peers.yaml, Link
    #[must_use]
    pub fn vector(&self) -> Vec<(Author, u32)> {
        let mut vector = Vec::new();
        let mut from = Some(FrameId::default());
        while let Some(start) = from {
            let Some((first, _)) = self.frames.range(start..).next() else {
                break;
            };
            let author = first.author;
            if let Some((last, _)) = self
                .frames
                .range(FrameId::first(author)..=FrameId::last(author))
                .next_back()
                .filter(|_| !self.gone(author))
            {
                vector.push((author, last.turn.saturating_add(1)));
            }
            from = Self::after(author).map(FrameId::first);
        }
        vector
    }

    const fn after(author: Author) -> Option<Author> {
        if author.device < u32::MAX {
            Some(Author {
                account: author.account,
                device: author.device + 1,
            })
        } else if author.account < u32::MAX {
            Some(Author {
                account: author.account + 1,
                device: 0,
            })
        } else {
            None
        }
    }

    #[must_use]
    pub fn lacks(&self, held: &BTreeMap<Author, u32>) -> Vec<Frame> {
        let mut lacked = Vec::new();
        for (author, _) in self.vector() {
            lacked.extend(self.chain(author, held.get(&author).copied().unwrap_or(0)));
        }
        lacked
    }

    #[must_use]
    pub fn frame(&self, author: Author, turn: u32) -> Option<Frame> {
        self.frames
            .get(&FrameId::new(author, turn))
            .filter(|held| self.relays(&held.header))
            .map(Held::frame)
    }

    /// docs/spec/sync/peers.yaml, Room, Projected
    #[must_use]
    pub fn chain(&self, author: Author, from: u32) -> Vec<Frame> {
        self.frames
            .range(FrameId::new(author, from)..=FrameId::last(author))
            .filter(|(_, held)| self.relays(&held.header))
            .map(|(_, held)| held.frame())
            .collect()
    }
}
