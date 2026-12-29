//! docs/spec/storage/lsm.yaml, Passed

use std::ops::Bound;
use std::rc::Rc;
use std::sync::Arc;

use super::{Admit, Engine, Options, Order, Transaction, Visit};
use crate::cipher::Key;
use crate::log::Journal;
use crate::staged::Layer;
use crate::version::{Scratch, Span};
use crate::{Error, Io};

/// docs/spec/storage/end.md, Torn
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replayed {
    Whole,
    Holed { at: u64 },
}

/// docs/spec/storage/lsm.yaml, Passed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Passed {
    pub ranges: u64,
}

/// docs/spec/storage/lsm.yaml, Passed
pub struct Kept {
    pub(super) engine: Rc<Engine>,
    replayed: Replayed,
    store: [u8; 16],
}

impl Kept {
    /// docs/spec/storage/lsm.yaml, Passed; docs/spec/storage/end.md, Torn
    pub fn open(
        io: Arc<dyn Io>,
        name: &str,
        options: Options,
        key: &Key,
        journal: &Arc<dyn Journal>,
    ) -> Result<Self, Error> {
        let (engine, replayed, store) =
            Engine::logged(io, name, options, key, journal, |_, _, _, _| Ok(()))?;
        Ok(Self {
            engine: Rc::new(engine),
            replayed,
            store,
        })
    }

    #[must_use]
    pub const fn replayed(&self) -> Replayed {
        self.replayed
    }

    #[must_use]
    pub const fn store(&self) -> [u8; 16] {
        self.store
    }

    #[must_use]
    pub fn cipher(&self) -> &Arc<crate::cipher::Cipher> {
        self.engine.cipher()
    }

    pub fn snapshot(&self) -> Result<Transaction, Error> {
        self.engine.snapshot()
    }

    /// docs/spec/storage/lsm.yaml, Passed
    pub fn visit(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        visit: &mut Visit<'_>,
    ) -> Result<Passed, Error> {
        let version = self.engine.pin()?;
        let overlay = Layer::default();
        let mut scratch = Scratch::default();
        let mut passed = Passed::default();
        let mut from = lower.map(<[u8]>::to_vec);
        let mut hole: Option<Span> = None;
        let mut last = Vec::new();
        loop {
            let to = hole
                .as_ref()
                .map_or(upper, |(first, _)| Bound::Excluded(&**first));
            let (mut seen, mut broke) = (false, false);
            let walked = version.visit_over(
                (&overlay, &mut scratch),
                (from.as_ref().map(Vec::as_slice), to),
                Order::Asc,
                usize::MAX,
                Admit::Pass,
                &mut |key, value| {
                    seen = true;
                    last.clear();
                    last.extend_from_slice(key);
                    let flow = visit(key, value);
                    broke = flow.is_break();
                    flow
                },
            );
            if seen {
                from = Bound::Excluded(last.clone());
            }
            match walked {
                Ok(_) if broke => return Ok(passed),
                Ok(_) => {
                    let Some((_, next)) = hole.take() else {
                        return Ok(passed);
                    };
                    passed.ranges += 1;
                    from = Bound::Included(next.into_vec());
                }
                Err(error) => hole = Some(scratch.failed(&version.segments)?.ok_or(error)?),
            }
        }
    }
}
