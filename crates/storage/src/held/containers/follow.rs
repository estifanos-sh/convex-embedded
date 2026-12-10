//! docs/spec/fields/log.yaml, Follow

use sequence::Kind;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Chunks, Content, Fold, Split};
use sequence::chunk::items::Ids;
use sequence::chunk::key::Inc;
use sequence::chunk::keyed::Slots;
use sequence::chunk::op::Landed;
use sequence::chunk::rank::PRINCIPAL;
use sequence::chunk::values::Values;

use super::{Containers, Docs, Head};
use crate::error::StorageError;
use crate::fields::engine;
use crate::held::BOUND;

struct Held<'a>(&'a Docs);

impl Chunks for Held<'_> {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        Ok(self.0.clone_read(inc))
    }

    fn ids(&mut self, number: Inc) -> Result<Ids, sequence::Error> {
        Ok(self
            .0
            .ids
            .get(&number)
            .cloned()
            .unwrap_or_else(|| Ids::new(number, Vec::new())))
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, sequence::Error> {
        Ok(self
            .0
            .slots
            .get(&number)
            .cloned()
            .unwrap_or_else(|| Slots::new(number, Vec::new())))
    }

    fn values(&mut self, number: Inc) -> Result<Values, sequence::Error> {
        Ok(self
            .0
            .values
            .get(&number)
            .cloned()
            .unwrap_or_else(|| Values::new(number)))
    }
}

/// docs/spec/fields/log.yaml, Follow
pub struct Written {
    pub head: Head,
    pub dropped: Vec<Inc>,
}

impl Docs {
    /// docs/spec/fields/log.yaml, Follow
    pub fn fold(
        &self,
        (content, kind): (Content, &Kind),
        (bound, next, version): (&Bound, &mut Inc, u32),
        fronts: Vec<([u8; PRINCIPAL], u64)>,
        each: &mut dyn FnMut(&mut Fold<'_>) -> Result<(), StorageError>,
    ) -> Result<Written, StorageError> {
        let mut reader = Held(self);
        let mut fold = Fold::new(content, self.router.clone(), &self.maps, &mut reader);
        fold = match content {
            Content::List | Content::Tree => fold.indexed(self.index.clone()).holding(kind),
            Content::Keyed => fold.keyed(self.directory.clone(), kind),
            Content::Marks => fold.valued(self.valued.clone()),
            Content::Text => fold,
        };
        fold.collect(fronts);
        each(&mut fold)?;
        let mut folded = fold.finish(bound, next, version).map_err(engine)?;
        let mut values: Vec<Values> = std::mem::take(&mut folded.values);
        let applied = folded
            .valued
            .apply(
                &folded.counts,
                &mut |number| match values.iter().position(|held| held.number == number) {
                    Some(at) => Ok(values.swap_remove(at)),
                    None => reader.values(number),
                },
                &mut Split::Past { bound, next },
                version,
            )
            .map_err(engine)?;
        values.extend(applied.written);
        Ok(Written {
            head: Head {
                router: folded.router,
                chunks: folded.chunks,
                ids: folded.ids,
                slots: folded.slots,
                index: folded.index,
                directory: folded.directory,
                maps: folded.maps,
                valued: folded.valued,
                values,
            },
            dropped: applied.dropped,
        })
    }
}

impl Containers {
    /// docs/spec/fields/log.yaml, Follow
    pub fn replay(
        &self,
        records: &[Landed],
        fronts: &[([u8; PRINCIPAL], u64)],
        (next, version): (&mut Inc, u32),
    ) -> Result<Vec<(Vec<String>, Head)>, StorageError> {
        let mut heads = Vec::new();
        for (at, address) in self.addresses.iter().enumerate() {
            if !records
                .iter()
                .any(|record| record.edits.iter().any(|edited| edited.address == *address))
            {
                continue;
            }
            let (Some(docs), Some(content), Some(kind)) =
                (self.head.get(at), self.contents.get(at), self.kinds.get(at))
            else {
                return Err(StorageError::Invariant(
                    "a followed container the field does not declare".to_owned(),
                ));
            };
            let written = docs.fold(
                (*content, kind),
                (&BOUND, &mut *next, version),
                fronts.to_vec(),
                &mut |fold| {
                    for record in records {
                        fold.ranked(record.rank);
                        for edited in &record.edits {
                            if edited.address == *address
                                && let Some(refused) =
                                    fold.record(&edited.ops, &[record.index]).map_err(engine)?
                            {
                                return Err(engine(refused));
                            }
                        }
                    }
                    Ok(())
                },
            )?;
            heads.push((address.clone(), written.head));
        }
        Ok(heads)
    }
}
