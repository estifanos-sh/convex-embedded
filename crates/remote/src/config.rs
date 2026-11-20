use std::str::FromStr;

use storage::CURRENT_WIRE_CONTRACT_ID;

use crate::push::RuntimeWireIdentity;

use crate::{RemoteError, RemoteResult, sync::UdfPath};

/// Reserved local partition key for unauthenticated data; non-hex so it never collides with a `hashValue` digest.
pub(crate) const EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY: &str = "unauthenticated";

#[derive(Debug, Clone)]
pub struct DeploymentUrl {
    sync: String,
    /// `http(s)://authority`: the deployment a push names.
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
        let authority = rest.trim_suffix('/');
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
        let authority = canonical(&http, authority)?;
        Ok(Self {
            sync: format!("{scheme}://{authority}/api/sync"),
            origin: format!("{http}://{authority}"),
        })
    }

    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }

    #[must_use]
    pub fn sync_url(&self) -> String {
        self.sync.clone()
    }
}

/// `authority` as a URL's origin spells it (the WHATWG URL standard's host and port): lowercase,
/// its port in decimal and none where it is the scheme's default, so every spelling of one
/// deployment names one origin.
fn canonical(http: &str, authority: &str) -> RemoteResult<String> {
    let authority = authority.to_ascii_lowercase();
    let Some((host, port)) = authority
        .rsplit_once(':')
        .filter(|(host, port)| !host.is_empty() && !port.contains(']'))
    else {
        return Ok(authority);
    };
    if port.is_empty() {
        return Ok(host.to_owned());
    }
    let port = port
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| port.parse::<u16>().ok())
        .flatten()
        .ok_or_else(|| {
            RemoteError::InvalidConfig(
                "deployment url port must be a number below 65536".to_owned(),
            )
        })?;
    Ok(match (http, port) {
        ("https", 443) | ("http", 80) => host.to_owned(),
        _ => format!("{host}:{port}"),
    })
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

pub struct RemoteConfig {
    pub deployment_url: DeploymentUrl,
    pub convex_client_header: ConvexClientHeader,
    /// The token provider the session authenticates with, which the host answers
    /// (`Effect::Auth`); none runs it unauthenticated.
    pub provider: Option<u32>,
    pub runtime: RuntimeWireIdentity,
}

impl RemoteConfig {
    #[must_use]
    pub fn new(deployment_url: DeploymentUrl) -> Self {
        Self {
            deployment_url,
            convex_client_header: ConvexClientHeader::default(),
            provider: None,
            runtime: RuntimeWireIdentity {
                schema_hash: "local".to_owned(),
                module_graph_hash: "local".to_owned(),
                contract_id: CURRENT_WIRE_CONTRACT_ID.to_owned(),
            },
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
