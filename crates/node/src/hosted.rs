//! docs/spec/runtime/addon.yaml, Hosted
#![expect(
    clippy::needless_pass_by_value,
    reason = "docs/spec/runtime/addon.yaml, Hosted"
)]

use binding::{Failure, Reply};
use host::{Answer, Once, Performer, Settled, Turn};
use napi::bindgen_prelude::{Object, ToNapiValue, Uint8Array};
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi::{Env, Status};
use napi_derive::napi;

/// docs/spec/runtime/addon.yaml, Hosted
type Effects = ThreadsafeFunction<Uint8Array, (), Uint8Array, Status, false, true>;

type Resolve<T> = Box<dyn FnOnce(Env) -> napi::Result<T> + Send>;

/// docs/spec/runtime/addon.yaml, Hosted
#[napi(js_name = "Host")]
pub struct Hosted {
    named: host::Host,
}

#[napi]
impl Hosted {
    /// docs/spec/runtime/addon.yaml, Hosted, Keyed
    #[napi]
    pub fn open(
        env: &Env,
        path: String,
        selector_key: Option<String>,
        identity_key: Option<String>,
        key: Uint8Array,
        effects: Effects,
    ) -> napi::Result<Object<'_>> {
        let (opened, promise) = settled::<Self>(env)?;
        let key = <[u8; 32]>::try_from(&*key).map_err(|_| {
            failed(&Failure::from(storage::StorageError::InvalidArgument(
                "open requires the store's 32-byte key".to_owned(),
            )))
        })?;
        let opened = Once::new(
            Box::new(move |result: Result<host::Host, Failure>| {
                opened.send(result.map(|named| Self { named }));
            }),
            closed,
        );
        host::Host::open(
            path,
            selector_key,
            identity_key,
            key,
            Box::new(Turned { effects }),
            opened,
        );
        Ok(promise)
    }

    /// docs/spec/runtime/host.yaml, Apart
    #[napi]
    pub fn delete(env: &Env, path: String) -> napi::Result<Object<'_>> {
        let (deleted, promise) = settled::<()>(env)?;
        host::delete(path, deleted);
        Ok(promise)
    }

    /// docs/spec/runtime/host.yaml, Numbered
    #[napi]
    pub fn call<'env>(
        &self,
        env: &'env Env,
        request: Uint8Array,
        tail: Option<Uint8Array>,
    ) -> napi::Result<Object<'env>> {
        let (deferred, promise) = env.create_deferred::<Uint8Array, Resolve<Uint8Array>>()?;
        let answer = Answer::new(Box::new(move |reply| {
            deferred.resolve(Box::new(move |_| Ok(Uint8Array::from(reply.join()))));
        }));
        match &tail {
            Some(tail) => self.named.call(&[&*request, &**tail].concat(), answer),
            None => self.named.call(&request, answer),
        }
        Ok(promise)
    }

    /// docs/spec/runtime/host.yaml, Numbered
    #[napi]
    pub fn give(&self, inputs: Uint8Array) -> napi::Result<u32> {
        self.named
            .give_encoded(&inputs)
            .map_err(|failure| failed(&failure))
    }

    /// docs/spec/runtime/host.yaml, Closed
    #[napi]
    pub fn close<'env>(&self, env: &'env Env) -> napi::Result<Object<'env>> {
        let (stopped, promise) = settled::<()>(env)?;
        self.named.close(stopped);
        Ok(promise)
    }
}

/// docs/spec/runtime/addon.yaml, Hosted; docs/spec/runtime/host.yaml, Performed
struct Turned {
    effects: Effects,
}

impl Performer for Turned {
    fn perform(&mut self, turn: Turn) -> Result<(), Failure> {
        if let Some(reply) = turn.reply() {
            self.effects.call(
                Uint8Array::from(reply),
                ThreadsafeFunctionCallMode::NonBlocking,
            );
        }
        Ok(())
    }

    fn failed(&mut self, failure: &Failure) {
        self.effects.call(
            Uint8Array::from(Reply::failed(failure)),
            ThreadsafeFunctionCallMode::NonBlocking,
        );
    }
}

/// docs/spec/runtime/host.yaml, Settled
fn settled<T: ToNapiValue + Send + 'static>(env: &Env) -> napi::Result<(Settled<T>, Object<'_>)> {
    let (deferred, promise) = env.create_deferred::<T, Resolve<T>>()?;
    let settle = Once::new(
        Box::new(move |result: Result<T, Failure>| match result {
            Ok(value) => deferred.resolve(Box::new(move |_| Ok(value))),
            Err(failure) => deferred.reject(failed(&failure)),
        }),
        closed,
    );
    Ok((settle, promise))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn closed<T>() -> Result<T, Failure> {
    Err(Failure::from(storage::StorageError::Closed))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(failure: &Failure) -> napi::Error {
    napi::Error::from_reason(failure.bridge())
}
