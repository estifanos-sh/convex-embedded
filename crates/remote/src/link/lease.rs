//! A member's lease as the deployment signed it with an answer (docs/spec/sync/peers.yaml,
//! Projected), decoded from the wire form `packages/embedded/src/server/lease.ts` writes: what one
//! answer of a replicated query disclosed to its caller, so a room frame's body crosses to that
//! member exactly where the member's answer with the body applied is its query over the new state.

use value::{Reader, Refusal};

use super::key::IndexKey;

const VERSION: u8 = 4;
const SIGNATURE: usize = 64;

/// A range the handler read: its table, its index (empty for a nested query's and a search's), its
/// bounds as whole keys of the index ([`IndexKey`]), `lo <= key <= hi`, and order, whether the
/// handler left its array untouched, and each filter as convex-js serializes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
    pub table: String,
    pub index: String,
    pub lo: Vec<u8>,
    pub hi: Vec<u8>,
    pub descending: bool,
    pub untouched: bool,
    pub filters: Vec<String>,
}

impl Range {
    /// Whether every key that starts with `prefix`, a row's key before its id, is within the
    /// range: a row's place among the rows that share it is its creation time's and its id's,
    /// which the deployment assigns.
    #[must_use]
    pub fn holds(&self, prefix: &IndexKey) -> bool {
        self.lo.as_slice() <= prefix.bytes() && prefix.above() <= self.hi
    }
}

/// One signed lease: the deployment's lease key, the room it is of and the caller it was answered
/// to, the digest of the room units its answer carried in place of a snapshot time, the query and
/// its arguments' digest, the room's rows its answer withheld, whichever read met them, the ranges
/// of room tables, and each of the room's rows returned whole with the top fields its handler read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leased {
    pub key: [u8; 32],
    pub room: String,
    pub principal: String,
    pub units: [u8; 32],
    pub query: String,
    pub args: [u8; 32],
    pub reads: Vec<(String, String)>,
    pub ranges: Vec<Range>,
    pub returned: Vec<(String, String, Vec<String>)>,
}

impl Leased {
    /// The lease `bytes` holds, its signature verified under the key it names; none for bytes of
    /// another form or a signature that does not verify.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let split = bytes.len().checked_sub(SIGNATURE)?;
        let (body, signature) = bytes.split_at(split);
        let signature = <[u8; SIGNATURE]>::try_from(signature).ok()?;
        let leased = Self::body(body).ok()?;
        seal::leased_by(&leased.key, body, &signature).then_some(leased)
    }

    /// The lease `bytes` holds, its signature unread: this device's own, as its answers carried
    /// them, which it presents and never covers by.
    #[must_use]
    pub fn named(bytes: &[u8]) -> Option<Self> {
        let split = bytes.len().checked_sub(SIGNATURE)?;
        Self::body(bytes.get(..split)?).ok()
    }

    fn body(body: &[u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(body);
        if input.byte()? != VERSION {
            return Err(input.refusal_at(0, "lease version 4"));
        }
        let key = input.array::<32>()?;
        let room = input.str()?;
        let principal = input.str()?;
        let units = input.array::<32>()?;
        let query = input.str()?;
        let args = input.array::<32>()?;
        let reads = input.list(&mut |input| Ok((input.str()?, input.str()?)))?;
        let ranges = input.list(&mut |input| {
            Ok(Range {
                table: input.str()?,
                index: input.str()?,
                lo: input.bytes()?,
                hi: input.bytes()?,
                descending: input.byte()? == 1,
                untouched: input.byte()? == 1,
                filters: input.list(&mut |input| input.str())?,
            })
        })?;
        let returned = input.list(&mut |input| {
            Ok((
                input.str()?,
                input.str()?,
                input.list(&mut |input| input.str())?,
            ))
        })?;
        input.finish()?;
        Ok(Self {
            key,
            room,
            principal,
            units,
            query,
            args,
            reads,
            ranges,
            returned,
        })
    }

    /// docs/spec/sync/peers.yaml, Projected: whether an edit to the top field `field` of the row
    /// `(table, row)` leaves this answer its query over the new state: the row returned whole, the
    /// field unread, and the row read nowhere else.
    #[must_use]
    pub fn covers(&self, table: &str, row: &str, field: &str) -> bool {
        if self
            .reads
            .iter()
            .any(|(read, id)| read == table && id == row)
        {
            return false;
        }
        self.returned.iter().any(|(returned, id, fields)| {
            returned == table && id == row && !fields.iter().any(|read| Self::names(read, field))
        })
    }

    /// docs/spec/sync/peers.yaml, Projected: whether this answer read the top field `field` of
    /// the row `(table, row)`: the row withheld, or returned with the field among those its handler
    /// read.
    #[must_use]
    pub fn read(&self, table: &str, row: &str, field: &str) -> bool {
        self.reads
            .iter()
            .any(|(read, id)| read == table && id == row)
            || self.returned.iter().any(|(returned, id, fields)| {
                returned == table && id == row && fields.iter().any(|read| Self::names(read, field))
            })
    }

    /// Whether a returned row's read field `read` names `field`: itself, or the empty field of a
    /// row whose keys the handler listed, which names every field.
    fn names(read: &str, field: &str) -> bool {
        read.is_empty() || read == field
    }

    /// docs/spec/sync/peers.yaml, Departed: whether this answer disclosed the row `(table, row)`,
    /// returned or read by version, so its leaving the room is what the member's ends withhold.
    #[must_use]
    pub fn discloses(&self, table: &str, row: &str) -> bool {
        self.reads
            .iter()
            .any(|(read, id)| read == table && id == row)
            || self
                .returned
                .iter()
                .any(|(returned, id, _)| returned == table && id == row)
    }
}
