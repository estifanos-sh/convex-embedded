//! docs/spec/fields/log.yaml, Follow

use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Chunks, Content, Fold};
use sequence::chunk::key::Inc;
use sequence::chunk::map::Map;
use sequence::chunk::op::Landed;
use sequence::chunk::router::Router;

use super::{BOUND, Chars, View};
use crate::error::StorageError;
use crate::fields::engine;

struct Headed<'a>(&'a mut View);

impl Chunks for Headed<'_> {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        self.0
            .chunk(inc)
            .map_err(|error| sequence::Error::invalid(error.to_string()))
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
        let mut reader = Headed(&mut self.view);
        let mut fold = Fold::new(Content::Text, router, &self.maps, &mut reader);
        for record in records {
            fold.ranked(record.rank);
            for edited in &record.edits {
                if let Some(refused) = fold.record(&edited.ops, &[record.index]).map_err(engine)? {
                    return Err(engine(refused));
                }
            }
        }
        let folded = fold.finish(&BOUND, next, version).map_err(engine)?;
        Ok((folded.router, folded.chunks, folded.maps))
    }
}
