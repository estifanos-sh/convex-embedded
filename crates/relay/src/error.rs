/// Why the relay stopped: its arguments, the deployment it could not reach, or the server.
#[derive(Debug)]
pub(crate) enum Error {
    Usage,
    Convex(String),
    Spawn(String),
}

impl Error {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn usage() -> Self {
        Self::Usage
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn convex(message: &str) -> Self {
        Self::Convex(message.to_owned())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn spawn(message: &str) -> Self {
        Self::Spawn(message.to_owned())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usage => f.write_str(
                "usage: convex-embedded-relay <deployment url> <bind address> <relay url>...",
            ),
            Self::Convex(message) => write!(f, "the deployment: {message}"),
            Self::Spawn(message) => write!(f, "the relay server: {message}"),
        }
    }
}
