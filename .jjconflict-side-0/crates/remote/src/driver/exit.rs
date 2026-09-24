use std::{
    panic::PanicHookInfo,
    pin::pin,
    sync::{Arc, Weak},
};

use futures_util::future::select;
use tokio::sync::watch;

use crate::{RemoteError, RemoteResult};

/// How a resident actor ended: the registered code and the message of the error it returned or
/// the panic it raised.
///
/// The actor publishes it before its command stream closes, so a caller whose command the exit
/// dropped reads the actor's own error instead of a bare closed channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteExit {
    pub code: &'static str,
    pub message: String,
}

impl RemoteExit {
    fn panic(info: &PanicHookInfo<'_>) -> Self {
        let payload = info.payload();
        let reason = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic payload");
        let location = info
            .location()
            .map(|location| format!(" at {}:{}", location.file(), location.line()))
            .unwrap_or_default();
        Self {
            code: "EMBEDDED_REPLICATION",
            message: format!("remote actor panicked: {reason}{location}"),
        }
    }
}

impl From<&RemoteError> for RemoteExit {
    fn from(error: &RemoteError) -> Self {
        Self {
            code: error.code(),
            message: match error {
                RemoteError::Exited(exit) => exit.message.clone(),
                other => other.to_string(),
            },
        }
    }
}

/// What the exit cell holds: nothing while the actor runs, then how it ended.
type Ended = Option<Result<(), RemoteExit>>;

/// The actor's end of its exit cell.
pub(super) struct ExitSender(Arc<watch::Sender<Ended>>);

impl ExitSender {
    pub(super) fn new() -> (Self, RemoteEnd) {
        let (sender, receiver) = watch::channel(None);
        (Self(Arc::new(sender)), RemoteEnd(receiver))
    }

    pub(super) fn write(&self, ended: Result<(), RemoteExit>) {
        self.0.send_replace(Some(ended));
    }

    /// Publishes a panic on the calling thread as this actor's exit.
    ///
    /// A panic hook runs before the panic unwinds, and in wasm, where panics abort, before the
    /// thread traps with every channel it holds still open: without it a trapped actor leaves its
    /// callers and its run promise waiting forever. The hook is process-wide, so it chains to the
    /// previous one and acts only on this thread; a `ThreadId` is never reused, and the weak cell
    /// lets a finished actor's layer do nothing.
    pub(super) fn watch_panics(&self) {
        let thread = std::thread::current().id();
        let exit: Weak<watch::Sender<Ended>> = Arc::downgrade(&self.0);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().id() == thread {
                if let Some(exit) = exit.upgrade() {
                    exit.send_replace(Some(Err(RemoteExit::panic(info))));
                }
            }
            previous(info);
        }));
    }
}

/// Observes how a resident actor ends without holding its command stream open, so a host can
/// wait on the actor for its whole life without keeping it alive.
#[derive(Clone)]
pub struct RemoteEnd(watch::Receiver<Ended>);

impl RemoteEnd {
    /// Resolves once the actor has ended: `Ok` when it was closed, its terminal error otherwise.
    pub async fn finished(&self) -> RemoteResult<()> {
        self.published().await;
        self.read()
            .map_or(Ok(()), |exit| Err(RemoteError::Exited(exit)))
    }

    pub(super) fn read(&self) -> Option<RemoteExit> {
        self.0.borrow().clone().and_then(Result::err)
    }

    /// Resolves once the actor has ended or its cell is gone.
    pub(super) async fn published(&self) {
        let mut receiver = self.0.clone();
        receiver.wait_for(Option::is_some).await.ok();
    }

    /// Resolves once the actor has ended, by `closed` or by a published end, with its error.
    pub(super) async fn error(&self, closed: impl std::future::Future<Output = ()>) -> RemoteError {
        let _ = select(pin!(closed), pin!(self.published())).await;
        self.read().map_or(RemoteError::Closed, RemoteError::Exited)
    }
}
