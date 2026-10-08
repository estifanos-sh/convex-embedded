//! An author source held in memory: what a test says the field holds, container by container.

use merge::hash::HashMap;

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

/// A node of the tree `tree` under `parent`, placed after `after` or first.
pub(crate) fn node(
    author: &mut merge::Author,
    tree: Option<&merge::ContainerId>,
    parent: Option<&merge::NodeId>,
    after: Option<&merge::NodeId>,
    value: merge::protocol::CanonicalValue,
) -> Result<merge::NodeId, merge::EncodeError> {
    let position = match after {
        Some(after) => author.position_relative_id(
            tree,
            parent,
            merge::token::PositionKind::Tree,
            &merge::PositionId::from_operation(*after.operation()),
            merge::token::PositionAffinity::Left,
        )?,
        None => author.position_capture(tree, parent, 0, merge::token::PositionAffinity::Left)?,
    };
    author.tree_insert_at(tree, &position, value)
}

/// `text` inserted into the text `container` after `after`, or at its start.
pub(crate) fn text(
    author: &mut merge::Author,
    container: Option<&merge::ContainerId>,
    after: Option<&merge::ScalarId>,
    text: &str,
) -> Result<merge::TextInsertion, merge::EncodeError> {
    let position = match after {
        Some(after) => author.position_relative_scalar(
            container,
            after,
            merge::token::PositionAffinity::Left,
        )?,
        None => {
            author.position_capture(container, None, 0, merge::token::PositionAffinity::Left)?
        }
    };
    author.text_insert_at(container, &position, text)
}

/// The scalar `offset` scalars into the text `operation` inserted.
pub(crate) fn scalar_at(operation: &RawPosition, offset: usize) -> merge::RawScalar {
    let mut raw = [0; 28];
    raw[..26].copy_from_slice(operation);
    raw[26..].copy_from_slice(&u16::try_from(offset).expect("an offset").to_be_bytes());
    raw
}
