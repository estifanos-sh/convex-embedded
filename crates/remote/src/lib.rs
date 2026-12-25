//! docs/spec/sync/link.yaml, Driven

mod chunk;
mod claims;
mod codec;
mod config;
pub mod driver;
mod error;
mod fields;
pub mod held;
mod json;
pub mod link;
pub mod page;
mod protocol;
pub mod pull;
pub mod push;
mod release;
pub mod stack;
mod store;
pub mod sync;
mod tick;
pub mod upload;

pub use claims::Claims;
pub use config::{ConvexClientHeader, DeploymentUrl, RemoteConfig};
#[cfg(feature = "counters")]
pub use driver::Unpinned;
pub use driver::clock::{Cause, Wake};
pub use driver::{
    AcceptedIdentity, ActionEnd, Answered, Card, CarriedAnswer, Carry, Command, Effect, Forward,
    Home, Input, KEYRING_READS, Key, KeyringAnswer, KeyringAppend, KeyringRead, KeyringReads,
    KeyringRefusal, KeyringSource, KeyringWrite, Lent, Named, Operations, Refusal, RemoteCursor,
    RemoteDriver, RemoteScope, RemoteSubscription, Ridden, Route, Sends, Turn, unfiled,
};
pub use error::{Behind, Halt, RemoteError, RemoteExit, Said};
pub use push::{Hosted, Reseal, RuntimeWireIdentity};
pub use sync::AuthenticationToken;
pub use tick::{
    ChangedRow, Paused, QueryRefusal, RemoteMutationCause, RemoteMutationOutcome,
    RemoteMutationSettlement, RemoteTick, RemoteWork, Retained, TickEvent, Wedged,
};

/// docs/spec/sync/link.yaml, Counted; docs/spec/storage/durability.md, Atomicity
#[cfg(feature = "counters")]
pub static CUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// docs/spec/sync/driver.yaml, Heard
#[cfg(feature = "counters")]
pub static SEEKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/pages.yaml, Lent
#[cfg(feature = "counters")]
pub static LENDERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/pages.yaml, Known, Lent
#[cfg(feature = "counters")]
pub static LOANED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/peers.yaml, Waited
#[cfg(feature = "counters")]
pub static HOLDERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/peers.yaml, Waited
#[cfg(feature = "counters")]
pub static STANDINGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/peers.yaml, Waited
#[cfg(feature = "counters")]
struct Projected(u64);

#[cfg(feature = "counters")]
impl Projected {
    fn open() -> Self {
        Self(storage::PROJECTED.load(std::sync::atomic::Ordering::Relaxed))
    }
}

#[cfg(feature = "counters")]
impl Drop for Projected {
    fn drop(&mut self) {
        let read = storage::PROJECTED.load(std::sync::atomic::Ordering::Relaxed) - self.0;
        STANDINGS.fetch_add(read, std::sync::atomic::Ordering::Relaxed);
    }
}

/// docs/spec/sync/driver.yaml, Heard
#[cfg(feature = "counters")]
pub static OBLIGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/remote.yaml, Opened
#[cfg(feature = "counters")]
pub static LATER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/link.yaml, Counted; docs/spec/storage/ids.md, Behind
#[cfg(feature = "counters")]
pub static PLACES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(feature = "counters")]
thread_local! {
    /// docs/spec/sync/remote.yaml, Transited
    pub static PLACED: std::cell::RefCell<(std::collections::BTreeSet<String>, u64)> =
        const { std::cell::RefCell::new((std::collections::BTreeSet::new(), 0)) };
}

#[cfg(feature = "counters")]
thread_local! {
    /// docs/spec/fields/log.yaml, Unlanded
    pub static KEYLESS: std::cell::RefCell<Keyless> = const {
        std::cell::RefCell::new(Keyless {
            entered: 0,
            ran: 0,
            retried: 0,
            unheard: 0,
            read: 0,
            waits: false,
        })
    };
}

/// docs/spec/fields/log.yaml, Unlanded
#[cfg(feature = "counters")]
pub struct Keyless {
    pub entered: u64,
    pub ran: u64,
    pub retried: u64,
    pub unheard: u64,
    /// docs/spec/sync/remote.yaml, Keyless
    pub read: u64,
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

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/log.yaml, Entrusted
#[cfg(feature = "counters")]
pub struct Argued {
    pub marked: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub argument: String,
    pub shown: bool,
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
    Row,
    /// docs/spec/fields/log.yaml, Entrusted
    Twin,
    /// docs/spec/mutations/admission.yaml, Writer
    Foreign,
    /// docs/spec/fields/log.yaml, Prepared
    Held,
    /// docs/spec/fields/lineage.yaml, Aliased
    Astray,
}

#[cfg(feature = "counters")]
impl Forged {
    const fn held(self) -> bool {
        matches!(self, Self::Held | Self::Astray)
    }
}

#[cfg(feature = "counters")]
thread_local! {
    /// docs/spec/runtime/dispatch.yaml, Harness
    pub static ARGUED: std::cell::RefCell<Vec<Argued>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/log.yaml, Entrusted
#[cfg(feature = "counters")]
pub(crate) fn argued(
    fields: &storage::Fields<'_>,
    writer: sequence::Writer,
    (args, counter): (&value::Value, u64),
    mut rows: Vec<push::FieldRow>,
) -> RemoteResult<Vec<push::FieldRow>> {
    let written = rows
        .first()
        .and_then(|row| sequence::fold::Row::decode(&row.row).ok());
    let row = match written {
        Some(written) => sequence::fold::Row {
            ops: Vec::new(),
            ..written
        },
        None => sequence::fold::Row {
            writer,
            counter: counter + 1,
            stamp: sequence::fold::PENDING,
            frontier: sequence::fold::Frontier::default(),
            ops: Vec::new(),
        },
    }
    .encode();
    ARGUED.with_borrow(|argued| {
        for forged in argued
            .iter()
            .filter(|forged| !forged.form.held() && forged.marks(args))
        {
            let grant = if forged.shown {
                fields.grant(&forged.table, &forged.row_id, &forged.field)?
            } else {
                None
            };
            let row = match (forged.form, sequence::fold::Row::decode(&row)) {
                (Forged::Foreign, Ok(mut own)) => {
                    if let Some(last) = own.writer.0.last_mut() {
                        *last ^= 1;
                    }
                    own.encode()
                }
                _ => row.clone(),
            };
            let named = |argument: Option<String>, grant| push::FieldRow {
                table: forged.table.clone(),
                row_id: forged.row_id.clone(),
                field: forged.field.clone(),
                row: row.clone(),
                grant,
                argument,
                delta: None,
                seed: None,
            };
            if forged.form == Forged::Twin {
                rows.push(named(None, None));
            }
            rows.push(named(Some(forged.argument.clone()), grant));
        }
        Ok(rows)
    })
}

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/log.yaml, Entrusted
#[cfg(feature = "counters")]
pub(crate) fn pried(
    fields: &storage::Fields<'_>,
    (args, counter): (&value::Value, u64),
) -> RemoteResult<Vec<push::HeldEntry>> {
    ARGUED.with_borrow(|argued| {
        argued
            .iter()
            .filter(|forged| forged.form.held() && forged.marks(args))
            .map(|forged| {
                Ok(push::HeldEntry {
                    grant: if forged.shown {
                        fields.read_grant(&forged.table, &forged.row_id, &forged.field)?
                    } else {
                        None
                    },
                    table: forged.table.clone(),
                    row_id: forged.row_id.clone(),
                    name: forged.field.clone(),
                    held: storage::reference(&forged.table, &forged.row_id, &forged.field),
                    counter: i64::try_from(counter).unwrap_or(i64::MAX),
                    argument: (forged.form == Forged::Held).then(|| forged.argument.clone()),
                    minted: Some((Vec::new(), held::Pair::default())),
                    emptied: false,
                })
            })
            .collect()
    })
}

/// docs/spec/runtime/dispatch.yaml, Harness
#[cfg(feature = "counters")]
pub(crate) fn prying(args: &value::Value) -> bool {
    ARGUED.with_borrow(|argued| {
        argued
            .iter()
            .any(|forged| forged.form.held() && forged.marks(args))
    })
}

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/lineage.yaml, Aliased
#[cfg(feature = "counters")]
pub(crate) fn astray(table: &str, name: &str, held: &str) -> bool {
    ARGUED.with_borrow(|argued| {
        argued.iter().any(|forged| {
            forged.form == Forged::Astray
                && forged.table == table
                && forged.field == name
                && storage::reference(&forged.table, &forged.row_id, &forged.field) == held
        })
    })
}

/// docs/spec/storage/ids.md, Behind
#[cfg(feature = "counters")]
pub static RESOLVED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/storage/ids.md, Behind
#[cfg(feature = "counters")]
pub struct Repeated {
    seen: Option<std::collections::BTreeSet<(String, String)>>,
    pub again: u64,
}

#[cfg(feature = "counters")]
thread_local! {
    /// docs/spec/storage/ids.md, Behind
    pub static REPEATED: std::cell::RefCell<Repeated> =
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

/// docs/spec/sync/remote.yaml, Tabled
#[cfg(feature = "counters")]
pub static POSTS_VISITED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/files/upload.yaml, Answer
#[cfg(feature = "counters")]
pub static ANSWERS_VISITED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/fields/log.yaml, Matched
#[cfg(feature = "counters")]
pub static NAMES_COMPARED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/remote.yaml, Transited
#[cfg(feature = "counters")]
pub static ASKS_COMPARED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/pages.yaml, Rewritten
#[cfg(feature = "counters")]
pub static UNPRINTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/pages.yaml, Fingerprint
#[cfg(feature = "counters")]
pub static UNRELEASED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/pages.yaml, Restated
#[cfg(feature = "counters")]
pub static WEIGHED: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// docs/spec/sync/pages.yaml, Restated
#[inline]
pub(crate) fn weighed(held: usize, lacked: usize) {
    #[cfg(feature = "counters")]
    for (counter, bytes) in WEIGHED.iter().zip([held, lacked]) {
        counter.fetch_add(bytes as u64, std::sync::atomic::Ordering::Relaxed);
    }
    #[cfg(not(feature = "counters"))]
    let _ = (held, lacked);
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
