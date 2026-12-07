//! The claims on a room's cells until their push settles, and the routes of its authors.

use super::types::{Claim, Motion, Named, Place, Principal};
use super::wired::header_bytes;
use super::{Author, BTreeMap, BTreeSet, Route, Stream, packed};

impl Stream {
    /// docs/spec/sync/peers.yaml, Superseded: the foreign records this end holds placed and
    /// undecided at the plain cells `named` writes, a record of another account's each, with the
    /// cells it overwrites, claimed by this device's record whose push is `push`; called at its
    /// commit, before its own frame places. Each foreign cell is claimed once, by the first own
    /// record that overwrote it: a later one claims only what was placed there since, so a commit
    /// costs the cells it writes and the foreign writes newly placed there. A collaborative field's
    /// or a count's cell is never claimed, for a record writing an order-free op is never refused.
    /// The deployment makes a claim stand only for a record that overwrote its cell blind, passing
    /// one that stands for none on to the writer's next such record.
    pub fn claims(&mut self, named: &[Named], push: &str) -> Vec<Claim> {
        self.unclaim();
        let mut claimed: BTreeMap<(Author, u32), Vec<Place>> = BTreeMap::new();
        let arrived: BTreeSet<(&str, &str)> = named
            .iter()
            .filter(|write| matches!(write.motion, Motion::Arrive(_)))
            .map(|write| (write.table.as_str(), write.row.as_str()))
            .collect();
        for write in named {
            if write.own
                || write.field.is_empty()
                || arrived.contains(&(write.table.as_str(), write.row.as_str()))
            {
                continue;
            }
            let Some(cell) = self
                .cells
                .number(&write.table, &write.row, &write.field, write.epoch)
            else {
                continue;
            };
            let place = (write.table.clone(), write.row.clone(), write.field.clone());
            let records: BTreeSet<(Author, u32)> = match self.room.since(cell) {
                Some(fresh) => fresh
                    .into_iter()
                    .filter(|(_, placed)| *placed)
                    .map(|((author, turn, _), _)| (author, turn))
                    .collect(),
                None => self.room.placed(cell).into_iter().collect(),
            };
            for (author, turn) in records {
                if author.account != self.me.account
                    && !self.claimants.contains_key(&(author, turn, place.clone()))
                {
                    claimed
                        .entry((author, turn))
                        .or_default()
                        .push(place.clone());
                }
            }
        }
        let mut made = Vec::new();
        for ((author, turn), cells) in claimed {
            let Some((header, signature)) = self.room.header(author, turn) else {
                continue;
            };
            let claim = Claim {
                principal: Principal::of(header),
                header: header_bytes(header),
                signature: *signature,
                cells: cells.clone(),
            };
            let held = self.claimed.entry(push.to_owned()).or_default();
            for place in cells {
                self.claimants
                    .insert((author, turn, place.clone()), push.to_owned());
                held.push((author, turn, place));
            }
            made.push(claim);
        }
        made
    }

    /// docs/spec/sync/peers.yaml, Superseded: the own record whose push is `push` settled; were it
    /// refused, the foreign cells it claimed are free again, and the next own record over each
    /// claims what stands placed there.
    pub fn settled(&mut self, push: &str, rejected: bool) {
        let Some(claimed) = self.claimed.remove(push) else {
            return;
        };
        if !rejected {
            return;
        }
        for (author, turn, place) in claimed {
            let (table, row, field) = &place;
            let cells: Vec<u32> = self
                .cells
                .numbers
                .range((table.clone(), row.clone(), field.clone(), None)..)
                .take_while(|((at, id, name, _), _)| at == table && id == row && name == field)
                .map(|(_, (_, cell))| *cell)
                .collect();
            let key = (author, turn, place);
            if self.claimants.get(&key).is_some_and(|by| by == push) {
                self.claimants.remove(&key);
                for cell in cells {
                    self.room.untrack(cell);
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
            .map(|(digest, (account, _))| {
                let holders = self.carriers.get(digest).map_or_default(BTreeSet::len);
                (*account, u32::try_from(holders).unwrap_or(u32::MAX))
            })
            .collect()
    }
}
