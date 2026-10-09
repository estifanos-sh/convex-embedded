use merge::hash::HashMap;

use base64::Engine as _;
use merge::checkpoint::CausalScope;
use merge::protocol::{
    CanonicalValue, ContainerKind, MarkBoundaryAffinity, ObjectEntry, TextMarkAffinity,
};
use merge::token::{
    IdentityKind, IdentityTokenValue, PositionAffinity, PositionContainer, PositionKind,
    PositionTokenValue, TokenRefusal,
};
#[cfg(feature = "testkit")]
use serde::{Deserialize, Serialize};
use value::Reader;

use super::commands::{
    Affinity, Anchor, Boundary, Command, Commands, Item, Kind, Output, Reference, Run, Target,
    Token,
};
use super::{MergeObjectEntry, MergeValue};
use crate::store::MergeGroupDraft;
use crate::{MergeFieldKind, StorageError};

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "testkit", derive(Serialize))]
#[cfg_attr(feature = "testkit", serde(rename_all = "camelCase"))]
pub struct MergeToken {
    #[cfg_attr(feature = "testkit", serde(with = "token_bytes"))]
    pub bytes: Vec<u8>,
    pub key: String,
}

#[cfg(feature = "testkit")]
/// Identity bytes on the wire as base64 text: a page of a document names thousands of
/// identities, and an array of numbers costs three characters a byte and a number parse each.
pub(crate) mod token_bytes {
    use base64::Engine as _;
    use serde::Serializer;

    pub(crate) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
    }
}

impl MergeToken {
    /// The identity of `kind` this token names at `scope`.
    pub(crate) fn identity(
        &self,
        scope: CausalScope,
        kind: IdentityKind,
    ) -> Result<IdentityTokenValue, TokenRefusal> {
        if IdentityTokenValue::key(&self.bytes) != self.key {
            return Err(TokenRefusal::UnknownIdentity);
        }
        let value =
            IdentityTokenValue::decode(&self.bytes).map_err(|_| TokenRefusal::UnknownIdentity)?;
        if value.field_lineage_key != scope.lineage_key {
            return Err(TokenRefusal::ScopeMismatch);
        }
        if value.kind != kind {
            return Err(TokenRefusal::WrongIdentityKind);
        }
        Ok(value)
    }

    /// The position this token names, captured in `container` at `scope`.
    pub(crate) fn position(
        &self,
        scope: CausalScope,
        container: &PositionContainer,
        kind: PositionKind,
    ) -> Result<PositionTokenValue, TokenRefusal> {
        if PositionTokenValue::key(&self.bytes) != self.key {
            return Err(TokenRefusal::UnknownIdentity);
        }
        let value =
            PositionTokenValue::decode(&self.bytes).map_err(|_| TokenRefusal::UnknownIdentity)?;
        value.verify(&scope.lineage_key, container, kind)?;
        Ok(value)
    }

    /// The container a position is captured in: the root, or the dynamic container `token` names.
    pub(crate) fn position_container(
        scope: CausalScope,
        token: Option<&Self>,
    ) -> Result<PositionContainer, TokenRefusal> {
        token.map_or(Ok(PositionContainer::Root), |token| {
            token
                .identity(scope, IdentityKind::Container)
                .map(|value| PositionContainer::Dynamic(value.raw_identity))
        })
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "testkit", derive(Deserialize))]
#[cfg_attr(
    feature = "testkit",
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct MergeFieldAuthorRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
}

const AUTHOR_PLAN_MAX_COMMANDS: usize = 256;
/// The scalars one insert may write, and so the furthest a run into it may reach.
const MAX_RUN_SCALARS: usize = 65_536;

/// A mutation's edits to one field, as the binary plan `PLAN_DECLARATION` declares.
#[derive(Debug)]
pub struct MergeAuthorPlan {
    commands: Vec<Command>,
    #[cfg(feature = "testkit")]
    pub(crate) result: Option<super::spelling::Projection>,
}

impl MergeAuthorPlan {
    pub fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut input = Reader::new(bytes);
        let plan = Commands::decode(&mut input)
            .and_then(|plan| input.finish().map(|()| plan))
            .map_err(|refusal| author_error(format!("invalid author plan: {refusal}")))?;
        if plan.commands.len() > AUTHOR_PLAN_MAX_COMMANDS {
            return Err(author_error("plan exceeds its command limit"));
        }
        Ok(Self {
            commands: plan.commands,
            #[cfg(feature = "testkit")]
            result: None,
        })
    }
}

pub(crate) enum MergeAuthorSlot {
    Container(MergeCreatedContainer),
    Operation(
        #[cfg_attr(
            not(feature = "testkit"),
            expect(dead_code, reason = "only a test's receipt reads it")
        )]
        MergeToken,
    ),
    Text(MergeTextInsertion),
    Placement(MergePlacement),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "testkit", derive(Serialize))]
#[cfg_attr(feature = "testkit", serde(rename_all = "camelCase"))]
pub(crate) struct MergeScalarSelector {
    pub(crate) operation_id: MergeToken,
    pub(crate) scalar_offset: u16,
}

#[derive(Clone, Debug)]
pub(crate) struct MergeCreatedContainer {
    pub(crate) id: MergeToken,
}

/// An element or node placed by this group: its identity, the operation, and the placement.
#[derive(Clone, Debug)]
pub(crate) struct MergePlacement {
    pub(crate) id: MergeToken,
    pub(crate) position_id: MergeToken,
}

#[derive(Clone, Debug)]
pub(crate) struct MergeTextInsertion {
    #[cfg_attr(
        not(feature = "testkit"),
        expect(dead_code, reason = "only a test's receipt reads it")
    )]
    pub(crate) operation_id: MergeToken,
    pub(crate) scalars: Vec<MergeScalarSelector>,
}

pub(crate) struct MergeFieldDraft {
    pub(crate) scope: CausalScope,
    pub(crate) inner: MergeGroupDraft,
    positions: HashMap<Vec<u8>, merge::GroupPosition>,
}

impl MergeFieldDraft {
    pub(crate) fn new(scope: CausalScope, inner: MergeGroupDraft) -> Self {
        Self {
            scope,
            inner,
            positions: HashMap::default(),
        }
    }

    pub(crate) fn into_parts(self) -> (CausalScope, MergeGroupDraft) {
        (self.scope, self.inner)
    }

    pub(crate) fn create_container(
        &mut self,
        kind: ContainerKind,
    ) -> Result<MergeCreatedContainer, StorageError> {
        let container = self.inner.author.container_create(kind)?;
        Ok(MergeCreatedContainer {
            id: self.token(IdentityKind::Container, container.operation())?,
        })
    }

    pub(crate) fn map_assign(
        &mut self,
        container: Option<&MergeToken>,
        key: impl Into<String>,
        value: MergeValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self
            .inner
            .author
            .map_assign(container.as_ref(), key, value)?;
        self.operation_token(&operation)
    }

    pub(crate) fn cell_assign(
        &mut self,
        container: Option<&MergeToken>,
        value: MergeValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.author.cell_assign(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub(crate) fn count_add(
        &mut self,
        container: Option<&MergeToken>,
        delta: impl Into<String>,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let operation = self.inner.author.count_add(container.as_ref(), delta)?;
        self.operation_token(&operation)
    }

    pub(crate) fn set_add(
        &mut self,
        container: Option<&MergeToken>,
        value: MergeValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.author.set_add(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub(crate) fn set_retract(
        &mut self,
        container: Option<&MergeToken>,
        value: MergeValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.author.set_retract(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub(crate) fn map_retract(
        &mut self,
        container: Option<&MergeToken>,
        key: impl Into<String>,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let operation = self.inner.author.map_retract(container.as_ref(), key)?;
        self.operation_token(&operation)
    }

    /// The token of a position this group captured, remembered so a later command of the group
    /// may place at it.
    fn position_token(
        &mut self,
        position: merge::GroupPosition,
    ) -> Result<MergeToken, StorageError> {
        let bytes = position
            .encode_token(self.scope.lineage_key)
            .map_err(author_error)?;
        self.positions.insert(bytes.clone(), position);
        Ok(MergeToken {
            key: PositionTokenValue::key(&bytes),
            bytes,
        })
    }

    pub(crate) fn position_capture(
        &mut self,
        container: Option<&MergeToken>,
        parent: Option<&MergeToken>,
        index: u64,
        affinity: PositionAffinity,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let position = self.inner.author.position_capture(
            container.as_ref(),
            parent.as_ref(),
            index,
            affinity,
        )?;
        self.position_token(position)
    }

    fn position_end(
        &mut self,
        container: Option<&MergeToken>,
        parent: Option<&MergeToken>,
        kind: PositionKind,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let position = self
            .inner
            .author
            .position_end(container.as_ref(), parent.as_ref(), kind)?;
        self.position_token(position)
    }

    fn position_relative_id(
        &mut self,
        container: Option<&MergeToken>,
        parent: Option<&MergeToken>,
        kind: PositionKind,
        reference: &MergeToken,
        affinity: PositionAffinity,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let position_id = self.position_id(reference)?;
        let position = self.inner.author.position_relative_id(
            container.as_ref(),
            parent.as_ref(),
            kind,
            &position_id,
            affinity,
        )?;
        self.position_token(position)
    }

    fn position_relative_scalar(
        &mut self,
        container: Option<&MergeToken>,
        selector: &MergeScalarSelector,
        affinity: PositionAffinity,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalar = self.scalar(selector)?;
        let position =
            self.inner
                .author
                .position_relative_scalar(container.as_ref(), &scalar, affinity)?;
        self.position_token(position)
    }

    pub(crate) fn tree_insert_at(
        &mut self,
        container: Option<&MergeToken>,
        position: &MergeToken,
        value: MergeValue,
    ) -> Result<MergePlacement, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let position = self.group_position(position, &position_container, PositionKind::Tree)?;
        let value = self.value(value)?;
        let node = self
            .inner
            .author
            .tree_insert_at(container.as_ref(), &position, value)?;
        self.placement(IdentityKind::Node, node.operation())
    }

    pub(crate) fn sequence_insert_at(
        &mut self,
        container: Option<&MergeToken>,
        position: &MergeToken,
        value: MergeValue,
    ) -> Result<MergePlacement, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let position =
            self.group_position(position, &position_container, PositionKind::Sequence)?;
        let value = self.value(value)?;
        let element = self
            .inner
            .author
            .sequence_insert_at(container.as_ref(), &position, value)?;
        self.placement(IdentityKind::Element, element.operation())
    }

    pub(crate) fn sequence_move_at(
        &mut self,
        container: Option<&MergeToken>,
        element: &MergeToken,
        position: &MergeToken,
    ) -> Result<MergePlacement, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let element_token = element.clone();
        let element = self.element_id(element)?;
        let position =
            self.group_position(position, &position_container, PositionKind::Sequence)?;
        let operation =
            self.inner
                .author
                .sequence_move_at(container.as_ref(), &element, &position)?;
        self.moved(element_token, &operation)
    }

    pub(crate) fn sequence_retract(
        &mut self,
        container: Option<&MergeToken>,
        element: &MergeToken,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let element = self.element_id(element)?;
        let operation = self
            .inner
            .author
            .sequence_retract(container.as_ref(), &element)?;
        self.operation_token(&operation)
    }

    pub(crate) fn text_insert_at(
        &mut self,
        container: Option<&MergeToken>,
        position: &MergeToken,
        text: impl Into<String>,
    ) -> Result<MergeTextInsertion, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let position = self.group_position(position, &position_container, PositionKind::Text)?;
        let insertion = self
            .inner
            .author
            .text_insert_at(container.as_ref(), &position, text)?;
        let operation_id = self.operation_token(&insertion.operation_id)?;
        let scalars = insertion
            .scalars
            .into_iter()
            .map(|scalar| MergeScalarSelector {
                operation_id: operation_id.clone(),
                scalar_offset: scalar.scalar_offset,
            })
            .collect();
        Ok(MergeTextInsertion {
            operation_id,
            scalars,
        })
    }

    pub(crate) fn text_mark_assign(
        &mut self,
        container: Option<&MergeToken>,
        scalars: &[MergeScalarSelector],
        key: impl Into<String>,
        value: MergeValue,
        affinity: TextMarkAffinity,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalars = scalars
            .iter()
            .map(|selector| self.scalar(selector))
            .collect::<Result<Vec<_>, _>>()?;
        let value = self.value(value)?;
        let operation = self.inner.author.text_mark_assign(
            container.as_ref(),
            &scalars,
            key,
            value,
            affinity,
        )?;
        self.operation_token(&operation)
    }

    pub(crate) fn tree_move_at(
        &mut self,
        container: Option<&MergeToken>,
        node: &MergeToken,
        position: &MergeToken,
    ) -> Result<MergePlacement, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let node_token = node.clone();
        let node = self.node_id(node)?;
        let position = self.group_position(position, &position_container, PositionKind::Tree)?;
        let operation = self
            .inner
            .author
            .tree_move_at(container.as_ref(), &node, &position)?;
        self.moved(node_token, &operation)
    }

    pub(crate) fn tree_retract(
        &mut self,
        container: Option<&MergeToken>,
        node: &MergeToken,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let node = self.node_id(node)?;
        let operation = self.inner.author.tree_retract(container.as_ref(), &node)?;
        self.operation_token(&operation)
    }

    pub(crate) fn text_mark_retract(
        &mut self,
        container: Option<&MergeToken>,
        scalars: &[MergeScalarSelector],
        key: impl Into<String>,
        affinity: TextMarkAffinity,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalars = scalars
            .iter()
            .map(|selector| self.scalar(selector))
            .collect::<Result<Vec<_>, _>>()?;
        let operation =
            self.inner
                .author
                .text_mark_retract(container.as_ref(), &scalars, key, affinity)?;
        self.operation_token(&operation)
    }

    pub(crate) fn text_retract(
        &mut self,
        container: Option<&MergeToken>,
        scalars: &[MergeScalarSelector],
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalars = scalars
            .iter()
            .map(|selector| self.scalar(selector))
            .collect::<Result<Vec<_>, _>>()?;
        let operation = self
            .inner
            .author
            .text_retract(container.as_ref(), &scalars)?;
        self.operation_token(&operation)
    }

    /// Authors every command of `plan`; answers what each produced, in order.
    pub(crate) fn execute_plan(
        &mut self,
        plan: MergeAuthorPlan,
    ) -> Result<Vec<MergeAuthorSlot>, StorageError> {
        let mut slots = Vec::with_capacity(plan.commands.len());
        for command in plan.commands {
            let produced = self.execute_command(command, &slots)?;
            slots.push(produced);
        }
        Ok(slots)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the plan dispatcher keeps the wire command surface exhaustive"
    )]
    fn execute_command(
        &mut self,
        command: Command,
        slots: &[MergeAuthorSlot],
    ) -> Result<MergeAuthorSlot, StorageError> {
        let operation = match command {
            Command::ContainerCreate { kind } => {
                return Ok(MergeAuthorSlot::Container(
                    self.create_container(container_kind(kind)?)?,
                ));
            }
            Command::CellAssign { target, value } => {
                let target = Self::target(slots, target)?;
                self.cell_assign(target.as_ref(), Self::plan_value(slots, value)?)?
            }
            Command::CountAdd { target, delta } => {
                let target = Self::target(slots, target)?;
                self.count_add(target.as_ref(), delta)?
            }
            Command::SetAdd { target, value } => {
                let target = Self::target(slots, target)?;
                self.set_add(target.as_ref(), Self::plan_value(slots, value)?)?
            }
            Command::SetRetract { target, value } => {
                let target = Self::target(slots, target)?;
                self.set_retract(target.as_ref(), Self::plan_value(slots, value)?)?
            }
            Command::MapAssign { target, key, value } => {
                let target = Self::target(slots, target)?;
                self.map_assign(target.as_ref(), key, Self::plan_value(slots, value)?)?
            }
            Command::MapRetract { target, key } => {
                let target = Self::target(slots, target)?;
                self.map_retract(target.as_ref(), key)?
            }
            Command::TextInsert {
                target,
                anchor,
                text,
            } => {
                let target = Self::target(slots, target)?;
                let position = self.plan_text_position(target.as_ref(), &anchor, slots)?;
                let inserted = self.text_insert_at(target.as_ref(), &position, text)?;
                return Ok(MergeAuthorSlot::Text(inserted));
            }
            Command::SequenceInsert {
                target,
                anchor,
                value,
            } => {
                let target = Self::target(slots, target)?;
                let position = self.plan_position(
                    target.as_ref(),
                    None,
                    &anchor,
                    slots,
                    PositionKind::Sequence,
                )?;
                let inserted = self.sequence_insert_at(
                    target.as_ref(),
                    &position,
                    Self::plan_value(slots, value)?,
                )?;
                return Ok(MergeAuthorSlot::Placement(inserted));
            }
            Command::SequenceMove {
                target,
                element,
                anchor,
            } => {
                let target = Self::target(slots, target)?;
                let element = Self::placed(slots, element, Output::Element)?;
                let position = self.plan_position(
                    target.as_ref(),
                    None,
                    &anchor,
                    slots,
                    PositionKind::Sequence,
                )?;
                let moved = self.sequence_move_at(target.as_ref(), &element, &position)?;
                return Ok(MergeAuthorSlot::Placement(moved));
            }
            Command::SequenceRetract { target, element } => {
                let target = Self::target(slots, target)?;
                let element = Self::placed(slots, element, Output::Element)?;
                self.sequence_retract(target.as_ref(), &element)?
            }
            Command::TreeInsert {
                target,
                parent,
                anchor,
                value,
            } => {
                let target = Self::target(slots, target)?;
                let parent = parent
                    .map(|reference| Self::placed(slots, reference, Output::Node))
                    .transpose()?;
                let position = self.plan_position(
                    target.as_ref(),
                    parent.as_ref(),
                    &anchor,
                    slots,
                    PositionKind::Tree,
                )?;
                let inserted = self.tree_insert_at(
                    target.as_ref(),
                    &position,
                    Self::plan_value(slots, value)?,
                )?;
                return Ok(MergeAuthorSlot::Placement(inserted));
            }
            Command::TreeMove {
                target,
                node,
                parent,
                anchor,
            } => {
                let target = Self::target(slots, target)?;
                let node = Self::placed(slots, node, Output::Node)?;
                let parent = parent
                    .map(|reference| Self::placed(slots, reference, Output::Node))
                    .transpose()?;
                let position = self.plan_position(
                    target.as_ref(),
                    parent.as_ref(),
                    &anchor,
                    slots,
                    PositionKind::Tree,
                )?;
                let moved = self.tree_move_at(target.as_ref(), &node, &position)?;
                return Ok(MergeAuthorSlot::Placement(moved));
            }
            Command::TreeRetract { target, node } => {
                let target = Self::target(slots, target)?;
                let node = Self::placed(slots, node, Output::Node)?;
                self.tree_retract(target.as_ref(), &node)?
            }
            Command::TextMarkAssign {
                target,
                scalars,
                key,
                value,
                affinity,
            } => {
                let target = Self::target(slots, target)?;
                let scalars = self.scalar_runs(slots, scalars)?;
                self.text_mark_assign(
                    target.as_ref(),
                    &scalars,
                    key,
                    Self::plan_value(slots, value)?,
                    mark_affinity(&affinity),
                )?
            }
            Command::TextRetract { target, scalars } => {
                let target = Self::target(slots, target)?;
                let scalars = self.scalar_runs(slots, scalars)?;
                self.text_retract(target.as_ref(), &scalars)?
            }
            Command::TextMarkRetract {
                target,
                scalars,
                key,
                affinity,
            } => {
                let target = Self::target(slots, target)?;
                let scalars = self.scalar_runs(slots, scalars)?;
                self.text_mark_retract(target.as_ref(), &scalars, key, mark_affinity(&affinity))?
            }
        };
        Ok(MergeAuthorSlot::Operation(operation))
    }

    pub(crate) fn slot(
        slots: &[MergeAuthorSlot],
        slot: u32,
    ) -> Result<&MergeAuthorSlot, StorageError> {
        usize::try_from(slot)
            .ok()
            .and_then(|slot| slots.get(slot))
            .ok_or_else(|| author_error("slot is forward or missing"))
    }

    fn target(
        slots: &[MergeAuthorSlot],
        target: Target,
    ) -> Result<Option<MergeToken>, StorageError> {
        match target {
            Target::Root => Ok(None),
            Target::Slot { slot } => Ok(Some(Self::container_slot(slots, slot)?)),
            Target::External { token } => Ok(Some(merge_token(token))),
        }
    }

    fn container_slot(slots: &[MergeAuthorSlot], slot: u32) -> Result<MergeToken, StorageError> {
        match Self::slot(slots, slot)? {
            MergeAuthorSlot::Container(container) => Ok(container.id.clone()),
            _ => Err(author_error("slot is not a container")),
        }
    }

    /// The scalars `runs` cover, each run expanded from the insert it starts in.
    fn scalar_runs(
        &self,
        slots: &[MergeAuthorSlot],
        runs: Vec<Run>,
    ) -> Result<Vec<MergeScalarSelector>, StorageError> {
        let leaves = || author_error("scalar run leaves its insert");
        let mut scalars = Vec::new();
        for run in runs {
            let written = match &run.r#ref {
                Reference::Scalar { slot, .. } => match Self::slot(slots, *slot)? {
                    MergeAuthorSlot::Text(insertion) => Some(insertion.scalars.len()),
                    _ => None,
                },
                _ => None,
            };
            let start = self.scalar_reference(slots, run.r#ref)?;
            let end = usize::from(start.scalar_offset)
                .checked_add(usize::try_from(run.count).map_err(|_| leaves())?)
                .filter(|end| run.count > 0 && *end <= MAX_RUN_SCALARS)
                .ok_or_else(leaves)?;
            if written.is_some_and(|written| end > written) {
                return Err(leaves());
            }
            scalars.extend(
                (start.scalar_offset..)
                    .take(end - usize::from(start.scalar_offset))
                    .map(|offset| MergeScalarSelector {
                        operation_id: start.operation_id.clone(),
                        scalar_offset: offset,
                    }),
            );
        }
        Ok(scalars)
    }

    fn scalar_reference(
        &self,
        slots: &[MergeAuthorSlot],
        reference: Reference,
    ) -> Result<MergeScalarSelector, StorageError> {
        match reference {
            Reference::ExternalScalar { operation, offset } => {
                let selector = MergeScalarSelector {
                    operation_id: merge_token(operation),
                    scalar_offset: scalar_offset(offset)?,
                };
                self.scalar(&selector)?;
                Ok(selector)
            }
            Reference::Scalar { slot, offset } => match Self::slot(slots, slot)? {
                MergeAuthorSlot::Text(insertion) => insertion
                    .scalars
                    .get(usize::from(scalar_offset(offset)?))
                    .cloned()
                    .ok_or_else(|| author_error("scalar slot offset is unknown")),
                _ => Err(author_error("slot is not text")),
            },
            Reference::External { .. } | Reference::Slot { .. } => {
                Err(author_error("reference is not a scalar"))
            }
        }
    }

    /// The element or node `reference` names: one a token names, or one this plan placed.
    fn placed(
        slots: &[MergeAuthorSlot],
        reference: Reference,
        output: Output,
    ) -> Result<MergeToken, StorageError> {
        match reference {
            Reference::External { token } => Ok(merge_token(token)),
            Reference::Slot {
                slot,
                output: named,
            } if named == output => match Self::slot(slots, slot)? {
                MergeAuthorSlot::Placement(placed) => Ok(placed.id.clone()),
                _ => Err(author_error("slot is not a placement")),
            },
            _ => Err(author_error(format!(
                "reference is not a {}",
                output.text()
            ))),
        }
    }

    fn position_reference(
        slots: &[MergeAuthorSlot],
        reference: &Reference,
    ) -> Result<MergeToken, StorageError> {
        match reference {
            Reference::External { token } => Ok(merge_token(token.clone())),
            Reference::Slot {
                slot,
                output: Output::Position,
            } => match Self::slot(slots, *slot)? {
                MergeAuthorSlot::Placement(placed) => Ok(placed.position_id.clone()),
                _ => Err(author_error("slot is not a placement")),
            },
            _ => Err(author_error("reference is not a placement")),
        }
    }

    fn plan_text_position(
        &mut self,
        container: Option<&MergeToken>,
        anchor: &Anchor,
        slots: &[MergeAuthorSlot],
    ) -> Result<MergeToken, StorageError> {
        match anchor {
            Anchor::Start => self.position_capture(container, None, 0, PositionAffinity::Left),
            Anchor::End => self.position_end(container, None, PositionKind::Text),
            Anchor::Before { r#ref } => self.position_relative_scalar(
                container,
                &self.scalar_reference(slots, r#ref.clone())?,
                PositionAffinity::Right,
            ),
            Anchor::After { r#ref } => self.position_relative_scalar(
                container,
                &self.scalar_reference(slots, r#ref.clone())?,
                PositionAffinity::Left,
            ),
        }
    }

    fn plan_position(
        &mut self,
        container: Option<&MergeToken>,
        parent: Option<&MergeToken>,
        anchor: &Anchor,
        slots: &[MergeAuthorSlot],
        kind: PositionKind,
    ) -> Result<MergeToken, StorageError> {
        match anchor {
            Anchor::Start => self.position_capture(container, parent, 0, PositionAffinity::Left),
            Anchor::End => self.position_end(container, parent, kind),
            Anchor::Before { r#ref } => self.position_relative_id(
                container,
                parent,
                kind,
                &Self::position_reference(slots, r#ref)?,
                PositionAffinity::Right,
            ),
            Anchor::After { r#ref } => self.position_relative_id(
                container,
                parent,
                kind,
                &Self::position_reference(slots, r#ref)?,
                PositionAffinity::Left,
            ),
        }
    }

    fn plan_value(slots: &[MergeAuthorSlot], value: Item) -> Result<MergeValue, StorageError> {
        Ok(match value {
            Item::Null => MergeValue::Null,
            Item::Boolean { value } => MergeValue::Boolean { value },
            Item::String { value } => MergeValue::String { value },
            Item::Integer { value } => MergeValue::Integer {
                value: value.to_string(),
            },
            Item::Float { value } => MergeValue::Float {
                bits: format!("{:016x}", float_bits(value)),
            },
            Item::Bytes { value } => MergeValue::Bytes {
                base64: base64::engine::general_purpose::STANDARD.encode(value),
            },
            Item::Container { kind, r#ref } => {
                let kind = container_kind(kind)?;
                match r#ref {
                    Reference::Slot {
                        slot,
                        output: Output::Container,
                    } => MergeValue::Container {
                        id: Self::container_slot(slots, slot)?,
                        kind,
                    },
                    Reference::External { token } => MergeValue::Container {
                        id: merge_token(token),
                        kind,
                    },
                    _ => return Err(author_error("container value needs a container reference")),
                }
            }
            Item::Array { items } => MergeValue::Array {
                items: items
                    .into_iter()
                    .map(|item| Self::plan_value(slots, item))
                    .collect::<Result<_, _>>()?,
            },
            Item::Object { entries } => MergeValue::Object {
                entries: entries
                    .into_iter()
                    .map(|entry| {
                        Ok(MergeObjectEntry {
                            key: entry.key,
                            value: Self::plan_value(slots, entry.value)?,
                        })
                    })
                    .collect::<Result<_, StorageError>>()?,
            },
        })
    }

    fn value(&self, value: MergeValue) -> Result<CanonicalValue, StorageError> {
        Ok(match value {
            MergeValue::Null => CanonicalValue::Null,
            MergeValue::Boolean { value } => CanonicalValue::Boolean { value },
            MergeValue::String { value } => CanonicalValue::String { value },
            MergeValue::Integer { value } => CanonicalValue::Integer { value },
            MergeValue::Float { bits } => CanonicalValue::Float { bits },
            MergeValue::Bytes { base64 } => CanonicalValue::Bytes { base64 },
            MergeValue::Container { id, kind } => {
                let container = self.container_id(&id)?;
                let value = self.inner.author.container_value(&container)?;
                let CanonicalValue::Container {
                    kind: actual_kind, ..
                } = value
                else {
                    unreachable!("container values retain their kind")
                };
                if actual_kind != kind {
                    return Err(author_error("container token kind mismatch"));
                }
                value
            }
            MergeValue::Array { items } => CanonicalValue::Array {
                items: items
                    .into_iter()
                    .map(|item| self.value(item))
                    .collect::<Result<_, _>>()?,
            },
            MergeValue::Object { entries } => {
                let mut entries = entries
                    .into_iter()
                    .map(|entry| {
                        Ok(ObjectEntry {
                            key: entry.key,
                            value: self.value(entry.value)?,
                        })
                    })
                    .collect::<Result<Vec<_>, StorageError>>()?;
                entries.sort_by(|left, right| left.key.as_bytes().cmp(right.key.as_bytes()));
                if entries.windows(2).any(|pair| pair[0].key == pair[1].key) {
                    return Err(author_error("object keys are duplicated"));
                }
                CanonicalValue::Object { entries }
            }
        })
    }

    fn checked_identity(
        &self,
        token: &MergeToken,
        kind: IdentityKind,
    ) -> Result<IdentityTokenValue, StorageError> {
        Ok(token.identity(self.scope, kind)?)
    }

    fn group_position(
        &self,
        token: &MergeToken,
        container: &PositionContainer,
        kind: PositionKind,
    ) -> Result<merge::GroupPosition, StorageError> {
        token.position(self.scope, container, kind)?;
        self.positions
            .get(&token.bytes)
            .cloned()
            .ok_or_else(|| author_error("position token belongs to another group"))
    }

    fn position_container(
        &self,
        token: Option<&MergeToken>,
    ) -> Result<PositionContainer, StorageError> {
        Ok(MergeToken::position_container(self.scope, token)?)
    }

    fn container_id(&self, token: &MergeToken) -> Result<merge::ContainerId, StorageError> {
        self.checked_identity(token, IdentityKind::Container)?
            .container_id()
            .map_err(author_error)
    }

    fn node_id(&self, token: &MergeToken) -> Result<merge::NodeId, StorageError> {
        self.checked_identity(token, IdentityKind::Node)?
            .node_id()
            .map_err(author_error)
    }

    fn element_id(&self, token: &MergeToken) -> Result<merge::ElementId, StorageError> {
        self.checked_identity(token, IdentityKind::Element)?
            .element_id()
            .map_err(author_error)
    }

    fn position_id(&self, token: &MergeToken) -> Result<merge::PositionId, StorageError> {
        self.checked_identity(token, IdentityKind::Position)?
            .position_id()
            .map_err(author_error)
    }

    fn scalar(&self, selector: &MergeScalarSelector) -> Result<merge::ScalarId, StorageError> {
        let operation_id = self
            .checked_identity(&selector.operation_id, IdentityKind::Operation)?
            .operation_id()
            .map_err(author_error)?;
        Ok(merge::ScalarId {
            operation_id,
            scalar_offset: selector.scalar_offset,
        })
    }

    fn operation_token(&self, operation: &merge::OperationId) -> Result<MergeToken, StorageError> {
        self.token(IdentityKind::Operation, operation)
    }

    fn token(
        &self,
        kind: IdentityKind,
        operation: &merge::OperationId,
    ) -> Result<MergeToken, StorageError> {
        identity_token(self.scope, kind, operation)
    }

    /// The placement a move produces: the moved element or node under its new position.
    fn moved(
        &self,
        id: MergeToken,
        operation: &merge::OperationId,
    ) -> Result<MergePlacement, StorageError> {
        Ok(MergePlacement {
            id,
            position_id: self.token(IdentityKind::Position, operation)?,
        })
    }

    /// The placement an insert produces: its identity, the operation, and the position are all
    /// spelled by the one operation, under three kinds.
    fn placement(
        &self,
        kind: IdentityKind,
        operation: &merge::OperationId,
    ) -> Result<MergePlacement, StorageError> {
        Ok(MergePlacement {
            id: self.token(kind, operation)?,
            position_id: self.token(IdentityKind::Position, operation)?,
        })
    }
}

#[cfg(feature = "testkit")]
pub(crate) fn group_token(
    scope: CausalScope,
    group: &merge::GroupId,
) -> Result<MergeToken, StorageError> {
    let bytes = merge::token::GroupTokenValue::new(scope.lineage_key, group)
        .encode()
        .map_err(author_error)?
        .to_vec();
    Ok(MergeToken {
        key: merge::token::GroupTokenValue::key(&bytes),
        bytes,
    })
}

pub(crate) fn identity_token(
    scope: CausalScope,
    kind: IdentityKind,
    operation: &merge::OperationId,
) -> Result<MergeToken, StorageError> {
    let bytes = IdentityTokenValue::new(scope.lineage_key, kind, operation)
        .encode()
        .map_err(author_error)?
        .to_vec();
    Ok(MergeToken {
        key: IdentityTokenValue::key(&bytes),
        bytes,
    })
}

fn author_error(error: impl std::fmt::Display) -> StorageError {
    StorageError::InvalidArgument(format!("merge field authoring refused: {error}"))
}

fn merge_token(token: Token) -> MergeToken {
    MergeToken {
        bytes: token.bytes,
        key: token.key,
    }
}

fn container_kind(kind: Kind) -> Result<ContainerKind, StorageError> {
    ContainerKind::decode(kind.text()).ok_or_else(|| author_error("unknown container kind"))
}

fn mark_affinity(affinity: &Affinity) -> TextMarkAffinity {
    let boundary = |boundary: &Boundary| match boundary {
        Boundary::Fixed => MarkBoundaryAffinity::Fixed,
        Boundary::Expand => MarkBoundaryAffinity::Expand,
    };
    TextMarkAffinity {
        start: boundary(&affinity.start),
        end: boundary(&affinity.end),
    }
}

/// A float's bits, every NaN the one NaN a value encodes.
fn float_bits(value: f64) -> u64 {
    if value.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        value.to_bits()
    }
}

fn scalar_offset(offset: u32) -> Result<u16, StorageError> {
    u16::try_from(offset).map_err(|_| author_error("scalar offset past its insert"))
}
