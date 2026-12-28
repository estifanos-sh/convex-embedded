//! docs/spec/sync/link.yaml, Driven

mod claims;
mod codec;
mod config;
pub mod driver;
#[expect(dead_code, reason = "docs/spec/sync/contracts.yaml, Identities")]
mod envelope;
mod error;
mod fields;
pub mod held;
mod json;
pub mod link;
mod protocol;
pub mod push;
mod queue;
mod reads;
mod release;
#[cfg(feature = "counters")]
pub mod restated;
pub mod stack;
mod store;
pub mod sync;
mod tick;
pub mod upload;

pub use claims::Claims;
pub use config::{ConvexClientHeader, DeploymentUrl, RemoteConfig};
pub use driver::clock::{Cause, Wake};
pub use driver::{
    AcceptedIdentity, ActionEnd, Answered, Card, CarriedAnswer, Carry, Command, Driver, Effect,
    Forward, Home, Input, KEYRING_READS, KeyringAnswer, KeyringAppend, KeyringAsks, KeyringCursor,
    KeyringRead, KeyringReads, KeyringRefusal, KeyringSource, KeyringWrite, Lent, Named,
    Operations, Output, Refusal, Ridden, Route, Sends, unfiled,
};
pub use error::{Behind, Halt, RemoteError, RemoteExit, Said};
pub use protocol::{ASK, PULLS};
pub use push::{Hosted, Removal, Reseal, RuntimeWireIdentity};
pub use sync::AuthenticationToken;
pub use tick::{
    ChangedRow, Paused, RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement,
    RemoteTick, RemoteWork, Retained, TickEvent,
};

/// docs/spec/sync/peers.yaml, Waited
#[cfg(feature = "counters")]
pub(crate) static HOLDERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/link.yaml, Counted; docs/spec/storage/ids.md, Behind
#[cfg(feature = "counters")]
pub(crate) static PLACES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(feature = "counters")]
thread_local! {
    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) static PLACED: std::cell::RefCell<(std::collections::BTreeSet<String>, u64)> =
        const { std::cell::RefCell::new((std::collections::BTreeSet::new(), 0)) };
}

#[cfg(feature = "counters")]
thread_local! {
    /// docs/spec/fields/log.yaml, Unlanded
    pub(crate) static KEYLESS: std::cell::RefCell<Keyless> = const {
        std::cell::RefCell::new(Keyless {
            entered: 0,
            ran: 0,
            retried: 0,
            unheard: 0,
            waits: false,
        })
    };
}

/// docs/spec/fields/log.yaml, Unlanded
#[cfg(feature = "counters")]
pub(crate) struct Keyless {
    pub(crate) entered: u64,
    pub(crate) ran: u64,
    pub(crate) retried: u64,
    pub(crate) unheard: u64,
    waits: bool,
}

/// docs/spec/fields/log.yaml, Unlanded
#[cfg(feature = "counters")]
pub(crate) fn keyless(held: bool) {
    KEYLESS.with_borrow_mut(|keyless| {
        if held && keyless.waits {
            keyless.retried += 1;
        }
        keyless.waits = held;
    });
}

/// docs/spec/fields/log.yaml, Unlanded
#[cfg(feature = "counters")]
pub(crate) fn keyless_sent() {
    KEYLESS.with_borrow_mut(|keyless| {
        if keyless.waits {
            keyless.unheard += 1;
        }
        keyless.waits = false;
    });
}

/// docs/spec/sync/remote.yaml, Transited
#[cfg(feature = "counters")]
pub(crate) fn reread(read: &str, name: &str) {
    PLACED.with_borrow_mut(|placed| {
        if !placed.0.insert(format!("{read} {name}")) {
            placed.1 += 1;
        }
    });
}

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/log.yaml, Prepared
#[cfg(feature = "counters")]
pub struct Argued {
    pub marked: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub argument: String,
    pub form: Forged,
}

#[cfg(feature = "counters")]
impl Argued {
    fn marks(&self, args: &value::Value) -> bool {
        args.get(&self.argument).and_then(value::Value::as_str) == Some(self.marked.as_str())
    }
}

/// docs/spec/runtime/dispatch.yaml, Harness
#[cfg(feature = "counters")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Forged {
    /// docs/spec/fields/log.yaml, Prepared
    Held,
    /// docs/spec/fields/lineage.yaml, Aliased
    Astray,
}

#[cfg(feature = "counters")]
thread_local! {
    /// docs/spec/runtime/dispatch.yaml, Harness
    pub static ARGUED: std::cell::RefCell<Vec<Argued>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/log.yaml, Prepared
#[cfg(feature = "counters")]
pub(crate) fn pried((args, counter): (&value::Value, u64)) -> RemoteResult<Vec<push::HeldEntry>> {
    ARGUED.with_borrow(|argued| {
        argued
            .iter()
            .filter(|forged| forged.marks(args))
            .map(|forged| {
                Ok(push::HeldEntry {
                    table: forged.table.clone(),
                    row_id: forged.row_id.clone(),
                    name: forged.field.clone(),
                    held: storage::reference(&forged.table, &forged.row_id, &forged.field),
                    counter: i64::try_from(counter).unwrap_or(i64::MAX),
                    argument: (forged.form == Forged::Held).then(|| forged.argument.clone()),
                    minted: Some((Vec::new(), held::Pair::default())),
                    emptied: false,
                    astray: forged.form == Forged::Astray,
                })
            })
            .collect()
    })
}

/// docs/spec/storage/ids.md, Behind
#[cfg(feature = "counters")]
pub(crate) static RESOLVED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/storage/ids.md, Behind
#[cfg(feature = "counters")]
pub(crate) struct Repeated {
    seen: Option<std::collections::BTreeSet<(String, String)>>,
    pub(crate) again: u64,
}

#[cfg(feature = "counters")]
thread_local! {
    /// docs/spec/storage/ids.md, Behind
    pub(crate) static REPEATED: std::cell::RefCell<Repeated> =
        const { std::cell::RefCell::new(Repeated { seen: None, again: 0 }) };
}

/// docs/spec/storage/ids.md, Behind
#[cfg(feature = "counters")]
pub(crate) struct Resolutions;

#[cfg(feature = "counters")]
impl Resolutions {
    /// docs/spec/storage/ids.md, Behind
    pub(crate) fn open() -> Self {
        REPEATED
            .with_borrow_mut(|repeated| repeated.seen = Some(std::collections::BTreeSet::new()));
        Self
    }

    /// docs/spec/storage/ids.md, Behind
    pub(crate) fn resolved(table: &str, text: &str) {
        REPEATED.with_borrow_mut(|repeated| {
            let again = repeated
                .seen
                .as_mut()
                .is_some_and(|seen| !seen.insert((table.to_owned(), text.to_owned())));
            if again {
                repeated.again += 1;
            }
        });
    }
}

#[cfg(feature = "counters")]
impl Drop for Resolutions {
    fn drop(&mut self) {
        REPEATED.with_borrow_mut(|repeated| repeated.seen = None);
    }
}

/// docs/spec/sync/link.yaml, Counted
#[cfg(feature = "counters")]
pub static HELD_VISITED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/fields/log.yaml, Matched
#[cfg(feature = "counters")]
pub(crate) static NAMES_COMPARED: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/remote.yaml, Transited
#[cfg(feature = "counters")]
pub(crate) static ASKS_COMPARED: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/pages.yaml, Fingerprint
#[cfg(feature = "counters")]
pub static UNRELEASED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/pages.yaml, Restated
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Subscribed {
    #[cfg(feature = "counters")]
    number: u64,
}

impl Subscribed {
    /// docs/spec/sync/pages.yaml, Restated
    pub(crate) fn open() -> Self {
        #[cfg(feature = "counters")]
        return restated::subscribed();
        #[cfg(not(feature = "counters"))]
        Self::default()
    }
}

/// docs/spec/sync/link.yaml, Counted
#[inline]
pub(crate) fn visit(count: usize) {
    #[cfg(feature = "counters")]
    HELD_VISITED.fetch_add(count as u64, std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(feature = "counters"))]
    let _ = count;
}

pub(crate) type ConvexArgs = ::value::Object;
pub type RemoteResult<T> = Result<T, RemoteError>;
