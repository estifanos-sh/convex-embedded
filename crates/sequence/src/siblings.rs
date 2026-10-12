//! The insertions placed under one left origin and right parent, in rank order: buckets of at most
//! `BUCKET` ids, so an insertion moves one bucket's ids and a lookup is a search over the buckets'
//! first ids and then one bucket's. Ids are held, never ranks: a source may rank an event anew
//! as it learns its place (a pending event once sequenced), so long as no two events change order.
//! `packages/embedded/src/sequence/siblings.ts` is the same.

use crate::graph::Lv;
use crate::source::Source;

const BUCKET: usize = 128;

#[derive(Default)]
pub(crate) struct Siblings {
    buckets: Vec<Vec<Lv>>,
}

impl Siblings {
    /// How many of `sorted` rank before `id`.
    fn below<C: Clone>(log: &dyn Source<C>, sorted: &[Lv], id: Lv) -> usize {
        let rank = log.rank(id);
        sorted.partition_point(|held| log.rank(*held) < rank)
    }

    /// The bucket that holds, or would hold, `id`.
    fn bucket<C: Clone>(&self, log: &dyn Source<C>, id: Lv) -> usize {
        let rank = log.rank(id);
        self.buckets
            .partition_point(|bucket| bucket.first().is_some_and(|first| log.rank(*first) < rank))
            .saturating_sub(1)
    }

    pub(crate) fn add<C: Clone>(&mut self, log: &dyn Source<C>, id: Lv) {
        let at = self.bucket(log, id);
        let Some(bucket) = self.buckets.get_mut(at) else {
            self.buckets.push(vec![id]);
            return;
        };
        let slot = Self::below(log, bucket, id);
        bucket.insert(slot, id);
        if bucket.len() > BUCKET * 2 {
            let tail = bucket.split_off(BUCKET);
            self.buckets.insert(at + 1, tail);
        }
    }

    /// The last id ranking before `id`.
    pub(crate) fn floor<C: Clone>(&self, log: &dyn Source<C>, id: Lv) -> Option<Lv> {
        let bucket = self.buckets.get(self.bucket(log, id))?;
        let slot = Self::below(log, bucket, id);
        slot.checked_sub(1).map(|slot| bucket[slot])
    }
}
