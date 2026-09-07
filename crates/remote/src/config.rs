use std::{str::FromStr, sync::Arc, time::Duration};

use convex::base_client::AuthTokenFetcher;
use convex_sync_types::UdfPath;
use storage::{RuntimeWireIdentity, CURRENT_WIRE_CONTRACT_ID};

use crate::{RemoteError, RemoteResult};

/// Reserved local partition key for unauthenticated data; non-hex so it never collides with a `hashValue` digest.
pub const EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY: &str = "unauthenticated";

#[derive(Debug, Clone)]
pub struct DeploymentUrl {
    sync: String,
}

impl DeploymentUrl {
    /// Deliberately not `url::Url::parse`: `url` reaches idna's ICU tables, which cost ~70 KB in
    /// the browser wasm artifact for hosts that are always ASCII `*.convex.cloud`-shaped. This
    /// accepts exactly `http(s)://authority` with an optional trailing slash.
    pub fn parse(input: &str) -> RemoteResult<Self> {
        let Some((scheme, rest)) = input.split_once("://") else {
            return Err(RemoteError::InvalidConfig(
                "deployment url must include a host".to_owned(),
            ));
        };
        // URL schemes are case-insensitive, and `url::Url::parse` lowercased them before this
        // hand parser replaced it. Matching case-sensitively here would reject a deployment url
        // that used to work.
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "https" => "wss",
            "http" => "ws",
            other => {
                return Err(RemoteError::InvalidConfig(format!(
                    "unsupported deployment url scheme {other}"
                )));
            }
        };
        let authority = rest.strip_suffix('/').unwrap_or(rest);
        if authority.is_empty() {
            return Err(RemoteError::InvalidConfig(
                "deployment url must include a host".to_owned(),
            ));
        }
        if authority.contains(['/', '?', '#']) {
            return Err(RemoteError::InvalidConfig(
                "deployment url must not include path, query, or fragment".to_owned(),
            ));
        }
        if !authority
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'@' && byte != b'\\')
        {
            return Err(RemoteError::InvalidConfig(
                "deployment url host must be visible ASCII without credentials".to_owned(),
            ));
        }
        Ok(Self {
            sync: format!("{scheme}://{authority}/api/sync"),
        })
    }

    #[must_use]
    pub fn sync_url(&self) -> String {
        self.sync.clone()
    }
}

impl FromStr for DeploymentUrl {
    type Err = RemoteError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientId(String);

impl ClientId {
    pub fn new(value: impl Into<String>) -> RemoteResult<Self> {
        let value = value.into();
        if value.is_empty()
            || value
                .bytes()
                .any(|byte| !byte.is_ascii() || byte.is_ascii_control())
        {
            return Err(RemoteError::InvalidConfig(
                "client id must be non-empty visible ASCII".to_owned(),
            ));
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for ClientId {
    fn default() -> Self {
        Self("convex-embedded-rust".to_owned())
    }
}

#[derive(Debug, Clone)]
pub struct RemoteTiming {
    pub receive_timeout: Duration,
    pub operation_timeout: Duration,
}

impl Default for RemoteTiming {
    fn default() -> Self {
        Self {
            receive_timeout: Duration::from_millis(50),
            operation_timeout: Duration::from_secs(30),
        }
    }
}

#[derive(Default)]
pub enum RemoteAuth {
    #[default]
    None,
    Fetcher(Arc<AuthTokenFetcher>),
}

pub struct RemoteConfig {
    pub deployment_url: DeploymentUrl,
    pub client_id: ClientId,
    pub author_client_id: ClientId,
    pub auth: RemoteAuth,
    pub runtime: RuntimeWireIdentity,
    pub timing: RemoteTiming,
}

impl RemoteConfig {
    #[must_use]
    pub fn new(deployment_url: DeploymentUrl) -> Self {
        Self {
            deployment_url,
            client_id: ClientId::default(),
            author_client_id: ClientId::default(),
            auth: RemoteAuth::None,
            runtime: RuntimeWireIdentity {
                schema_hash: "local".to_owned(),
                module_graph_hash: "local".to_owned(),
                contract_id: CURRENT_WIRE_CONTRACT_ID.to_owned(),
            },
            timing: RemoteTiming::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFunction(UdfPath);

impl RemoteFunction {
    pub fn parse(input: &str) -> RemoteResult<Self> {
        input
            .parse()
            .map(Self)
            .map_err(|e| RemoteError::InvalidConfig(format!("invalid function path: {e}")))
    }

    #[must_use]
    pub fn into_udf_path(self) -> UdfPath {
        self.0
    }
}

impl FromStr for RemoteFunction {
    type Err = RemoteError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[cfg(test)]
mod tests {
    use super::{DeploymentUrl, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY};

    fn sync_of(input: &str) -> String {
        DeploymentUrl::parse(input)
            .unwrap_or_else(|error| panic!("{input} should parse: {error}"))
            .sync_url()
    }

    /// This grammar is hand-written rather than `url::Url::parse`, which cost ~107 KB of ICU
    /// tables in the browser artifact. Nothing else pins it, so a silent narrowing here would
    /// reject a deployment url that used to open and no other test would notice.
    #[test]
    fn parses_the_deployment_url_grammar_the_url_crate_accepted() {
        assert_eq!(
            sync_of("https://x.convex.cloud"),
            "wss://x.convex.cloud/api/sync"
        );
        assert_eq!(
            sync_of("http://x.convex.cloud"),
            "ws://x.convex.cloud/api/sync"
        );
        assert_eq!(
            sync_of("https://x.convex.cloud/"),
            "wss://x.convex.cloud/api/sync"
        );
        assert_eq!(
            sync_of("http://localhost:3210"),
            "ws://localhost:3210/api/sync"
        );
        assert_eq!(sync_of("http://[::1]:3210"), "ws://[::1]:3210/api/sync");
    }

    #[test]
    fn treats_the_scheme_as_case_insensitive() {
        for input in ["HTTPS://x.convex.cloud", "Https://x.convex.cloud"] {
            assert_eq!(sync_of(input), "wss://x.convex.cloud/api/sync");
        }
        assert_eq!(
            sync_of("HTTP://x.convex.cloud"),
            "ws://x.convex.cloud/api/sync"
        );
    }

    #[test]
    fn refuses_what_the_sync_url_cannot_carry() {
        for input in [
            "x.convex.cloud",
            "ftp://x.convex.cloud",
            "wss://x.convex.cloud",
            "https://",
            "https://x.convex.cloud/path",
            "https://x.convex.cloud?q=1",
            "https://x.convex.cloud#f",
            "https://user:pass@x.convex.cloud",
            "https://exämple.com",
        ] {
            assert!(
                DeploymentUrl::parse(input).is_err(),
                "{input} should be refused"
            );
        }
    }

    #[test]
    fn unauthenticated_identity_key_equals_packages_embedded_src_protocol_ts() {
        assert_eq!(EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY, "unauthenticated");
    }
}
