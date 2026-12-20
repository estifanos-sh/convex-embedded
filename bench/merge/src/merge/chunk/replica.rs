//! The deployment the chunk laws fold their calls on: a container folding rows in commit order.

use sequence::Writer;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Content, Fold};
use sequence::chunk::map::Map;
use sequence::chunk::op::Op;
use sequence::chunk::router::Router;
use sequence::chunk::writers::Writers;

use super::world::{Container, Out, fault};

/// One fold's answer as every device applies it: the maps its re-keys made, the router after it.
#[derive(Clone)]
pub(super) struct Folded {
    pub(super) made: Vec<Map>,
    pub(super) router: Router,
    /// The chunks the fold wrote, as its answer carries them.
    pub(super) chunks: Vec<Chunk>,
}

/// The deployment: a container folding rows in commit order.
pub(super) struct Deployment {
    pub(super) field: Container,
    pub(super) writers: Writers,
    queued: Vec<(Writer, i64, Vec<Op>)>,
    /// With `lag`, the rows the next fold takes: those queued before the last fold.
    ready: Vec<(Writer, i64, Vec<Op>)>,
    pub(super) lag: bool,
    pub(super) folds: usize,
    /// Every fold's answer, in order: a device applies those past the last it landed.
    pub(super) log: Vec<Folded>,
}

impl Deployment {
    pub(super) fn new(seed: &str, bound: Bound) -> Out<Self> {
        let field = Container::new(seed, bound)?;
        Ok(Self {
            field,
            writers: Writers::default(),
            queued: Vec::new(),
            ready: Vec::new(),
            lag: false,
            folds: 0,
            log: Vec::new(),
        })
    }

    pub(super) fn queue(&mut self, pusher: Writer, counter: i64, ops: Vec<Op>) {
        self.queued.push((pusher, counter, ops));
    }

    /// One fold of every queued row, in commit order.
    pub(super) fn fold(&mut self) -> Out<Folded> {
        let rows = if self.lag {
            std::mem::replace(&mut self.ready, std::mem::take(&mut self.queued))
        } else {
            std::mem::take(&mut self.queued)
        };
        let owns: Vec<u32> = rows
            .iter()
            .map(|(writer, _, _)| self.writers.admit(*writer))
            .collect();
        let field = &mut self.field;
        let mut fold = Fold::new(
            Content::Text,
            field.router.clone(),
            &field.maps,
            &mut field.store,
        );
        for ((_, _, ops), own) in rows.iter().zip(&owns) {
            for op in ops {
                fold.step(op, &[*own]).map_err(fault)?;
            }
        }
        let folded = fold
            .finish(&field.bound, &mut field.next, field.version)
            .map_err(fault)?;
        let written = folded.chunks.clone();
        for chunk in folded.chunks {
            field.store.chunks.insert(chunk.inc, chunk);
        }
        for map in &folded.maps {
            field.store.chunks.remove(&map.inc);
            field.maps.insert(map.clone());
        }
        field.rekeys += folded.maps.len();
        field.router = folded.router.clone();
        field.version += 1;
        self.folds += 1;
        let answer = Folded {
            made: folded.maps,
            router: folded.router,
            chunks: written,
        };
        self.log.push(answer.clone());
        Ok(answer)
    }
}
