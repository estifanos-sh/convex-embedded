use std::fmt;

/// Every failure of the engine itself, each with its lexicon code (docs/spec/errors/codes.yaml). What
/// an application's handler throws is not one: it settles its run as [`crate::Outcome::Threw`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptError {
    /// Bytes that are not a pack this engine reads: another format, or another `runtime` contract.
    Pack(String),
    /// The application's modules threw while they loaded, or named a module the pack lacks.
    Load(String),
    /// QuickJS could not allocate, or the bytes the port answered are not a value's encoding.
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
