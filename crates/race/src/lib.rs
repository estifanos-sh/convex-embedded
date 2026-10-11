//! An editing trace replayed through the merge engine as a device writes a collaborative text:
//! each patch is one mutation, so one group, authored the way `MergeField::author_plan` authors
//! it (`crates/storage/src/field/state.rs`). The patch's removed scalars and the scalar it inserts
//! after are located on the field's engine, as the device's text diff locates them; the group is
//! authored through [`Author`] over the field's [`AuthorHistory`], decoded, admitted and applied,
//! and its frame kept beside the engine. A save is those frames, each after its length, as a
//! field's checkpoint is; a load decodes them and delivers each as trusted, as a hydration does.
//! A patch past the scalars one command may name (a paste in `rustcode`) is split across commands
//! of its group, where a device would refuse it `limitExceeded`.

#[cfg(target_arch = "wasm32")]
mod wasm;

use std::sync::Arc;

use merge::engine::Later;
use merge::protocol::{Address, ContainerKind};
use merge::token::PositionAffinity;
use merge::{decode_group, Author, AuthorHistory, Engine, GroupHeader};

const ACTOR: [u8; 16] = [0xaa; 16];
const LINEAGE: [u8; 32] = [0x3c; 32];
const SEED: [u8; 16] = [0x5e; 16];
/// The scalars one insertion or retraction names at most ("Bounds"); a patch past it is
/// authored as several commands of its one group.
const SCALARS: usize = 65_536;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the patch names index {0} past the text")]
    Index(usize),
    #[error("the group cannot be authored: {0:?}")]
    Encode(merge::EncodeError),
    #[error("the group's frame does not decode: {0:?}")]
    Wire(merge::WireError),
    #[error("the engine did not apply the group it authored")]
    Refused,
    #[error("a saved field is truncated")]
    Truncated,
}

impl From<merge::EncodeError> for Error {
    #[cold]
    #[inline(never)]
    fn from(error: merge::EncodeError) -> Self {
        Self::Encode(error)
    }
}

impl From<merge::WireError> for Error {
    #[cold]
    #[inline(never)]
    fn from(error: merge::WireError) -> Self {
        Self::Wire(error)
    }
}

/// One text field and its one writer.
pub struct Ours {
    engine: Engine,
    /// Built on the first edit, as a field builds it: a loaded field nobody writes never pays.
    history: Option<Arc<AuthorHistory>>,
    frames: Vec<Arc<[u8]>>,
    counter: u64,
}

impl Default for Ours {
    fn default() -> Self {
        Self::new()
    }
}

impl Ours {
    #[must_use]
    pub fn new() -> Self {
        Self {
            engine: Engine::new(ContainerKind::Text, SEED).scoped(LINEAGE),
            history: None,
            frames: Vec::new(),
            counter: 0,
        }
    }

    /// Author one patch, `remove` scalars at `index` and then `insert` there, as one group;
    /// answers the bytes of the group's frame, what a push carries for it.
    pub fn apply(&mut self, index: usize, remove: usize, insert: &str) -> Result<usize, Error> {
        let header = GroupHeader {
            lineage: LINEAGE,
            actor: ACTOR,
            counter: self.counter,
            context_root: self.engine.context_root(),
            witness: self.engine.context_witness(&ACTOR),
        };
        let history = self.history.get_or_insert_with(|| {
            let groups: Vec<_> = self
                .frames
                .iter()
                .filter_map(|frame| decode_group(frame).ok())
                .collect();
            Arc::new(AuthorHistory::from_groups(&groups))
        });
        let source: Arc<dyn merge::AuthorSource> = history.clone();
        let mut author = Author::new(header, ContainerKind::Text, source)?;
        let text = self.engine.materialized();
        if remove > 0 {
            let scalars: Vec<_> = text
                .text_scalars(Address::Root, index)
                .ok_or(Error::Index(index))?
                .take(remove)
                .map(|scalar| scalar.scalar_id)
                .collect();
            if scalars.len() != remove {
                return Err(Error::Index(index + remove));
            }
            for run in scalars.chunks(SCALARS) {
                author.text_retract(None, run)?;
            }
        }
        if !insert.is_empty() {
            let position = if index == 0 {
                author.position_capture(None, None, 0, PositionAffinity::Left)?
            } else {
                let before = text
                    .text_scalar_at(Address::Root, index - 1)
                    .flatten()
                    .ok_or(Error::Index(index))?;
                author.position_relative_scalar(None, &before.scalar_id, PositionAffinity::Left)?
            };
            let mut position = position;
            let mut rest = insert;
            while !rest.is_empty() {
                let cut = rest
                    .char_indices()
                    .nth(SCALARS)
                    .map_or(rest.len(), |(at, _)| at);
                let (chunk, after) = rest.split_at(cut);
                let inserted = author.text_insert_at(None, &position, chunk)?;
                if !after.is_empty() {
                    let last = inserted.scalars.last().ok_or(Error::Index(index))?;
                    position =
                        author.position_relative_scalar(None, last, PositionAffinity::Left)?;
                }
                rest = after;
            }
        }
        let frame: Arc<[u8]> = author.finish()?.frame().into();
        let group = Arc::new(decode_group(&frame)?);
        let history = Arc::make_mut(
            self.history
                .get_or_insert_with(|| Arc::new(AuthorHistory::from_groups([]))),
        );
        for operation in &group.operations {
            history.record(operation);
        }
        let id = group.id;
        self.engine.deliver_shared(group, false, Later::default());
        if !self.engine.applied(&id) {
            return Err(Error::Refused);
        }
        self.counter += 1;
        let bytes = frame.len();
        self.frames.push(frame);
        Ok(bytes)
    }

    /// The field as a checkpoint holds it: every frame after its length.
    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        let mut saved = Vec::with_capacity(self.frames.iter().map(|frame| frame.len() + 4).sum());
        for frame in &self.frames {
            let length = u32::try_from(frame.len()).unwrap_or(u32::MAX);
            saved.extend_from_slice(&length.to_le_bytes());
            saved.extend_from_slice(frame);
        }
        saved
    }

    /// The field a save holds, its frames delivered as a hydration delivers verified ones.
    pub fn load(mut saved: &[u8]) -> Result<Self, Error> {
        let mut ours = Self::new();
        while !saved.is_empty() {
            let (length, rest) = saved.split_first_chunk::<4>().ok_or(Error::Truncated)?;
            let length = usize::try_from(u32::from_le_bytes(*length)).unwrap_or(usize::MAX);
            let (frame, rest) = rest.split_at_checked(length).ok_or(Error::Truncated)?;
            let group = Arc::new(decode_group(frame)?);
            ours.engine.deliver_shared(group, true, Later::default());
            ours.frames.push(frame.into());
            ours.counter += 1;
            saved = rest;
        }
        Ok(ours)
    }

    /// The text the field renders.
    #[must_use]
    pub fn text(&self) -> String {
        self.engine
            .materialized()
            .text_string(Address::Root)
            .unwrap_or_default()
    }
}
