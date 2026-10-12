use super::{MergeField, MergeToken};
use crate::{MergeFieldKind, StorageError};
use merge::{
    checkpoint::CausalScope,
    engine::Engine,
    protocol::{Address, ContainerKind},
    token::{IdentityKind, IdentityTokenValue},
    OperationId, ScalarId,
};

#[derive(Clone)]
pub(crate) enum MergeReadContainer {
    Root { kind: ContainerKind },
    Dynamic { id: MergeToken, kind: ContainerKind },
}

/// A collaborative value as a read answers it: exact integers and float bits, and each published
/// container as the token a later read addresses it by.
#[derive(Clone, Debug, PartialEq)]
pub enum MergeValue {
    Null,
    Boolean { value: bool },
    String { value: String },
    Integer { value: String },
    Float { bits: String },
    Bytes { base64: String },
    Container { id: MergeToken, kind: ContainerKind },
    Array { items: Vec<Self> },
    Object { entries: Vec<MergeObjectEntry> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct MergeObjectEntry {
    pub key: String,
    pub value: MergeValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MergeReadScalarId {
    pub bytes: Vec<u8>,
    pub key: String,
    pub operation_id: MergeToken,
    pub scalar_offset: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MergeReadTextScalar {
    pub id: MergeReadScalarId,
    pub value: char,
}

/// One read of a collaborative field: the container it addresses and what it asks of it.
#[derive(Clone, Debug)]
pub struct MergeRead {
    pub kind: ContainerKind,
    /// The dynamic container read, by its token and the kind the token was minted for; `None`
    /// reads the field's root.
    pub reference: Option<(MergeToken, ContainerKind)>,
    pub method: MergeReadMethod,
}

/// What a read asks of its container.
#[derive(Clone, Debug)]
pub enum MergeReadMethod {
    /// The text scalar at a rank, spelled as unsigned decimal text.
    Locate(String),
    /// The mark keys a scalar inserted at a rank renders before any mark names it.
    Carried(String),
}

/// What one read answers.
#[derive(Clone, Debug, PartialEq)]
pub enum MergeReadAnswer {
    Scalar(Option<MergeReadTextScalar>),
    Keys(Vec<String>),
}

impl MergeRead {
    fn address(&self) -> Result<MergeReadContainer, StorageError> {
        Ok(match &self.reference {
            None => MergeReadContainer::Root { kind: self.kind },
            Some((id, kind)) if *kind == self.kind => MergeReadContainer::Dynamic {
                id: id.clone(),
                kind: self.kind,
            },
            Some(_) => return Err(read_error("container reference kind mismatch")),
        })
    }
}

pub(crate) struct MergeMaterializedReader<'a> {
    field: &'a MergeField,
    root_kind: MergeFieldKind,
    scope: CausalScope,
}

impl<'a> MergeMaterializedReader<'a> {
    pub(crate) fn new(
        field: &'a MergeField,
        root_kind: MergeFieldKind,
        scope: CausalScope,
    ) -> Self {
        Self {
            field,
            root_kind,
            scope,
        }
    }

    pub(crate) fn execute(&self, request: MergeRead) -> Result<MergeReadAnswer, StorageError> {
        let address = request.address()?;
        Ok(match (request.kind, request.method) {
            (ContainerKind::Text, MergeReadMethod::Locate(index)) => {
                let index = usize::try_from(capture_index(&index)?)
                    .map_err(|_| read_error("locate index is invalid"))?;
                MergeReadAnswer::Scalar(self.text_locate(&address, index)?)
            }
            (ContainerKind::Text, MergeReadMethod::Carried(index)) => {
                let index = usize::try_from(capture_index(&index)?)
                    .map_err(|_| read_error("carried index is invalid"))?;
                MergeReadAnswer::Keys(self.text_carried(&address, index)?)
            }
            (kind, method) => {
                return Err(read_error(format!("unsupported read {kind:?}.{method:?}")))
            }
        })
    }

    /// The scalar the text renders at `index`: what an edit anchors before or after to write
    /// there, whatever its indexes read by the time it lands.
    fn text_locate(
        &self,
        address: &MergeReadContainer,
        index: usize,
    ) -> Result<Option<MergeReadTextScalar>, StorageError> {
        let scalar = self.with_engine(|engine| {
            let container = self.resolve_kind(engine, address, ContainerKind::Text)?;
            engine
                .materialized()
                .text_scalar_at(container, index)
                .ok_or_else(|| read_error("text is not active"))
        })?;
        scalar.map(|scalar| self.text_scalar(&scalar)).transpose()
    }

    fn text_carried(
        &self,
        address: &MergeReadContainer,
        index: usize,
    ) -> Result<Vec<String>, StorageError> {
        self.with_engine(|engine| {
            let container = self.resolve_kind(engine, address, ContainerKind::Text)?;
            engine
                .materialized()
                .text_carried(container, index)
                .ok_or_else(|| read_error("text is not active"))
        })
    }

    fn with_engine<T>(
        &self,
        read: impl FnOnce(&Engine) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.field.with_materialized_engine(self.root_kind, read)
    }

    fn resolve(
        &self,
        engine: &Engine,
        address: &MergeReadContainer,
    ) -> Result<Address, StorageError> {
        let (container, kind) = match address {
            MergeReadContainer::Root { kind } => (Address::Root, *kind),
            MergeReadContainer::Dynamic { id, kind } => {
                let identity = self.checked_identity(id, IdentityKind::Container)?;
                let container = identity.container_id().map_err(read_error)?;
                (Address::Created(*container.operation()), *kind)
            }
        };
        match engine.container(container).kind() {
            None => Err(read_error("unknown container")),
            Some(found) if found != kind => Err(read_error("container kind mismatch")),
            Some(_) => Ok(container),
        }
    }

    fn resolve_kind(
        &self,
        engine: &Engine,
        address: &MergeReadContainer,
        expected: ContainerKind,
    ) -> Result<Address, StorageError> {
        let container = self.resolve(engine, address)?;
        if engine.container(container).kind() != Some(expected) {
            return Err(read_error("container kind mismatch"));
        }
        Ok(container)
    }

    fn checked_identity(
        &self,
        token: &MergeToken,
        kind: IdentityKind,
    ) -> Result<IdentityTokenValue, StorageError> {
        Ok(token.identity(self.scope, kind)?)
    }

    fn text_scalar(
        &self,
        scalar: &merge::engine::MaterializedTextScalar,
    ) -> Result<MergeReadTextScalar, StorageError> {
        Ok(MergeReadTextScalar {
            id: self.scalar_id(scalar.scalar_id)?,
            value: scalar.value,
        })
    }

    fn operation_token(&self, id: &OperationId) -> Result<MergeToken, StorageError> {
        self.token(IdentityKind::Operation, id)
    }

    fn token(&self, kind: IdentityKind, id: &OperationId) -> Result<MergeToken, StorageError> {
        super::identity_token(self.scope, kind, id)
    }

    fn scalar_id(&self, id: ScalarId) -> Result<MergeReadScalarId, StorageError> {
        let ScalarId {
            operation_id,
            scalar_offset,
        } = id;
        let operation_id = self.operation_token(&operation_id)?;
        Ok(MergeReadScalarId {
            bytes: IdentityTokenValue::scalar(&operation_id.bytes, scalar_offset)
                .map_err(read_error)?,
            key: IdentityTokenValue::scalar_key(&operation_id.bytes, scalar_offset)
                .map_err(read_error)?,
            operation_id,
            scalar_offset,
        })
    }
}

fn capture_index(value: &str) -> Result<u64, StorageError> {
    if value.is_empty()
        || (value.len() > 1 && value.starts_with('0'))
        || value.bytes().any(|byte| !byte.is_ascii_digit())
    {
        return Err(read_error(
            "position capture index is not canonical unsigned decimal",
        ));
    }
    value
        .parse::<u64>()
        .map_err(|_| read_error("position capture index is invalid"))
}

fn read_error(error: impl std::fmt::Display) -> StorageError {
    StorageError::Unsatisfiable(format!("merge materialized read refused: {error}"))
}
