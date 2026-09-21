//! An author source held in memory: what a test says the field holds, container by container.

use std::collections::HashMap;

use merge::{protocol::ContainerKind, AuthorSource, AuthorTree, RawPosition, RawScalar};

#[derive(Default)]
pub(crate) struct Observed {
    pub(crate) kinds: HashMap<String, ContainerKind>,
    pub(crate) sequences: HashMap<String, Vec<RawPosition>>,
}

impl AuthorSource for Observed {
    fn container_kind(&self, container: &str) -> Option<ContainerKind> {
        self.kinds.get(container).copied()
    }

    fn scalars(&self, _: &str) -> Option<Vec<(RawScalar, bool)>> {
        None
    }

    fn sequence(&self, container: &str) -> Option<Vec<(RawPosition, RawPosition)>> {
        let elements = self.sequences.get(container)?;
        Some(elements.iter().map(|at| (*at, *at)).collect())
    }

    fn tree(&self, _: &str) -> Option<AuthorTree> {
        None
    }
}
