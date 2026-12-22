//! docs/spec/fields/log.yaml, Follow

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Writer;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Chunks, Content, Fold, Folded};
use sequence::chunk::key::{Inc, Tie};
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::op::{Landed, Op};
use sequence::chunk::router::Router;

use super::{BOUND, Chars, View};
use crate::error::StorageError;
use crate::fields::followed;

/// docs/spec/fields/log.yaml, Follow
#[derive(Clone, Copy, Debug)]
pub struct Answered<'a> {
    pub records: &'a [Landed],
    pub entries: &'a [(Inc, u32)],
    pub version: u32,
}

/// docs/spec/storage/end.md, Corrupt
struct Headed<'a> {
    view: &'a mut View,
    failed: Option<StorageError>,
}

impl Chunks for Headed<'_> {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        self.view.chunk(inc).map_err(|error| {
            let read = sequence::Error::mismatch(error.to_string());
            self.failed = Some(error);
            read
        })
    }
}

impl Chars {
    /// docs/spec/fields/log.yaml, Follow
    pub fn replay(
        &mut self,
        records: &[Landed],
        (next, version): (&mut Inc, u32),
    ) -> Result<(Router, Vec<Chunk>, Vec<Map>), StorageError> {
        let router = self.view.router.clone();
        let mut reader = Headed {
            view: &mut self.view,
            failed: None,
        };
        let folded = fold(router, &self.maps, &mut reader, records, (next, version));
        match (folded, reader.failed) {
            (_, Some(failed)) => Err(failed),
            (Err(error), None) => Err(followed(error)),
            (Ok(folded), None) => Ok((folded.router, folded.chunks, folded.maps)),
        }
    }

    /// docs/spec/fields/log.yaml, Follow
    pub fn followed(
        &mut self,
        folds: &[Answered<'_>],
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        let mut unnamed: FxHashMap<Writer, usize> = FxHashMap::default();
        let mut retired: FxHashSet<u32> = FxHashSet::default();
        super::owners::owned(self.owners.retired.len());
        for (at, owner) in self.owners.retired.iter().enumerate() {
            unnamed.entry(owner.writer).or_insert(at);
            retired.extend(owner.index);
        }
        let owners = &self.owners.retired;
        unnamed.retain(|_, at| owners.get(*at).is_some_and(|owner| owner.index.is_none()));
        let mut ties: FxHashMap<Tie, u32> = FxHashMap::default();
        for Answered { records, .. } in folds {
            for record in *records {
                if self.owners.writer == Some(record.writer) {
                    if self.own.is_none() {
                        ties.entry(self.tie).or_insert(record.index);
                    }
                } else if let Some(at) = unnamed.remove(&record.writer)
                    && let Some(tie) = self.named_at(at, record.index)
                {
                    ties.entry(tie).or_insert(record.index);
                    retired.insert(record.index);
                }
            }
            if let (None, Some(index)) = (self.own, own) {
                ties.entry(self.tie).or_insert(index);
            }
        }
        self.resolve(&ties)?;
        for Answered {
            records,
            entries,
            version,
        } in folds
        {
            let mut router = self.view.router.clone();
            for (inc, chars) in *entries {
                if router.holds(*inc) {
                    router
                        .entry(*inc, |entry| {
                            entry.version = *version;
                            entry.chars = *chars;
                        })
                        .map_err(followed)?;
                }
            }
            let mine = own.or(self.own);
            let landed: Vec<(u32, Option<i64>, &[Op])> = records
                .iter()
                .flat_map(|record| {
                    let counter = (Some(record.index) == mine).then_some(record.counter);
                    record
                        .edits
                        .iter()
                        .map(move |edited| (record.index, counter, edited.ops.as_slice()))
                })
                .collect();
            self.landed(&landed, Vec::new(), router, &retired)?;
        }
        Ok(())
    }
}

fn fold(
    router: Router,
    maps: &Maps,
    reader: &mut Headed<'_>,
    records: &[Landed],
    (next, version): (&mut Inc, u32),
) -> Result<Folded, sequence::Error> {
    let mut fold = Fold::new(Content::Text, router, maps, reader);
    for record in records {
        fold.ranked(record.rank);
        for edited in &record.edits {
            if let Some(refused) = fold.record(&edited.ops, &[record.index])? {
                return Err(refused);
            }
        }
    }
    fold.finish(&BOUND, next, version)
}
