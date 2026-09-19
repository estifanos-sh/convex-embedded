use serde::{Deserialize, Serialize};

use super::MergeToken;

pub(crate) const REFUSAL_CAUSE_MESSAGE_MAX_SCALARS: usize = 512;
pub(crate) const REFUSAL_PAGE_MAX_ITEMS: usize = 64;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MergeGroupRejectionCode {
    IdentityConflict,
    StaleEpoch,
    LimitExceeded,
    DependencyRejected,
    DependencyExcluded,
    InvalidGroup,
    BundleRejected,
}

impl MergeGroupRejectionCode {
    #[must_use]
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::IdentityConflict => "identityConflict",
            Self::StaleEpoch => "staleEpoch",
            Self::LimitExceeded => "limitExceeded",
            Self::DependencyRejected => "dependencyRejected",
            Self::DependencyExcluded => "dependencyExcluded",
            Self::InvalidGroup => "invalidGroup",
            Self::BundleRejected => "bundleRejected",
        }
    }

    pub(crate) fn parse_wire(value: &str) -> Option<Self> {
        match value {
            "identityConflict" => Some(Self::IdentityConflict),
            "staleEpoch" => Some(Self::StaleEpoch),
            "limitExceeded" => Some(Self::LimitExceeded),
            "dependencyRejected" => Some(Self::DependencyRejected),
            "dependencyExcluded" => Some(Self::DependencyExcluded),
            "invalidGroup" => Some(Self::InvalidGroup),
            "bundleRejected" => Some(Self::BundleRejected),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MergeRecoveryCause {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeRejection {
    pub code: MergeGroupRejectionCode,
    pub cause: MergeRecoveryCause,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeRefusal {
    pub id: MergeToken,
    pub code: MergeGroupRejectionCode,
    pub cause: MergeRecoveryCause,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeRefusalPage {
    pub page: Vec<MergeRefusal>,
    pub is_done: bool,
    pub continue_cursor: String,
}
