//! docs/spec/fields/log.yaml, Follow

use sequence::Kind;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{self, Bound, Chunks, Content, Fold, Split};
use sequence::chunk::items::Ids;
use sequence::chunk::key::Inc;
use sequence::chunk::keyed::Slots;
use sequence::chunk::op::Landed;
use sequence::chunk::values::Values;

use super::{Containers, Docs, Head, kind_at, undeclared};
use crate::error::StorageError;
use crate::fields::{engine, followed};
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

type Writes = Vec<(Vec<String>, Vec<(usize, usize)>)>;

impl Containers {
    /// docs/spec/fields/log.yaml, Follow; docs/spec/fields/kinds.yaml, Composed
    pub fn replay(
        &self,
        records: &[Landed],
        (next, version): (&mut Inc, u32),
    ) -> Result<Vec<(Vec<String>, Head)>, StorageError> {
        let mut written: Writes = Vec::new();
        for (at, record) in records.iter().enumerate() {
            for (edit, edited) in record.edits.iter().enumerate() {
                let address = fold::named(&edited.address, &[record.index])
                    .map_err(followed)?
                    .unwrap_or_else(|| edited.address.clone());
                match written.iter_mut().find(|(held, _)| *held == address) {
                    Some((_, edits)) => edits.push((at, edit)),
                    None => written.push((address, vec![(at, edit)])),
                }
            }
        }
        let mut heads = Vec::with_capacity(written.len());
        for (address, edits) in written {
            let (blank, unheld);
            let (docs, content, kind) =
                if let Some(held) = self.slot(&address).and_then(|at| self.containers.get(&at)) {
                    (&held.head, held.content, &held.kind)
                } else {
                    let content = self.content_at(&address).ok_or_else(undeclared)?;
                    blank = Docs::item(content)?;
                    unheld = kind_at(&self.kind, &address)?;
                    (&blank, content, &unheld)
                };
            let written = docs.fold(
                (content, kind),
                (&BOUND, &mut *next, version),
                &mut |fold| {
                    let mut ranked = None;
                    for &(at, edit) in &edits {
                        let Some(record) = records.get(at) else {
                            continue;
                        };
                        if ranked != Some(at) {
                            fold.ranked(record.rank);
                            ranked = Some(at);
                        }
                        let Some(edited) = record.edits.get(edit) else {
                            continue;
                        };
                        if let Some(refused) = fold
                            .record(&edited.ops, &[record.index])
                            .map_err(followed)?
                        {
                            return Err(followed(refused));
                        }
                    }
                    Ok(())
                },
            )?;
            heads.push((address, written.head));
        }
        Ok(heads)
    }
}
