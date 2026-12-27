//! docs/engineering/shape.yaml, Filter

use value::{Limits, Object, Value};

use super::Refused;
use crate::data::within;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldPath(Vec<String>);

impl FieldPath {
    pub fn decode(path: &str) -> Result<Self, Refused> {
        Ok(Self(Self::spelled(path)?.map(str::to_owned).collect()))
    }

    /// docs/spec/runtime/dispatch.yaml, Expressed
    pub fn spelled(path: &str) -> Result<std::str::Split<'_, char>, Refused> {
        let trimmed = path.trim_matches('.');
        if trimmed.is_empty() {
            return Err(Refused::new(format!("Empty path {path}")));
        }
        for segment in trimmed.split('.') {
            Self::segment(segment)?;
        }
        Ok(trimmed.split('.'))
    }

    #[must_use]
    pub fn segments(&self) -> &[String] {
        &self.0
    }

    #[must_use]
    pub fn root(&self) -> &str {
        self.0.first().map_or_default(String::as_str)
    }

    #[must_use]
    pub fn within<'v>(&self, fields: &'v Object) -> Option<&'v Value> {
        within(fields, self.0.iter().map(String::as_str))
    }

    fn segment(name: &str) -> Result<(), Refused> {
        Self::field_name(name)?;
        Self::identifier(name)
    }

    fn field_name(name: &str) -> Result<(), Refused> {
        if name.starts_with('$') {
            return Err(Refused::new(format!(
                "Field name {name} starts with '$', which is reserved."
            )));
        }
        if let Some(c) = name.chars().find(|c| !c.is_ascii() || c.is_ascii_control()) {
            return Err(Refused::new(format!(
                "Field name {name} has invalid character {c:?}: Field names can only contain \
                 non-control ASCII characters"
            )));
        }
        if name.len() > Limits::FIELD_NAME_LENGTH {
            return Err(Refused::limit(format!(
                "Field name is too long ({} > maximum {})",
                name.len(),
                Limits::FIELD_NAME_LENGTH
            )));
        }
        Ok(())
    }

    fn identifier(name: &str) -> Result<(), Refused> {
        let mut chars = name.chars();
        let Some(first) = chars.next() else {
            return Err(Refused::new("Identifier cannot be empty".to_owned()));
        };
        if !first.is_ascii_alphabetic() && first != '_' {
            return Err(Refused::new(format!(
                "Invalid first character {first:?} in {name}: Identifiers must start with an \
                 alphabetic character or underscore"
            )));
        }
        if let Some(c) = chars.find(|c| !c.is_ascii_alphanumeric() && *c != '_') {
            return Err(Refused::new(format!(
                "Identifier {name} has invalid character {c:?}: Identifiers can only contain \
                 alphanumeric characters or underscores"
            )));
        }
        if name.len() > Limits::IDENTIFIER_LENGTH {
            return Err(Refused::new(format!(
                "Identifier is too long ({} > maximum {})",
                name.len(),
                Limits::IDENTIFIER_LENGTH
            )));
        }
        if name.chars().all(|c| c == '_') {
            return Err(Refused::new(format!(
                "Identifier {name} cannot have exclusively underscores"
            )));
        }
        Ok(())
    }
}
