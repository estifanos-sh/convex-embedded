use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use value::Value;

/// Who an auth token names: Convex derives an identity's `tokenIdentifier` from these two claims.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Subject {
    issuer: String,
    subject: String,
}

impl Subject {
    /// The `iss` and `sub` a JWT's payload claims, unverified, or `None` for anything else. Only
    /// the deployment verifies a token; the device reads these claims to recognise an identity it
    /// has already accepted, never to accept a new one.
    pub(crate) fn of(token: &str) -> Option<Self> {
        let payload = token.split('.').nth(1)?;
        let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
        let claims = storage::json::value(std::str::from_utf8(&bytes).ok()?).ok()?;
        Some(Self {
            issuer: claims.get("iss")?.as_str()?.to_owned(),
            subject: claims.get("sub")?.as_str()?.to_owned(),
        })
    }

    /// Whether `identity`, as the deployment accepted it, is this token's.
    pub(crate) fn names(&self, identity: &Value) -> bool {
        identity.get("issuer").and_then(Value::as_str) == Some(self.issuer.as_str())
            && identity.get("subject").and_then(Value::as_str) == Some(self.subject.as_str())
    }
}
