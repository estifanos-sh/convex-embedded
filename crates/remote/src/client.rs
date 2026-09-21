#![cfg(not(target_arch = "wasm32"))]

use std::sync::{Arc, Mutex};

use crate::{
    config::RemoteConfig,
    driver::{RemoteCommands, RemoteDocPush, RemoteDriver, RemoteHandle, RemoteScope},
    store::{NativeStore, RemoteStore, SystemClock},
    transport::WebSocketTransport,
    upload::HttpRemoteUploader,
    RemoteError, RemoteResult, RemoteTick,
};

/// The native replication client: the resident actor on a thread of its own, addressed through
/// its command handle.
#[derive(Clone)]
pub struct RemoteClient {
    state: Arc<Mutex<RemoteState>>,
}

enum RemoteState {
    NotStarted(Box<RemoteDriver>),
    Running {
        handle: RemoteHandle,
        join: Option<std::thread::JoinHandle<RemoteResult<()>>>,
    },
    Closed,
}

impl RemoteClient {
    pub fn open(config: RemoteConfig, store: Arc<storage::EmbeddedStore>) -> RemoteResult<Self> {
        Self::open_with_store(config, NativeStore::new(store))
    }

    pub fn open_with_store(
        config: RemoteConfig,
        store: impl RemoteStore + Send + 'static,
    ) -> RemoteResult<Self> {
        let uploader = HttpRemoteUploader::new(config.timing.operation_timeout);
        let driver = RemoteDriver::open(
            config,
            store,
            WebSocketTransport::default(),
            SystemClock::default(),
            uploader,
        );
        Ok(Self {
            state: Arc::new(Mutex::new(RemoteState::NotStarted(Box::new(driver)))),
        })
    }

    pub fn start(&self) -> RemoteResult<()> {
        self.start_with_observer(|_| {})
    }

    pub fn start_with_observer<F>(&self, observe: F) -> RemoteResult<()>
    where
        F: Fn(RemoteTick) + Send + 'static,
    {
        self.start_with_observer_and_exit(observe, |_| {})
    }

    /// Start the native actor and report its terminal result after the driver exits.
    pub fn start_with_observer_and_exit<F, E>(&self, observe: F, exit: E) -> RemoteResult<()>
    where
        F: Fn(RemoteTick) + Send + 'static,
        E: Fn(Option<String>) + Send + 'static,
    {
        let mut state = lock(&self.state);
        let driver = match std::mem::replace(&mut *state, RemoteState::Closed) {
            RemoteState::NotStarted(driver) => *driver,
            running @ RemoteState::Running { .. } => {
                *state = running;
                return Err(RemoteError::AlreadyStarted);
            }
            RemoteState::Closed => return Err(RemoteError::Closed),
        };
        let (handle, commands) = RemoteCommands::new();
        let join = std::thread::Builder::new()
            .name("convex-embedded-remote".to_owned())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| RemoteError::Join(error.to_string()))?;
                let result = runtime.block_on(driver.run(commands, observe));
                exit(result.as_ref().err().map(ToString::to_string));
                result
            })
            .map_err(|error| RemoteError::Join(error.to_string()))?;
        *state = RemoteState::Running {
            handle,
            join: Some(join),
        };
        Ok(())
    }

    pub async fn close(&self) -> RemoteResult<()> {
        let RemoteState::Running { handle, join } =
            std::mem::replace(&mut *lock(&self.state), RemoteState::Closed)
        else {
            return Ok(());
        };
        let close_result = match handle.close().await {
            Err(RemoteError::Closed) => Ok(()),
            result => result,
        };
        if let Some(join) = join {
            match join.join() {
                Ok(result) => result?,
                Err(error) => return Err(RemoteError::Join(thread_panic(error.as_ref()))),
            }
        }
        close_result
    }

    pub async fn pull(&self) -> RemoteResult<RemoteTick> {
        self.handle()?.pull_once().await
    }

    pub async fn doc_push(&self) -> RemoteResult<RemoteDocPush> {
        self.handle()?.doc_push().await
    }

    pub async fn scope_write(&self, scope: RemoteScope) -> RemoteResult<()> {
        self.handle()?.scope_write(scope).await
    }

    pub async fn identity(&self) -> RemoteResult<String> {
        self.handle()?.identity().await
    }

    /// The running actor's handle, or the error the actor exited with.
    fn handle(&self) -> RemoteResult<RemoteHandle> {
        let mut state = lock(&self.state);
        let RemoteState::Running { handle, join } = &mut *state else {
            return Err(match *state {
                RemoteState::NotStarted(_) => RemoteError::NotStarted,
                RemoteState::Running { .. } | RemoteState::Closed => RemoteError::Closed,
            });
        };
        if !join
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
        {
            return Ok(handle.clone());
        }
        let exited = join.take();
        *state = RemoteState::Closed;
        match exited.map(std::thread::JoinHandle::join) {
            Some(Ok(Ok(()))) | None => Err(RemoteError::Closed),
            Some(Ok(Err(error))) => Err(error),
            Some(Err(error)) => Err(RemoteError::Join(thread_panic(error.as_ref()))),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn thread_panic(error: &(dyn std::any::Any + Send)) -> String {
    error.downcast_ref::<&str>().map_or_else(
        || {
            error
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_else(|| "remote thread panicked".to_owned())
        },
        |message| (*message).to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::RemoteClient;
    use crate::config::RemoteConfig;

    #[test]
    fn native_client_owns_its_runtime() {
        let path = storage::testkit::tmp_path("remote-owned-runtime.db");
        let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap()).unwrap());
        store.setup(&storage::testkit::schema()).unwrap();
        let client = RemoteClient::open(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
        )
        .unwrap();

        client.start().unwrap();

        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(client.close())
            .unwrap();
    }
}
