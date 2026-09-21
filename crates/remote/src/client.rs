#![cfg(not(target_arch = "wasm32"))]

use std::{
    sync::{Arc, Mutex},
    thread::JoinHandle,
};

use crate::{
    config::RemoteConfig,
    driver::{RemoteDocPush, RemoteDriver, RemoteHandle, RemoteScope},
    store::{RemoteStore, SystemClock},
    transport::WebSocketTransport,
    upload::HttpRemoteUploader,
    RemoteError, RemoteResult, RemoteTick,
};

/// The native replication client: the resident actor on a thread of its own, addressed through
/// its command handle. The thread is joined once, by whichever caller first finds it finished.
#[derive(Clone)]
pub struct RemoteClient {
    handle: RemoteHandle,
    actor: Arc<Mutex<Option<JoinHandle<RemoteResult<()>>>>>,
}

impl RemoteClient {
    /// Start the native actor. `observe` sees every tick; `exit` sees the actor's terminal
    /// result once the driver returns.
    pub fn open<F, E>(
        config: RemoteConfig,
        store: impl RemoteStore + Send + 'static,
        observe: F,
        exit: E,
    ) -> RemoteResult<Self>
    where
        F: Fn(RemoteTick) + Send + 'static,
        E: Fn(Option<String>) + Send + 'static,
    {
        let uploader = HttpRemoteUploader::new(config.timing.operation_timeout);
        let driver = RemoteDriver::open(
            config,
            store,
            WebSocketTransport::default(),
            SystemClock::default(),
            uploader,
        );
        let handle = driver.handle();
        let actor = std::thread::Builder::new()
            .name("convex-embedded-remote".to_owned())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| RemoteError::Join(error.to_string()))?;
                let result = runtime.block_on(driver.run(observe));
                exit(result.as_ref().err().map(ToString::to_string));
                result
            })
            .map_err(|error| RemoteError::Join(error.to_string()))?;
        Ok(Self {
            handle,
            actor: Arc::new(Mutex::new(Some(actor))),
        })
    }

    pub async fn close(&self) -> RemoteResult<()> {
        let close_result = match self.handle.close().await {
            Err(RemoteError::Closed) => Ok(()),
            result => result,
        };
        let Some(actor) = lock(&self.actor).take() else {
            return close_result;
        };
        match actor.join() {
            Ok(result) => result?,
            Err(error) => return Err(RemoteError::Join(thread_panic(error.as_ref()))),
        }
        close_result
    }

    pub async fn pull(&self) -> RemoteResult<RemoteTick> {
        self.running()?.pull_once().await
    }

    pub async fn doc_push(&self) -> RemoteResult<RemoteDocPush> {
        self.running()?.doc_push().await
    }

    pub async fn scope_write(&self, scope: RemoteScope) -> RemoteResult<()> {
        self.running()?.scope_write(scope).await
    }

    pub async fn identity(&self) -> RemoteResult<String> {
        self.running()?.identity().await
    }

    /// The running actor's handle, or the error the actor exited with.
    fn running(&self) -> RemoteResult<&RemoteHandle> {
        let mut actor = lock(&self.actor);
        if !actor.as_ref().is_some_and(JoinHandle::is_finished) {
            return Ok(&self.handle);
        }
        match actor.take().map(JoinHandle::join) {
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
    use crate::{config::RemoteConfig, store::NativeStore};

    #[test]
    fn native_client_owns_its_runtime() {
        let path = storage::testkit::tmp_path("remote-owned-runtime.db");
        let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
        store.setup(&storage::testkit::schema()).unwrap();
        let client = RemoteClient::open(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            NativeStore::new(store),
            |_| {},
            |_| {},
        )
        .unwrap();

        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(client.close())
            .unwrap();
    }
}
