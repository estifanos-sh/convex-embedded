//! An author source held in memory: what a test says the field holds, container by container.

use std::collections::HashMap;

use merge::{
    protocol::ContainerKind, AuthorSequence, AuthorSource, AuthorText, AuthorTree, RawPosition,
};

#[derive(Default)]
pub(crate) struct Observed {
    pub(crate) kinds: HashMap<String, ContainerKind>,
    pub(crate) sequences: HashMap<String, Vec<RawPosition>>,
}

impl AuthorSource for Observed {
    fn container_kind(&self, container: &str) -> Option<ContainerKind> {
        self.kinds.get(container).copied()
    }

    fn scalars(&self, _: &str) -> Option<AuthorText> {
        None
    }

    fn sequence(&self, container: &str) -> Option<AuthorSequence> {
        let elements = self.sequences.get(container)?;
        let mut sequence = AuthorSequence::default();
        let mut after = None;
        for element in elements {
            sequence.place(after.as_ref(), *element, *element);
            after = Some(*element);
        }
        Some(sequence)
    }

    fn tree(&self, _: &str) -> Option<AuthorTree> {
        None
    }
}
