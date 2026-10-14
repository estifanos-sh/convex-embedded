//! A record's claim (protocol §P6): the one digest a ledger receipt is reserved and settled by,
//! under the registered `record-claim` domain, over exactly what the record means. `cap`, a
//! refreshable token, and the reserved `authSig` are not in it; its fields enter in `fieldRef` byte
//! order, so two encodings of one record give one claim. Every `Bytes(x)` part is the shipped strict
//! codec's encoding, which its caller hands over. `packages/embedded/src/sequence/claim.ts`
//! derives the same digest.
//!
//! ```text
//! claim = H(record-claim,
//!           lp(deployment) ‖ lp(replicaId) ‖ u64be(mutationId)
//!           ‖ lp(logicalFingerprint) ‖ lp(runtime) ‖ lp(functionName)
//!           ‖ lp(Bytes(args)) ‖ lp(Bytes(idPaths)) ‖ u64be(mutationTime) ‖ lp(randomSeed)
//!           ‖ lp(Bytes(localSchedules)) ‖ lp(Bytes(uploads)) ‖ lp(Bytes(revisionCheckpoints))
//!           ‖ lp(Bytes(inserts))
//!           ‖ u32be(fieldCount) ‖ (lp(fieldRef) ‖ u64be(base) ‖ view ‖ lp(ops))*)
//! ```

use value::{Digest, Domain, Hasher};

use crate::op::{Edit, Record};

/// What a replay's record means beside its fields: the mutation it replays and how.
pub struct Claim<'a> {
    pub deployment: &'a [u8],
    pub replica: &'a [u8],
    pub mutation: u64,
    pub fingerprint: &'a [u8],
    pub runtime: &'a [u8],
    pub function: &'a [u8],
    pub args: &'a [u8],
    pub id_paths: &'a [u8],
    pub time: u64,
    pub seed: &'a [u8],
    pub schedules: &'a [u8],
    pub uploads: &'a [u8],
    pub revisions: &'a [u8],
    pub inserts: &'a [u8],
}

impl Claim<'_> {
    /// The claim of `record`, the replay of this mutation.
    #[must_use]
    pub fn digest(&self, record: &Record) -> Digest {
        let mut hasher = Hasher::new(Domain::RECORD_CLAIM);
        hasher
            .bytes(self.deployment)
            .bytes(self.replica)
            .fixed(&self.mutation.to_be_bytes())
            .bytes(self.fingerprint)
            .bytes(self.runtime)
            .bytes(self.function)
            .bytes(self.args)
            .bytes(self.id_paths)
            .fixed(&self.time.to_be_bytes())
            .bytes(self.seed)
            .bytes(self.schedules)
            .bytes(self.uploads)
            .bytes(self.revisions)
            .bytes(self.inserts)
            .fixed(
                &u32::try_from(record.fields.len())
                    .unwrap_or(u32::MAX)
                    .to_be_bytes(),
            );
        let mut fields: Vec<_> = record.fields.iter().collect();
        fields.sort_by(|a, b| a.field.cmp(&b.field));
        for write in fields {
            hasher
                .bytes(&write.field)
                .fixed(&write.base.to_be_bytes())
                .fixed(&write.view)
                .bytes(&Edit::bytes(&write.edits));
        }
        hasher.finish()
    }
}
