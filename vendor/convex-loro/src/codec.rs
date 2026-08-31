#[path = "encoding/arena.rs"]
pub(crate) mod arena;
#[path = "encoding/outdated_encode_reordered.rs"]
mod outdated_encode_reordered;
#[path = "encoding/value.rs"]
pub(crate) mod value;
#[path = "encoding/value_register.rs"]
pub(crate) mod value_register;

pub(crate) use outdated_encode_reordered::{
    decode_op, encode_op, get_op_prop, EncodedDeleteStartId, IterableEncodedDeleteStartId,
};
pub(crate) use value::OwnedValue;

use bytes::Bytes;
use loro_common::{HasIdSpan, IdSpan};
use num_traits::FromPrimitive;
use std::io::Write;

use self::outdated_encode_reordered::{import_changes_to_oplog, ImportChangesResult};
use crate::{
    change::Change,
    oplog::{ChangeStore, OpLog},
    version::VersionRange,
    LoroError,
};

const MAGIC_BYTES: [u8; 4] = *b"loro";
const MIN_HEADER_SIZE: usize = 22;
const XXH_SEED: u32 = u32::from_le_bytes(*b"LORO");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EncodeMode {
    Auto = 255,
    OutdatedRle = 1,
    OutdatedSnapshot = 2,
    FastSnapshot = 3,
    FastUpdates = 4,
}

impl EncodeMode {
    fn from_bytes(bytes: [u8; 2]) -> Result<Self, LoroError> {
        let value = u16::from_be_bytes(bytes);
        Self::from_u16(value).ok_or(LoroError::IncompatibleFutureEncodingError(value as usize))
    }
}

impl num_traits::FromPrimitive for EncodeMode {
    fn from_i64(value: i64) -> Option<Self> {
        match value {
            255 => Some(Self::Auto),
            1 => Some(Self::OutdatedRle),
            2 => Some(Self::OutdatedSnapshot),
            3 => Some(Self::FastSnapshot),
            4 => Some(Self::FastUpdates),
            _ => None,
        }
    }

    fn from_u64(value: u64) -> Option<Self> {
        Self::from_i64(value as i64)
    }
}

pub(crate) struct ParsedHeaderAndBody<'a> {
    mode: EncodeMode,
    body: &'a [u8],
}

pub(crate) fn parse_header_and_body(
    bytes: &[u8],
    check_checksum: bool,
) -> Result<ParsedHeaderAndBody<'_>, LoroError> {
    if bytes.len() < MIN_HEADER_SIZE {
        return Err(LoroError::DecodeError("Invalid import data".into()));
    }
    if bytes[..4] != MAGIC_BYTES {
        return Err(LoroError::DecodeError("Invalid magic bytes".into()));
    }

    let mode = EncodeMode::from_bytes([bytes[20], bytes[21]])?;
    if mode == EncodeMode::Auto {
        return Err(LoroError::DecodeError("Invalid import mode `Auto`".into()));
    }
    if check_checksum {
        let expected = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
        let actual = xxhash_rust::xxh32::xxh32(&bytes[20..], XXH_SEED);
        if expected != actual {
            return Err(LoroError::DecodeChecksumMismatchError);
        }
    }

    Ok(ParsedHeaderAndBody {
        mode,
        body: &bytes[22..],
    })
}

pub(crate) fn decode_oplog_changes(
    oplog: &mut OpLog,
    parsed: ParsedHeaderAndBody<'_>,
) -> Result<Vec<Change>, LoroError> {
    match parsed.mode {
        EncodeMode::FastSnapshot => decode_snapshot_oplog(oplog, parsed.body),
        EncodeMode::FastUpdates => decode_updates(oplog, Bytes::copy_from_slice(parsed.body)),
        EncodeMode::OutdatedRle | EncodeMode::OutdatedSnapshot => {
            Err(LoroError::ImportUnsupportedEncodingMode)
        }
        EncodeMode::Auto => unreachable!(),
    }
}

pub(crate) struct ApplyDecodedChangesResult {
    pub(crate) status: ImportStatus,
    pub(crate) has_deps_before_shallow_root: bool,
}

pub(crate) struct ImportStatus {
    pub(crate) pending: Option<VersionRange>,
}

pub(crate) fn apply_decoded_changes_to_oplog(
    oplog: &mut OpLog,
    changes: Vec<Change>,
) -> ApplyDecodedChangesResult {
    let ImportChangesResult {
        mut imported,
        latest_ids,
        pending_changes,
        changes_that_have_deps_before_shallow_root,
    } = import_changes_to_oplog(changes, oplog);
    let mut pending = VersionRange::default();
    for change in &pending_changes {
        pending.extends_to_include_id_span(change.id_span());
    }
    oplog.try_apply_pending(latest_ids, Some(&mut imported));
    oplog
        .import_unknown_lamport_pending_changes(pending_changes)
        .expect("importing unknown-lamport pending changes is infallible");

    ApplyDecodedChangesResult {
        status: ImportStatus {
            pending: (!pending.is_empty()).then_some(pending),
        },
        has_deps_before_shallow_root: !changes_that_have_deps_before_shallow_root.is_empty(),
    }
}

pub(crate) fn export_fast_updates_in_range(
    oplog: &OpLog,
    spans: &[IdSpan],
    max_len: usize,
) -> std::io::Result<Vec<u8>> {
    let mut bytes = LimitedWriter::new(max_len);
    bytes.write_all(&MAGIC_BYTES)?;
    bytes.write_all(&[0; 16])?;
    bytes.write_all(&(EncodeMode::FastUpdates as u16).to_be_bytes())?;
    oplog.export_blocks_in_range(spans, &mut bytes)?;
    let mut bytes = bytes.into_inner();
    let checksum = xxhash_rust::xxh32::xxh32(&bytes[20..], XXH_SEED);
    bytes[16..20].copy_from_slice(&checksum.to_le_bytes());
    Ok(bytes)
}

struct LimitedWriter {
    bytes: Vec<u8>,
    max_len: usize,
}

impl LimitedWriter {
    fn new(max_len: usize) -> Self {
        Self {
            bytes: Vec::new(),
            max_len,
        }
    }

    fn into_inner(self) -> Vec<u8> {
        self.bytes
    }
}

impl std::io::Write for LimitedWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let Some(remaining) = self.max_len.checked_sub(self.bytes.len()) else {
            return Err(std::io::Error::from(std::io::ErrorKind::WriteZero));
        };
        if bytes.len() > remaining {
            return Err(std::io::Error::from(std::io::ErrorKind::WriteZero));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn decode_snapshot_oplog(oplog: &mut OpLog, bytes: &[u8]) -> Result<Vec<Change>, LoroError> {
    let length_bytes = bytes
        .get(..4)
        .ok_or_else(|| LoroError::DecodeError("snapshot is missing its oplog length".into()))?;
    let length = u32::from_le_bytes(length_bytes.try_into().unwrap()) as usize;
    let oplog_bytes = bytes
        .get(4..4 + length)
        .ok_or_else(|| LoroError::DecodeError("snapshot has an invalid oplog length".into()))?;
    let mut changes = ChangeStore::decode_snapshot_for_updates(
        Bytes::copy_from_slice(oplog_bytes),
        &oplog.arena,
        oplog.vv(),
    )?;
    changes.sort_unstable_by_key(|change| change.lamport);
    Ok(changes)
}

fn decode_updates(oplog: &mut OpLog, body: Bytes) -> Result<Vec<Change>, LoroError> {
    let mut reader = body.as_ref();
    let mut index = 0;
    let mut changes = Vec::new();
    while !reader.is_empty() {
        let old_length = reader.len();
        let length = leb128::read::unsigned(&mut reader)
            .map_err(|_| LoroError::DecodeError("invalid update block length".into()))?
            as usize;
        index += old_length - reader.len();
        let end = index
            .checked_add(length)
            .ok_or_else(|| LoroError::DecodeError("update block length overflow".into()))?;
        if end > body.len() {
            return Err(LoroError::DecodeError("truncated update block".into()));
        }
        changes.extend(ChangeStore::decode_block_bytes(
            body.slice(index..end),
            &oplog.arena,
            oplog.vv(),
        )?);
        index = end;
        reader = &reader[length..];
    }
    changes.sort_unstable_by_key(|change| change.lamport);
    Ok(changes)
}
