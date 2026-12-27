//! docs/spec/storage/ids.md

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdMap {
    pub table: String,
    pub local_id: String,
    pub mapping: IdMappingContent,
    pub created_time: i64,
    pub updated_time: i64,
}

impl IdMap {
    #[must_use]
    pub fn convex_id(&self) -> Option<&str> {
        self.mapping.convex_id()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdMappingContent {
    Local,
    Mapped {
        convex_id: String,
    },
    /// docs/spec/storage/ids.md, Settled
    Placed {
        convex_id: String,
    },
    Deleted {
        convex_id: Option<String>,
    },
}

impl IdMappingContent {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Mapped { .. } => "mapped",
            Self::Placed { .. } => "placed",
            Self::Deleted { .. } => "deleted",
        }
    }

    #[must_use]
    pub fn decode(state: &str, convex_id: Option<String>) -> Option<Self> {
        match (state, convex_id) {
            ("local", None) => Some(Self::Local),
            ("mapped", Some(convex_id)) => Some(Self::Mapped { convex_id }),
            ("placed", Some(convex_id)) => Some(Self::Placed { convex_id }),
            ("deleted", convex_id) => Some(Self::Deleted { convex_id }),
            _ => None,
        }
    }

    #[must_use]
    pub fn hosted(&self) -> Option<&str> {
        self.convex_id()
            .filter(|_| !matches!(self, Self::Deleted { .. }))
    }

    #[must_use]
    pub(crate) fn convex_id(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Mapped { convex_id } | Self::Placed { convex_id } => Some(convex_id),
            Self::Deleted { convex_id } => convex_id.as_deref(),
        }
    }

    pub(crate) fn into_convex_id(self) -> Option<String> {
        match self {
            Self::Local => None,
            Self::Mapped { convex_id } | Self::Placed { convex_id } => Some(convex_id),
            Self::Deleted { convex_id } => convex_id,
        }
    }
}
