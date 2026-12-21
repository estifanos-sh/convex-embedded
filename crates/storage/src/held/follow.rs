//! docs/spec/fields/log.yaml, Follow

use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Chunks, Content, Fold, Folded};
use sequence::chunk::key::Inc;
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::op::Landed;
use sequence::chunk::router::Router;

use super::{BOUND, Chars, View};
use crate::error::StorageError;
use crate::fields::followed;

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
