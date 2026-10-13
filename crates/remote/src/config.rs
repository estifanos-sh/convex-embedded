use std::{str::FromStr, sync::Arc, time::Duration};

use futures_util::future::BoxFuture;
use storage::CURRENT_WIRE_CONTRACT_ID;

use crate::push::RuntimeWireIdentity;

use crate::{
    sync::{AuthenticationToken, UdfPath},
    RemoteError, RemoteResult,
};

/// Reserved local partition key for unauthenticated data; non-hex so it never collides with a `hashValue` digest.
pub(crate) const EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY: &str = "unauthenticated";

#[derive(Debug, Clone)]
pub struct DeploymentUrl {
    sync: String,
    /// `http(s)://authority`: the deployment a replica's writer is derived under (§2.1), and a
    /// push names.
    origin: String,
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
        // URL schemes are case-insensitive, so normalize before dispatch.
        let http = scheme.to_ascii_lowercase();
        let scheme = match http.as_str() {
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
            origin: format!("{http}://{authority}"),
        })
    }

    #[must_use]
    pub(crate) fn origin(&self) -> &str {
        &self.origin
    }

    #[must_use]
    pub(crate) fn sync_url(&self) -> String {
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
pub struct ConvexClientHeader(String);

impl ConvexClientHeader {
    pub fn new(value: impl Into<String>) -> RemoteResult<Self> {
        let value = value.into();
        if value.is_empty()
            || value
                .bytes()
                .any(|byte| !byte.is_ascii() || byte.is_ascii_control())
        {
            return Err(RemoteError::InvalidConfig(
                "Convex client header must be non-empty visible ASCII".to_owned(),
            ));
        }
        Ok(Self(value))
    }
}

impl AsRef<str> for ConvexClientHeader {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Default for ConvexClientHeader {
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

/// Fetches the session's auth token; `true` asks for a fresh one rather than a cached one, as a
/// reconnect does.
pub type AuthTokenFetcher =
    Box<dyn Fn(bool) -> BoxFuture<'static, RemoteResult<AuthenticationToken>> + Send + Sync>;

#[derive(Default)]
pub enum RemoteAuth {
    #[default]
    None,
    Fetcher(Arc<AuthTokenFetcher>),
}

pub struct RemoteConfig {
    pub deployment_url: DeploymentUrl,
    pub convex_client_header: ConvexClientHeader,
    pub auth: RemoteAuth,
    pub runtime: RuntimeWireIdentity,
    pub timing: RemoteTiming,
    /// Whether the replica watches each page it holds as a query subscription, which the
    /// deployment keeps current with no fan; one that does not is kept current by its inbox.
    pub watch: bool,
}

impl RemoteConfig {
    #[must_use]
    pub fn new(deployment_url: DeploymentUrl) -> Self {
        Self {
            deployment_url,
            convex_client_header: ConvexClientHeader::default(),
            auth: RemoteAuth::None,
            runtime: RuntimeWireIdentity {
                schema_hash: "local".to_owned(),
                module_graph_hash: "local".to_owned(),
                contract_id: CURRENT_WIRE_CONTRACT_ID.to_owned(),
            },
            timing: RemoteTiming::default(),
            watch: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteFunction(UdfPath);

impl RemoteFunction {
    pub(crate) fn parse(input: &str) -> RemoteResult<Self> {
        input.parse().map(Self)
    }

    #[must_use]
    pub(crate) fn into_udf_path(self) -> UdfPath {
        self.0
    }
}

impl FromStr for RemoteFunction {
    type Err = RemoteError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}
