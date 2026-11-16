//! build5.md §9.2: the landing each client of the core last acknowledged, and their floor, below
//! which a held field keeps no superseded landing. A client leaves when its port closes; a
//! token below the floor names a base no field can rebuild, so its call takes the port-closed
//! path. Nothing in the product hands it a token yet: the cutover carries it on the wire.

use std::collections::BTreeMap;

/// How a call's token stands against the floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Acked,
    /// The call's base was collected: the client is one whose port closed.
    Closed,
}

#[derive(Debug, Default)]
pub struct Acks {
    acked: BTreeMap<u32, u64>,
    /// The acknowledged sequences, counted, so the floor is the least key.
    counts: BTreeMap<u64, u32>,
}

impl Acks {
    /// The least sequence a live client acknowledged; none with no client.
    #[must_use]
    pub fn floor(&self) -> Option<u64> {
        self.counts.keys().next().copied()
    }

    /// `client`'s call names the landing `token` it last applied.
    pub fn ack(&mut self, client: u32, token: u64) -> Token {
        if self.floor().is_some_and(|floor| token < floor) {
            return Token::Closed;
        }
        match self.acked.get(&client).copied() {
            Some(held) if held >= token => return Token::Acked,
            Some(held) => self.drop_count(held),
            None => {}
        }
        self.acked.insert(client, token);
        *self.counts.entry(token).or_default() += 1;
        Token::Acked
    }

    /// `client`'s port closed: it names no landing any more.
    pub fn leave(&mut self, client: u32) {
        if let Some(held) = self.acked.remove(&client) {
            self.drop_count(held);
        }
    }

    fn drop_count(&mut self, sequence: u64) {
        if let Some(count) = self.counts.get_mut(&sequence) {
            *count -= 1;
            if *count == 0 {
                self.counts.remove(&sequence);
            }
        }
    }

    /// The live clients and the landing each acknowledged.
    pub fn clients(&self) -> impl Iterator<Item = (u32, u64)> + '_ {
        self.acked
            .iter()
            .map(|(client, sequence)| (*client, *sequence))
    }
}
