use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use value::Value;

/// docs/spec/runtime/kernel.yaml, Admitted
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Subject {
    issuer: String,
    subject: String,
}

impl Subject {
    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn of(token: &str) -> Option<Self> {
        let payload = token.split('.').nth(1)?;
        let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
        let claims = storage::json::value(std::str::from_utf8(&bytes).ok()?).ok()?;
        Some(Self {
            issuer: claims.get("iss")?.as_str()?.to_owned(),
            subject: claims.get("sub")?.as_str()?.to_owned(),
        })
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) const fn new(issuer: String, subject: String) -> Self {
        Self { issuer, subject }
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn decode(identity: &Value) -> Option<Self> {
        Some(Self {
            issuer: identity.get("issuer")?.as_str()?.to_owned(),
            subject: identity.get("subject")?.as_str()?.to_owned(),
        })
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn record(&self) -> (String, String) {
        (self.issuer.clone(), self.subject.clone())
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn names(&self, identity: &Value) -> bool {
        identity.get("issuer").and_then(Value::as_str) == Some(self.issuer.as_str())
            && identity.get("subject").and_then(Value::as_str) == Some(self.subject.as_str())
    }
}
