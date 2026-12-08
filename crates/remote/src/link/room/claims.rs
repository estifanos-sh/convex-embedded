//! The claims on a room's cells until their push settles, and the routes of its authors.

use storage::room::{CellKey, Order};

use super::types::{Claim, Motion, Named, Principal};
use super::wired::header_bytes;
use super::{Author, BTreeMap, BTreeSet, Route, Stream, packed};

impl Stream {
    /// docs/spec/sync/peers.yaml, Superseded: the foreign records this end holds placed and
    /// undecided at the plain cells `named` writes, a record of another account's each, with the
    /// cells it overwrites, claimed by this device's record whose push is `push`; called at its
    /// commit, before its own frame places. Each foreign cell is claimed once, by the first own
    /// record that overwrote it: a later one claims only what no push claims yet, so a commit
    /// costs the cells it writes and the undecided writes standing there. A collaborative field's
    /// or a count's cell is never claimed, for a record writing an order-free op is never refused.
    /// The deployment makes a claim stand only for a record that overwrote its cell blind, passing
    /// one that stands for none on to the writer's next such record.
    pub fn claims(&mut self, named: &[Named], push: &str) -> Vec<Claim> {
        self.lend(|stream, order| stream.claiming(order, named, push))
            .unwrap_or_default()
    }

    /// [`Self::claims`] in the event under way, on its order.
    pub fn claiming(
        &mut self,
        order: &mut Order<'_, '_>,
        named: &[Named],
        push: &str,
    ) -> Vec<Claim> {
        self.unclaim(order);
        let mut claimed: BTreeMap<(Author, u32), Vec<(CellKey, &Named)>> = BTreeMap::new();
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
            let Some(cell) = order.facts.cell(
                (&write.table, &write.row, &write.field),
                false,
                write.epoch,
                false,
            ) else {
                continue;
            };
            for (author, turn) in order.room.placed(&cell) {
                if author.account != self.me.account
                    && !self.claimants.contains_key(&(author, turn, cell.clone()))
                {
                    claimed
                        .entry((author, turn))
                        .or_default()
                        .push((cell.clone(), write));
                }
            }
        }
        if claimed.is_empty() {
            return Vec::new();
        }
        let next = self.claiming;
        let (number, held) = self
            .claimed
            .entry(push.to_owned())
            .or_insert_with(|| (next, Vec::new()));
        if *number == next {
            self.claiming = self.claiming.wrapping_add(1);
        }
        let mut made = Vec::with_capacity(claimed.len());
        for ((author, turn), cells) in claimed {
            let Some((header, signature)) = order.room.header(author, turn) else {
                continue;
            };
            for (cell, _) in &cells {
                self.claimants.insert((author, turn, cell.clone()), *number);
                held.push((author, turn, cell.clone()));
            }
            made.push(Claim {
                principal: Principal::of(header),
                header: header_bytes(header),
                signature: *signature,
                cells: cells
                    .into_iter()
                    .map(|(_, write)| (write.table.clone(), write.row.clone(), write.field.clone()))
                    .collect(),
            });
        }
        made
    }

    /// docs/spec/sync/peers.yaml, Superseded: the own record whose push is `push` settled; were it
    /// refused, the foreign cells it claimed are free again, and the next own record over each
    /// claims what stands placed there.
    pub fn settled(&mut self, push: &str, rejected: bool) {
        let Some((number, claimed)) = self.claimed.remove(push) else {
            return;
        };
        if !rejected {
            return;
        }
        for key in claimed {
            if self.claimants.get(&key) == Some(&number) {
                self.claimants.remove(&key);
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
