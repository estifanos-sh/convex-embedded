use std::fmt;

/// docs/spec/runtime/engine.yaml, Failures
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptError {
    /// docs/spec/runtime/engine.yaml, Failures
    Pack(String),
    /// docs/spec/runtime/engine.yaml, Failures
    Load(String),
    /// docs/spec/runtime/engine.yaml, Failures
    Engine(String),
}

impl ScriptError {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Pack(_) | Self::Load(_) => "EMBEDDED_DEFINITION",
            Self::Engine(_) => "EMBEDDED_INVARIANT",
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn pack(message: &str) -> Self {
        Self::Pack(message.to_owned())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn load(message: String) -> Self {
        Self::Load(message)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn engine(message: &str) -> Self {
        Self::Engine(message.to_owned())
    }
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, message) = match self {
            Self::Pack(message) => ("pack", message),
            Self::Load(message) => ("load", message),
            Self::Engine(message) => ("engine", message),
        };
        write!(f, "{}: script {kind}: {message}", self.code())
    }
}

impl std::error::Error for ScriptError {}
