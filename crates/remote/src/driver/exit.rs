use std::future::poll_fn;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};
#[cfg(any(target_arch = "wasm32", feature = "testkit"))]
use std::{panic::PanicHookInfo, sync::Weak};

use futures_util::future::select;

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
    /// A panic that ended the actor, with where it was raised when the hook saw it.
    fn panic(payload: &(dyn std::any::Any + Send), location: Option<String>) -> Self {
        let reason = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic payload");
        let location = location.map(|at| format!(" at {at}")).unwrap_or_default();
        Self {
            code: "EMBEDDED_REPLICATION",
            message: format!("remote actor panicked: {reason}{location}"),
        }
    }

    /// The panic that unwound out of the actor's run loop.
    pub fn unwound(payload: &(dyn std::any::Any + Send)) -> Self {
        Self::panic(payload, None)
    }

    #[cfg(any(target_arch = "wasm32", feature = "testkit"))]
    fn trapped(info: &PanicHookInfo<'_>) -> Self {
        Self::panic(
            info.payload(),
            info.location()
                .map(|location| format!("{}:{}", location.file(), location.line())),
        )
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

/// The exit cell: how the actor ended, once it has, and whether its writer is still there.
struct Cell {
    state: Mutex<CellState>,
}

struct CellState {
    ended: Ended,
    written: bool,
    waiting: Vec<Waker>,
}

impl Cell {
    fn lock(&self) -> MutexGuard<'_, CellState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, ended: Ended, open: bool) {
        let mut state = self.lock();
        if ended.is_some() {
            state.ended = ended;
        }
        state.written |= !open;
        let waiting = std::mem::take(&mut state.waiting);
        drop(state);
        for waker in waiting {
            waker.wake();
        }
    }
}

/// The actor's end of its exit cell.
pub struct ExitSender {
    cell: Arc<Cell>,
    /// Whether a panic halts the actor's thread where it is raised, as wasm's abort does, rather
    /// than unwinding out of its run loop.
    #[cfg(any(target_arch = "wasm32", feature = "testkit"))]
    traps: bool,
}

impl ExitSender {
    #[must_use]
    pub fn new() -> (Self, RemoteEnd) {
        let cell = Arc::new(Cell {
            state: Mutex::new(CellState {
                ended: None,
                written: false,
                waiting: Vec::new(),
            }),
        });
        let exit = Self {
            cell: Arc::clone(&cell),
            #[cfg(any(target_arch = "wasm32", feature = "testkit"))]
            traps: cfg!(target_arch = "wasm32"),
        };
        (exit, RemoteEnd(cell))
    }

    /// A native test standing in for a wasm actor, whose panics trap instead of unwinding.
    #[cfg(feature = "testkit")]
    pub fn trapping(&mut self) {
        self.traps = true;
    }

    #[cfg(any(target_arch = "wasm32", feature = "testkit"))]
    #[must_use]
    pub const fn traps(&self) -> bool {
        self.traps
    }

    pub fn write(&self, ended: Result<(), RemoteExit>) {
        self.cell.write(Some(ended), true);
    }

    /// Publishes a panic on the calling thread as this actor's exit, for an actor that traps.
    ///
    /// In wasm a panic aborts: the thread traps where the panic is raised, with every channel it
    /// holds still open, and nothing unwinds to the run loop that would otherwise publish the exit.
    /// The panic hook runs before the trap, so it is the one place that can answer the trapped
    /// actor's callers and its run promise. Only a trapping actor installs it: where panics unwind,
    /// a panic caught inside the actor ends nothing, and the run loop publishes the one that
    /// escapes. The hook is process-wide, so it chains to the previous one and acts only on this
    /// thread; a `ThreadId` is never reused, and the weak cell lets a finished actor's layer do
    /// nothing.
    #[cfg(any(target_arch = "wasm32", feature = "testkit"))]
    pub fn watch_panics(&self) {
        let thread = std::thread::current().id();
        let exit: Weak<Cell> = Arc::downgrade(&self.cell);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().id() == thread {
                if let Some(exit) = exit.upgrade() {
                    exit.write(Some(Err(RemoteExit::trapped(info))), true);
                }
            }
            previous(info);
        }));
    }
}

impl Drop for ExitSender {
    fn drop(&mut self) {
        self.cell.write(None, false);
    }
}

/// Observes how a resident actor ends without holding its command stream open, so a host can
/// wait on the actor for its whole life without keeping it alive.
#[derive(Clone)]
pub struct RemoteEnd(Arc<Cell>);

impl RemoteEnd {
    /// Resolves once the actor has ended: `Ok` when it was closed, its terminal error otherwise.
    pub async fn finished(&self) -> RemoteResult<()> {
        self.published().await;
        self.read()
            .map_or(Ok(()), |exit| Err(RemoteError::Exited(exit)))
    }

    pub fn read(&self) -> Option<RemoteExit> {
        self.0.lock().ended.clone().and_then(Result::err)
    }

    /// Resolves once the actor has ended or its cell is gone.
    pub async fn published(&self) {
        poll_fn(|cx| {
            let mut state = self.0.lock();
            if state.ended.is_some() || state.written {
                return Poll::Ready(());
            }
            state.waiting.push(cx.waker().clone());
            Poll::Pending
        })
        .await;
    }

    /// Resolves once the actor has ended, by `closed` or by a published end, with its error.
    pub async fn error(&self, closed: impl std::future::Future<Output = ()>) -> RemoteError {
        let _ = select(pin!(closed), pin!(self.published())).await;
        self.read().map_or(RemoteError::Closed, RemoteError::Exited)
    }
}
