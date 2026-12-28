use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::sync::Arc;

use sequence::Writer;
use value::{DocId, QueryKey, RowId, TableId, Value};

use crate::landing::Reply;
use crate::page::{Answer, Dormant};
use crate::{
    Account, Answered, Bound, ColValue, CommitSeq, Epoch, Facts, FileBody, FileMetadata,
    FileStoreInput, KeyringOwed, KeyringWrap, KeyringsHeld, Member, Objects, PendingDownload,
    PendingUpload, Plan, PlanAnswer, Queued, ReadSpec, Record, Replica, Retaken, Rotated,
    RowChangeOp, RunEffects, RunMerged, RunStart, RunStarted, ScheduledJob, SearchRanked,
    SearchSpec, SenderState, StorageError, StoreSchema, Tally, Target, Unreleased, UploadClaim,
    UploadLeaseWrite, UploadReceipt, VectorHit, VectorSpec, WriteOutcome,
};

pub type R<T> = Result<T, StorageError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Keyed {
    Creation,
    Index(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct KeyMove<'a> {
    pub order: Keyed,
    pub before: Option<&'a [u8]>,
    pub after: Option<&'a [u8]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System<'a> {
    File(&'a str),
    Job(&'a str),
    Uploads,
    Mappings,
}

pub trait Changed {
    fn cleared(&self) -> &[TableId];
    fn rows(&self) -> impl Iterator<Item: ChangedRow<'_>>;
    fn system(&self) -> impl Iterator<Item = System<'_>>;
}

pub trait ChangedRow<'a> {
    fn doc(&self) -> DocId;
    fn name(&self) -> (&'a str, &'a str);
    fn op(&self) -> RowChangeOp;
    fn image(&self) -> Option<&'a Value>;
    fn fields(&self) -> Option<&'a [String]>;
    fn keys(&self) -> impl Iterator<Item = KeyMove<'a>>;
}

pub trait Names {
    fn table(&self, name: &str) -> R<Option<TableId>>;
    fn spell(&self, table: TableId) -> R<Arc<str>>;
}

pub trait Ids {
    fn pack(&self, id: RowId<'_>) -> R<Option<DocId>>;
    fn within(&self, table: &str, text: &str) -> R<Option<DocId>>;
    fn resolve<'a>(&self, table: &str, id: RowId<'a>) -> R<crate::Locus<'a>>;
    fn spell(&self, doc: DocId, out: &mut String) -> R<()>;
    fn lineage(&self, table: &str, id: RowId<'_>) -> R<String>;
    fn owner(&self, id: RowId<'_>) -> R<Option<String>>;
    fn mapping(&self, table: &str, id: RowId<'_>) -> R<Option<crate::IdMap>>;
    fn name(&self, named: &[crate::RemoteIdMap]) -> R<crate::Pairs>;
    fn page(&self, table: &str, after: Option<&str>, limit: usize) -> R<Vec<crate::IdMap>>;
    fn pending(&self, table: &str, local_id: &str) -> R<bool>;
    fn unstored(&self, table: &str, local_id: &str) -> R<bool>;
    fn hosted_number(&self, table: &str) -> R<Option<u32>>;
    fn length(&self, table: &str) -> R<usize>;
    fn excess(&self, table: &str, document: &value::Object) -> R<usize>;
    fn refusal(&self, validator: &value::Validator, value: &Value) -> R<Option<value::Mismatch>>;
}

#[derive(Clone, Copy, Debug)]
pub struct Span<'a> {
    pub bounds: &'a [Bound],
    pub after: Option<&'a [ColValue]>,
    pub through: Option<&'a [ColValue]>,
}

pub trait Documents {
    fn row(&self, doc: DocId) -> R<Option<(Vec<u8>, usize)>>;
    fn image(&self, doc: DocId) -> R<Option<Value>>;
    fn count(&self, table: TableId) -> R<i64>;
    fn page(&self, spec: &ReadSpec) -> R<(Objects, Option<Vec<ColValue>>)>;
    fn bounds(&self, table: TableId, order: Keyed, span: &Span<'_>) -> R<(Vec<u8>, Vec<u8>)>;
    fn plan(&self, plan: &Plan, tally: &mut Tally, account: Account) -> R<PlanAnswer>;
    fn search(&self, spec: &SearchSpec, rows: usize) -> R<SearchRanked>;
    fn vector(&self, spec: &VectorSpec) -> R<Vec<VectorHit>>;
    fn built(
        &self,
        table: &str,
        rows: &[(String, f64)],
        read: Option<&str>,
        root: &str,
        fields: &[String],
    ) -> R<crate::Builds>;
}

pub trait Pages {
    fn land(
        &self,
        replies: &[Reply<'_>],
        session: &Answered<'_>,
        now: value::Time,
    ) -> R<crate::page::Landed>;
    fn read(&self, query: QueryKey) -> R<Option<Answer>>;
    fn made(&self, doc: DocId) -> R<bool>;
    fn dormant(&self, rows: &[DocId], live: &dyn Fn(QueryKey) -> bool) -> R<Dormant>;
    fn journal(&self, query: QueryKey) -> R<Option<Box<str>>>;
    fn scoped(&self, query: QueryKey) -> R<Vec<DocId>>;
}

#[derive(Clone, Debug)]
pub struct RunWrite {
    pub doc: DocId,
    pub op: RunOp,
    pub root: bool,
}

#[derive(Clone, Debug)]
pub enum RunOp {
    Insert,
    Patch { unset: Vec<String> },
    Replace,
    Delete,
}

#[derive(Clone, Debug)]
pub struct RunPriced {
    pub read: usize,
    pub written: usize,
    pub merged: Vec<RunMerged>,
    pub presence: bool,
}

#[derive(Debug)]
pub enum RunFinish {
    Returned {
        result: Option<Value>,
        commit_ts: bool,
        effects: Box<RunEffects>,
        changes: bool,
    },
    Threw,
}

#[derive(Debug)]
pub struct RunFinished<C> {
    pub commit_ts: Option<i64>,
    pub queued: Option<CommitSeq>,
    pub changed: C,
    pub maintenance: u64,
}

#[derive(Debug)]
pub struct CommitResult<C> {
    pub commit_seq: i64,
    pub commit_ts: Option<i64>,
    pub changed: C,
    pub maintenance: u64,
}

pub trait Writes {
    type Changed: Changed;

    fn start(&self, start: RunStart) -> R<RunStarted>;
    fn read(&self, doc: DocId) -> R<Option<crate::RunRow>>;
    fn write(
        &self,
        write: &RunWrite,
        audience: Option<&str>,
        value: &[u8],
        admit: &mut dyn FnMut(&RunPriced) -> R<()>,
    ) -> R<()>;
    fn overlay(&self, table: TableId) -> R<crate::Overlay>;
    fn touched(&self, table: TableId) -> R<Vec<crate::Touched>>;
    fn delta(&self, table: TableId) -> R<i64>;
    fn minted(&self, doc: DocId) -> bool;
    fn mark(&self) -> R<u32>;
    fn release(&self, mark: u32) -> R<()>;
    fn rewind(&self, mark: u32) -> R<()>;
    fn finish(&self, finish: RunFinish) -> R<RunFinished<Self::Changed>>;
    fn projected(
        &self,
        finish: RunFinish,
        project: Option<(&mut crate::room::Projector<'_>, &crate::room::Audience<'_>)>,
    ) -> R<RunFinished<Self::Changed>>;
    fn acked(&self) -> R<Option<u64>>;
    fn receipt(&self) -> impl Receipt;

    fn settle(
        &self,
        seq: CommitSeq,
        outcome: WriteOutcome,
        session: Option<&Answered<'_>>,
        now: value::Time,
    ) -> R<crate::Settled>;
    fn next(&self) -> R<Option<(CommitSeq, Unreleased)>>;
    fn last(&self) -> R<Option<CommitSeq>>;
    fn after(&self, after: Option<CommitSeq>) -> R<Option<(CommitSeq, Box<Record>)>>;
    fn inflight(&self) -> R<Queued>;
    fn facts(&self, record: &Record) -> R<Facts>;
    fn owed(&self) -> R<(usize, usize)>;
    fn version(&self) -> R<([u8; 16], u64)>;
    fn barrier(&self) -> R<Option<i64>>;
    fn releasable(&self, through: value::Version) -> R<bool>;
    fn unsettled_through(&self, counter: u64) -> R<bool>;
    fn unreleased(&self, table: TableId) -> R<bool>;
    fn author(&self, mutation_id: &str) -> R<Option<String>>;
    fn base(&self, doc: DocId) -> R<Option<value::Object>>;
    fn applied(&self, doc: DocId) -> R<bool>;
    fn gone(&self, doc: DocId) -> R<bool>;
}

pub trait Receipt {
    fn read(&self, owner: &str, mutation_id: &str) -> R<Option<crate::MutationRecord>>;
    fn send(&self, owner: &str, mutation_id: &str) -> R<()>;
    fn answer(&self, owner: &str, mutation_id: &str, answer: Result<&Value, &str>) -> R<()>;
    fn ack(&self, owner: &str, mutation_ids: &[String]) -> R<()>;
    fn flush(&self) -> R<()>;
    fn keep(&self, owner: &str, mutation_ids: &[String]) -> R<()>;
    fn clear(&self, owner: &str) -> R<()>;
    fn owners(&self) -> R<Vec<String>>;
}

pub trait Files {
    type Changed: Changed;

    fn read(&self, storage_id: &str) -> R<Option<FileMetadata>>;
    fn page(&self, page: &crate::Walk<'_>) -> R<Vec<FileMetadata>>;
    fn body(&self, sha256: &str) -> R<Option<FileBody>>;
    fn read_chunk(
        &self,
        content: u64,
        index: u32,
        out: &mut Vec<u8>,
        head: &mut dyn FnMut(&mut Vec<u8>, usize),
    ) -> R<bool>;
    fn head(&self, content: u64) -> R<Option<Vec<u8>>>;
    fn sealed_head(&self, storage_id: &str) -> R<Option<Vec<u8>>>;
    fn write(&self, stage: u64, input: FileStoreInput) -> R<FileMetadata>;
    fn keep(&self, stage: u64, input: FileStoreInput) -> R<FileMetadata>;
    fn name(&self, storage_id: &str) -> R<bool>;
    fn unnamed(&self, storage_id: &str) -> R<bool>;
    fn seal(&self, storage_id: &str, stage: u64) -> R<FileMetadata>;

    fn uploads(&self, after: Option<&str>, limit: usize) -> R<Vec<PendingUpload>>;
    fn pending(&self) -> R<bool>;
    fn waits<'v>(
        &self,
        args: &'v Value,
        files: &[crate::push::File],
        revisions: &mut dyn Iterator<Item = &'v Value>,
    ) -> R<bool>;
    fn lease(&self, write: UploadLeaseWrite) -> R<Option<PendingUpload>>;
    fn kept(&self, claim: &UploadClaim, receipt: &UploadReceipt, now_ms: i64) -> R<bool>;
    fn uploaded(
        &self,
        local_storage_id: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> R<Option<CommitResult<Self::Changed>>>;
    fn delete(&self, local_storage_id: &str) -> R<bool>;
    fn forget(&self, local_storage_id: &str, now_ms: i64) -> R<bool>;

    fn downloads(&self, after: Option<&str>, limit: usize) -> R<Vec<PendingDownload>>;
    fn install(&self, download: &PendingDownload, stage: Option<u64>) -> R<Option<String>>;
}

pub trait Schedules {
    fn read(&self, job_id: &str) -> R<Option<ScheduledJob>>;
    fn page(&self, page: &crate::Walk<'_>) -> R<Vec<ScheduledJob>>;
    fn write(&self, job: &ScheduledJob) -> R<()>;
    fn lease(&self, now_ms: i64, local: bool) -> R<(Option<ScheduledJob>, Vec<String>)>;
    fn wake(&self, local: bool) -> R<Option<i64>>;
    fn expiry(&self) -> R<Option<i64>>;
    fn expire(&self, now_ms: i64) -> R<Vec<String>>;
    fn complete(&self, job_id: &str, now_ms: i64) -> R<Option<ScheduledJob>>;
    fn fail(&self, job_id: &str, now_ms: i64, error: &str) -> R<Option<ScheduledJob>>;
    fn cancel(&self, job_id: &str, now_ms: i64, local: bool) -> R<Option<ScheduledJob>>;
}

pub trait Identity {
    fn key(&self) -> String;
    fn named(&self, key: &str) -> bool;
    fn read(&self) -> R<(String, Option<Value>)>;
    fn user(&self) -> R<Option<String>>;
    fn principal(&self) -> R<Option<String>>;
    fn write(&self, identity_key: &str, identity: Option<&Value>, user: Option<&str>) -> R<()>;
    fn clear(&self, rooms: &[(String, sequence::room::Author)]) -> R<()>;

    fn session(&self) -> ([u8; 16], u32);
    fn advance(&self, next: u32);
    fn follow(&self, session: ([u8; 16], u32));

    fn deployment(&self) -> R<Option<Value>>;
    fn deployed(&self, metadata: &Value) -> R<()>;
    fn epoch(&self) -> R<Option<Epoch>>;
    fn epoch_write(&self, epoch: &Epoch) -> R<()>;

    fn replica(&self) -> R<[u8; 16]>;
    fn own(&self) -> R<Replica>;
    fn root(&self) -> R<[u8; 16]>;
    fn rotate(&self, key: Option<[u8; 32]>) -> R<Rotated>;
    fn retake(&self) -> R<Retaken>;
    fn arm(&self) -> R<Option<u32>>;
    fn armed(&self) -> R<bool>;
    fn sends(&self) -> R<u32>;
    fn keyed(&self, key: [u8; 32]) -> R<()>;
    fn fresh(&self) -> R<()>;
    fn edge(&self) -> R<()>;
    fn fence(&self) -> R<()>;
    fn retired(&self) -> R<Vec<(Replica, i64)>>;
    fn sealed(&self, sealed: &[[u8; 16]]) -> R<()>;
}

pub trait Held {
    fn acked(&self) -> R<Option<u64>>;
    fn disclosers(&self, doc: DocId) -> R<Vec<QueryKey>>;
    fn fallen(&self) -> R<Vec<String>>;
    fn heard(&self) -> R<Option<(Writer, u64)>>;
    fn held<T>(
        &self,
        names: &[String],
        work: impl FnOnce(&mut crate::Holds) -> R<T>,
    ) -> R<(T, crate::Written)>;
    fn settled<T>(
        &self,
        names: &[String],
        work: impl FnOnce(&mut crate::Holds) -> R<(T, Vec<crate::Rejected>)>,
    ) -> R<(T, crate::Written)>;
    fn hosted(&self, table: &str, row: &str) -> R<String>;
    fn landed(&self) -> R<u64>;
    fn listed(&self, names: Vec<String>) -> R<Vec<String>>;
    fn met(&self) -> u64;
    fn minting(&self) -> R<[u8; 8]>;
    fn named(&self, told: &[crate::Named]) -> R<()>;
    fn owned(&self) -> R<Vec<String>>;
    fn reclaim(&self) -> R<Option<u64>>;
    fn reclaimed(&self, through: u64) -> R<()>;
    fn reclock(&self, counter: u64, clock: u64) -> R<()>;
    fn standing(&self, names: &[String]) -> R<Vec<bool>>;
    fn succeeded(&self) -> R<Option<crate::Move>>;
    fn texts(&self, texts: &[(DocId, &str)]) -> R<Vec<Option<String>>>;
    fn writer(&self) -> R<Option<Writer>>;
}

pub trait Rooms {
    fn seat(&self, room: crate::room::Room) -> u64;
    fn close(&self, handle: u64);
    fn me(&self, handle: u64) -> Option<sequence::room::Author>;
    fn event<T>(&self, work: impl FnOnce(&crate::room::Event<'_, '_>) -> R<T>) -> R<T>;
    fn view<T>(&self, handle: u64, read: impl FnOnce(&crate::room::Room) -> T) -> Option<T>;
    fn framed(&self) -> R<Vec<String>>;
    fn rowing(&self, doc: DocId) -> R<Vec<String>>;
    fn foreign(&self, doc: DocId) -> R<bool>;
    fn stands(&self, table: &str, row: &str) -> R<bool>;
    fn unseat(&self, rows: Option<&[DocId]>) -> R<(Vec<DocId>, crate::Rendered)>;

    fn addresses(&self, key: &[u8; 32]) -> R<Vec<SocketAddr>>;
    fn found(&self, key: &[u8; 32], addresses: &[SocketAddr]) -> R<bool>;
    fn browsed(&self) -> R<()>;
    fn member(&self, principal: &str, key: &[u8; 32]) -> R<Option<Member>>;
    fn members(&self, principal: &str, members: &[([u8; 32], Member)]) -> R<bool>;
    fn moved(&self, principal: &str, members: &[([u8; 32], Member)], gone: &[[u8; 32]]) -> R<bool>;
    fn wanted(&self, principal: &str) -> R<BTreeMap<[u8; 32], Member>>;
    fn relays(&self) -> R<Vec<String>>;
    fn relayed(&self, relays: &[String]) -> R<bool>;
    fn homes(&self, root: &str) -> R<BTreeMap<[u8; 32], Option<String>>>;
    fn homed(&self, root: &str, homes: &[([u8; 32], Option<String>)]) -> R<bool>;
}

pub trait Keyrings {
    fn held(&self, principal: &str) -> R<KeyringsHeld>;
    fn rooted(&self, principal: &str, root: &[u8; 32]) -> R<KeyringsHeld>;
    fn keep(&self, principal: &str, kept: &KeyringsHeld) -> R<()>;
    fn owed(&self, principal: &str) -> R<Vec<KeyringOwed>>;
    fn wrapped(&self, principal: &str, wrap: (&[u8; 32], &[u8; 16])) -> R<Option<KeyringWrap>>;
    fn unsent_roots(&self, principal: &str, handle: &str) -> R<Vec<([u8; 32], SenderState)>>;
    fn unsent_any(&self, principal: &str) -> R<bool>;
    fn pushed_handles(
        &self,
        push: &crate::push::Push,
        sealed: &[crate::SealedImage],
    ) -> R<BTreeSet<[u8; seal::HANDLE]>>;
}

pub trait Migration {
    fn prepare(&self, schema: &StoreSchema) -> R<crate::MigrationCandidate>;
    fn active(&self) -> R<Option<i64>>;
    fn bind(&self, schema: &StoreSchema, generation: i64) -> R<()>;
    fn unbind(&self) -> R<()>;
    fn check(&self, target: &Target, generation: i64) -> R<crate::MigrationStep>;
    fn step(&self, target: &Target, generation: i64) -> R<crate::MigrationStep>;
    fn hydrate(&self, target: &Target, generation: i64) -> R<crate::MigrationStep>;
    fn delete(&self, generation: i64) -> R<crate::MigrationStep>;
    fn finalize(&self, schema: &StoreSchema, generation: i64) -> R<()>;
    fn cutover(&self, schema: &StoreSchema, generation: i64) -> R<()>;
    fn abandon(&self) -> R<()>;
    fn pack(&self) -> R<Option<Vec<u8>>>;
    fn pack_write(&self, digest: &[u8]) -> R<()>;
}

#[derive(Clone, Copy, Debug)]
pub struct Fences {
    pub begun: u64,
    pub done: u64,
    pub committed: i64,
}

pub trait Lifecycle {
    fn clock(&self, now: value::Time);
    fn commit_clock(&self) -> R<i64>;
    fn gated(&self) -> bool;
    fn fence_write(&self) -> R<()>;
    fn fences(&self) -> R<Fences>;
    fn fence_after(&self) -> R<u64>;
    fn floor(&self, floor: Option<&str>) -> R<String>;
    fn hidden(&self) -> R<()>;
    fn unpaid(&self) -> R<bool>;
    fn counters(&self) -> lsm::Counters;
    fn stage(&self) -> R<crate::FileStage>;
    fn append(&self, stage: u64, piece: &[u8]) -> R<()>;
    fn digest(&self, stage: u64) -> R<(String, u64)>;
    fn discard(&self, stage: u64);
}
