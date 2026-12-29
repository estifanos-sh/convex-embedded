//! docs/spec/storage/layout.md, Tables

use super::Keys;
use super::record::Record;
use super::table::Table;
use crate::error::StorageError;
use crate::store::Sent;

pub(crate) const ACTIVE_GENERATION_KEY: &str = "active_generation";
pub(crate) const NEXT_GENERATION_KEY: &str = "next_generation";
pub(crate) const ACTIVE_CONTRACT_KEY: &str = "active_contract";
pub(crate) const CANDIDATE_GENERATION_KEY: &str = "candidate_generation";
pub(crate) const CANDIDATE_SOURCE_KEY: &str = "candidate_source";
pub(crate) const CANDIDATE_CONTRACT_KEY: &str = "candidate_contract";
pub(crate) const CANDIDATE_COPY_STATE_KEY: &str = "candidate_copy_state";
pub(crate) const CANDIDATE_MATERIALIZE_STATE_KEY: &str = "candidate_materialize_state";
pub(crate) const CANDIDATE_FINALIZE_STATE_KEY: &str = "candidate_finalize_state";
pub(crate) const CANDIDATE_COPY_CURSOR_KEY: &str = "candidate_copy_cursor";
pub(crate) const CANDIDATE_MATERIALIZE_CURSOR_KEY: &str = "candidate_materialize_cursor";
pub(crate) const CANDIDATE_CHECK_CURSOR_KEY: &str = "candidate_check_cursor";
pub(crate) const CANDIDATE_QUEUE_POLICY_STATE_KEY: &str = "candidate_queue_policy_state";
pub(crate) const CANDIDATE_QUEUE_POLICY_CURSOR_KEY: &str = "candidate_queue_policy_cursor";
pub(crate) const CANDIDATE_DELETE_STATE_KEY: &str = "candidate_delete_state";
pub(crate) const DELETED_GENERATIONS_KEY: &str = "deleted_generations";
pub(crate) const COMMIT_TS_FLOOR_KEY: &str = "commit_ts_floor_ns";
pub(crate) const LEADER_FENCE_KEY: &str = "leader_fence";
pub(crate) const DEPLOYMENT_KEY: &str = "deployment";
pub(crate) const EPOCH_KEY: &str = "epoch";
/// docs/spec/storage/durability.md, Marker
pub(crate) const SENT_KEY: &str = "sends";
/// docs/spec/storage/durability.md, Marker
pub(crate) const LIFT_KEY: &str = "lift";
/// docs/spec/sync/peers.yaml, Forked
pub(crate) const FLOOR_KEY: &str = "floor";
/// docs/spec/storage/outbox.md, Keep
pub(crate) const TOOK_KEY: &str = "took";

/// docs/spec/storage/outbox.md, Keep
#[derive(Clone, Copy)]
pub(crate) struct Took {
    pub(crate) file: [u8; 16],
    pub(crate) layout: [u8; 32],
    pub(crate) place: u64,
    pub(crate) sent: Sent,
}

impl Took {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
        out.extend_from_slice(&self.file);
        out.extend_from_slice(&self.layout);
        out.extend_from_slice(&self.place.to_be_bytes());
        out.extend_from_slice(&self.sent.sends.to_be_bytes());
        out.extend_from_slice(&self.sent.lift.to_be_bytes());
        out
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let read = || -> Option<Self> {
            let (file, rest) = bytes.split_first_chunk::<16>()?;
            let (layout, rest) = rest.split_first_chunk::<32>()?;
            let (place, rest) = rest.split_first_chunk::<8>()?;
            let (sends, rest) = rest.split_first_chunk::<4>()?;
            let (lift, _) = rest.split_first_chunk::<4>()?;
            Some(Self {
                file: *file,
                layout: *layout,
                place: u64::from_be_bytes(*place),
                sent: Sent {
                    sends: u32::from_be_bytes(*sends),
                    lift: u32::from_be_bytes(*lift),
                },
            })
        };
        read().ok_or_else(|| unnumbered(TOOK_KEY))
    }
}

/// docs/spec/storage/durability.md, Marker
pub(crate) fn numbered(name: &str, bytes: &[u8]) -> Result<u32, StorageError> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.parse::<i64>().ok())
        .and_then(|number| u32::try_from(number).ok())
        .ok_or_else(|| unnumbered(name))
}

macro_rules! states {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum $name {
            $($variant),+
        }

        impl $name {
            pub(crate) const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub(crate) const fn text(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            pub(crate) const fn bytes(self) -> &'static [u8] {
                self.text().as_bytes()
            }

            pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
                Self::ALL.iter().copied().find(|state| state.bytes() == bytes)
            }
        }
    };
}

states! {
    CopyState {
        Unstarted = "unstarted",
        Replicas = "replicas",
        Tables = "tables",
        Holds = "holds",
        Origins = "origins",
        Complete = "complete",
    }
}

states! {
    MaterializeState {
        Unstarted = "unstarted",
        Started = "started",
        Documents = "documents",
        Complete = "complete",
    }
}

states! {
    FinalizeState {
        Unstarted = "unstarted",
        Started = "started",
    }
}

states! {
    PolicyState {
        Collection = "collection",
        Complete = "complete",
    }
}

states! {
    DeleteState {
        Authorized = "authorized",
    }
}

pub(crate) fn number(value: i64) -> Number {
    let mut digits = [0; 20];
    let mut buffer = std::fmt::NumBuffer::new();
    let text = value.format_into(&mut buffer).as_bytes();
    let len = text.len().min(digits.len());
    digits[..len].copy_from_slice(&text[..len]);
    Number { digits, len }
}

pub(crate) struct Number {
    digits: [u8; 20],
    len: usize,
}

impl std::ops::Deref for Number {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.digits.get(..self.len).unwrap_or_default()
    }
}

pub(crate) fn generations(generations: &[i64]) -> Vec<u8> {
    let count = i64::try_from(generations.len()).unwrap_or(i64::MAX);
    generations
        .iter()
        .fold(Record::default().int(count), |record, generation| {
            record.int(*generation)
        })
        .into_bytes()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    Empty,
    Bootstrapped,
    Foreign,
}

impl Keys<'_> {
    pub(crate) fn bootstrap_read(&mut self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.read(self.table(Table::Bootstrap).text(key))
    }

    pub(crate) fn bootstrap_number(&mut self, key: &str) -> Result<Option<i64>, StorageError> {
        self.decoded(self.table(Table::Bootstrap).text(key), |bytes| {
            std::str::from_utf8(bytes)
                .ok()
                .and_then(|text| text.parse().ok())
                .ok_or_else(|| unnumbered(key))
        })
    }

    pub(crate) fn bootstrap_kept<T>(
        &mut self,
        key: &str,
        decode: impl Fn(&[u8]) -> Result<T, StorageError>,
    ) -> Result<Option<T>, StorageError> {
        self.kept_decoded(self.table(Table::Bootstrap).text(key), decode)
    }

    pub(crate) fn bootstrap_write(&mut self, key: &str, value: &[u8]) {
        let key = self.table(Table::Bootstrap).text(key).into_bytes();
        self.write_with(key, &mut |out| out.extend_from_slice(value));
    }

    /// docs/spec/storage/durability.md, Marker
    pub(crate) fn sends(&mut self) -> Result<u32, StorageError> {
        self.counted(SENT_KEY)
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(crate) fn floor(&mut self) -> Result<u32, StorageError> {
        self.counted(FLOOR_KEY)
    }

    fn counted(&mut self, name: &'static str) -> Result<u32, StorageError> {
        Ok(self
            .kept_decoded(self.table(Table::Bootstrap).text(name), |bytes| {
                numbered(name, bytes)
            })?
            .unwrap_or(0))
    }

    /// docs/spec/storage/durability.md, Marker
    pub(crate) fn sends_add(&mut self) -> Result<u32, StorageError> {
        let sends = self.sends()?.saturating_add(1);
        self.bootstrap_write(SENT_KEY, &number(i64::from(sends)));
        Ok(sends)
    }

    pub(crate) fn bootstrap_delete(&mut self, key: &str) {
        let key = self.table(Table::Bootstrap).text(key).into_bytes();
        self.delete(key);
    }

    pub(crate) fn took(&mut self) -> Result<Option<Took>, StorageError> {
        self.bootstrap_kept(TOOK_KEY, Took::decode)
    }

    /// docs/spec/storage/outbox.md, Keep
    pub(crate) fn layout(&mut self) -> Result<Layout, StorageError> {
        let (mut taken, mut bootstrapped) = (false, false);
        self.range(
            self.table(Table::Bootstrap),
            None,
            lsm::Order::Asc,
            2,
            &mut |mut fields, _| {
                let took = fields.text()? == TOOK_KEY;
                taken |= took;
                bootstrapped |= !took;
                Ok(true)
            },
        )?;
        if bootstrapped {
            return Ok(Layout::Bootstrapped);
        }
        Ok(if !taken && self.held(&[][..])? {
            Layout::Foreign
        } else {
            Layout::Empty
        })
    }
}

pub(crate) fn manifest() -> Vec<String> {
    let mut manifest = Table::layout(&Table::FROZEN);
    manifest.push(format!(
        "file_arenas=blob.0,blob.1;record=xxh64lo32-le+payload;chunk={}",
        crate::arena::CHUNK
    ));
    // docs/spec/storage/outbox.md, Batch
    manifest.push("log=outbox-batch-synced-through".to_owned());
    manifest.extend(
        [
            "active_generation=published-pointer",
            "next_generation=monotonic-allocation",
            "active_contract=published-semantic-contract",
            "candidate_generation=unpublished-pointer",
            "candidate_source=active-generation-at-creation",
            "candidate_contract=target-semantic-contract",
            "candidate_copy_state=origin-copy-phase",
            "candidate_materialize_state=materialization-phase",
            "candidate_finalize_state=physical-finalize-phase",
            "candidate_copy_cursor=origin-copy-cursor",
            "candidate_materialize_cursor=origin-materialize-cursor",
            "candidate_queue_policy_state=queue-policy-phase",
            "candidate_queue_policy_cursor=queue-policy-cursor",
            "deleted_generations=deferred-cleanup-set",
            "commit_ts_floor_ns=store-global-timestamp-floor",
            "leader_fence=browser-coordinator-monotonic-fence",
            "deployment=deployment-metadata-value",
            "next_content=monotonic-content-id",
            "arenas=active-arena,live-bytes",
            "outbox=synced-epoch,synced-end",
        ]
        .map(|line| format!("bootstrap:{line}")),
    );
    manifest
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnumbered(key: &str) -> StorageError {
    StorageError::corrupt("bootstrap number", format!("{key} is not an integer"))
}
