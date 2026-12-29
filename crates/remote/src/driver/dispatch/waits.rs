//! docs/spec/sync/remote.yaml, Batched

use std::collections::{BTreeSet, VecDeque};

use sequence::Writer;
use storage::{Locus, handles};
use value::QueryKey;

use super::ids::Resolved;
use crate::{
    RemoteResult,
    driver::{keyrings::Borne, reads::Reads, reads::Seat},
    push::{PushEnvelope, Removal, Reseal},
};

/// docs/spec/sync/remote.yaml, Turn
#[derive(PartialEq, Eq)]
pub(in crate::driver) enum Heard {
    Moved,
    Rebound,
    Mapped,
    Appended,
    Shared,
    Barred,
    Fenced,
    Held,
    Paged,
    Resealed,
    Answered,
}

/// docs/spec/sync/remote.yaml, Batched
#[cfg_attr(feature = "counters", derive(Debug))]
pub(in crate::driver) enum On {
    /// docs/spec/sync/remote.yaml, Turn
    Commit,
    /// docs/spec/files/upload.yaml, Bind
    Upload,
    /// docs/spec/sync/keys.yaml, Withheld
    Sender,
    /// docs/spec/sync/peers.yaml, Return
    #[expect(dead_code, reason = "docs/spec/runtime/dispatch.yaml, Harness")]
    Placed { writer: Writer, counter: u64 },
    /// docs/spec/mutations/online.yaml, Barrier
    Barrier,
    /// docs/spec/sync/keys.yaml, Resealed
    Reseal { named: Vec<Reseal> },
    /// docs/spec/sync/keys.yaml, Told
    Told { removals: Vec<Removal> },
    /// docs/spec/storage/durability.md, Sent
    Fence,
    /// docs/spec/sync/remote.yaml, Keyless
    Keys {
        field: String,
        row: Seat,
        /// docs/spec/patterns.yaml, Held
        filed: String,
        unkeyed: bool,
    },
    /// docs/spec/sync/peers.yaml, Waited
    Shown(Unanswered),
}

impl On {
    /// docs/spec/sync/remote.yaml, Turn
    pub(in crate::driver) fn ends(&self, heard: &Heard) -> bool {
        matches!(
            (self, heard),
            (_, Heard::Rebound)
                | (Self::Commit, Heard::Moved)
                | (Self::Upload, Heard::Mapped)
                | (Self::Sender, Heard::Appended)
                | (Self::Placed { .. }, Heard::Shared)
                | (Self::Barrier, Heard::Barred)
                | (Self::Fence, Heard::Fenced)
                | (Self::Keys { .. }, Heard::Held)
                | (Self::Shown(_), Heard::Paged)
                | (Self::Reseal { .. }, Heard::Resealed)
                | (Self::Told { .. }, Heard::Answered)
        )
    }
}

/// docs/spec/sync/peers.yaml, Waited
#[cfg_attr(feature = "counters", derive(Debug))]
struct Shown {
    table: String,
    id: String,
    pages: Vec<QueryKey>,
    asleep: Vec<QueryKey>,
}

impl Shown {
    fn owed(&mut self, reads: &Reads) -> bool {
        for _ in 0..2 {
            while let Some(page) = self.pages.pop() {
                match reads.switched(page) {
                    Some(false) => {
                        self.pages.push(page);
                        return true;
                    }
                    None => self.asleep.push(page),
                    Some(true) => {}
                }
            }
            std::mem::swap(&mut self.pages, &mut self.asleep);
        }
        false
    }
}

/// docs/spec/sync/peers.yaml, Waited
#[derive(Default)]
#[cfg_attr(feature = "counters", derive(Debug))]
pub(in crate::driver) struct Unanswered {
    rows: VecDeque<Shown>,
}

impl Unanswered {
    pub(super) fn read(
        store: &storage::Step<'_>,
        shown: Vec<(String, String)>,
    ) -> RemoteResult<Self> {
        let mut rows = VecDeque::with_capacity(shown.len());
        for (table, id) in shown {
            let pages = match store.ids().within(&table, &id)? {
                Some(doc) => store.held().disclosers(doc)?,
                None => Vec::new(),
            };
            #[cfg(feature = "counters")]
            crate::HOLDERS.fetch_add(pages.len() as u64, std::sync::atomic::Ordering::Relaxed);
            rows.push_front(Shown {
                table,
                id,
                pages,
                asleep: Vec::new(),
            });
        }
        Ok(Self { rows })
    }

    pub(super) fn stands(
        &mut self,
        store: &storage::Step<'_>,
        reads: &Reads,
    ) -> RemoteResult<bool> {
        for _ in 0..self.rows.len() {
            let Some(row) = self.rows.front_mut() else {
                break;
            };
            if row.owed(reads) && store.rooms().foreign(&row.table, &row.id)? {
                return Ok(true);
            }
            if let Some(row) = self.rows.pop_front()
                && !row.pages.is_empty()
            {
                self.rows.push_back(row);
            }
        }
        Ok(false)
    }
}

/// docs/spec/sync/keys.yaml, Withheld
pub fn unfiled(
    store: &storage::Step<'_>,
    handles: &BTreeSet<[u8; seal::HANDLE]>,
) -> Result<Vec<([u8; 32], storage::SenderState)>, storage::StorageError> {
    let principal = store.identity().key();
    let mut roots = Vec::new();
    for handle in handles {
        #[cfg(feature = "counters")]
        let _read = storage::Phase::enter("dispatch: ordered read");
        let handle = ::value::Hex::encode(handle);
        roots.extend(store.keyrings().unsent_roots(&principal, &handle)?);
    }
    Ok(roots)
}

/// docs/spec/sync/keys.yaml, Withheld, Stubbed
pub(super) enum Order {
    Free,
    Held,
    Refused,
}

impl Order {
    /// docs/spec/sync/keys.yaml, Withheld, Borne
    pub(super) fn read(
        store: &storage::Step<'_>,
        borne: &Borne,
        envelope: &PushEnvelope,
        files: &BTreeSet<String>,
    ) -> RemoteResult<Self> {
        let mut heads = Vec::new();
        let principal = store.identity().key();
        let owing = !files.is_empty() && {
            #[cfg(feature = "counters")]
            let _read = storage::Phase::enter("dispatch: ordered read");
            store.keyrings().unsent_any(&principal)?
        };
        for file in files.iter().filter(|_| owing) {
            #[cfg(feature = "counters")]
            let _read = storage::Phase::enter("dispatch: ordered read");
            let hosted = Resolved::new(store).named(file)?.and_then(Locus::hosted);
            heads.extend(
                store
                    .files()
                    .sealed_head(hosted.as_deref().unwrap_or(file))?,
            );
        }
        let handles = handles(&envelope.args, &envelope.sealed, &heads);
        if handles.is_empty() {
            return Ok(Self::Free);
        }
        let carried = borne.roots(&envelope.inserts);
        let mut order = Self::Free;
        for (root, standing) in unfiled(store, &handles)? {
            match standing {
                storage::SenderState::Refused => return Ok(Self::Refused),
                storage::SenderState::Unanswered if !carried.contains(&root) => {
                    order = Self::Held;
                }
                storage::SenderState::Unanswered => {}
            }
        }
        Ok(order)
    }
}
