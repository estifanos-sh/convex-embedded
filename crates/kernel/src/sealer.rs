//! Sealed fields on the device (docs/spec/fields/sealed.yaml, Call, Delivered and Unkeyed): the
//! keyrings the signed-in user's partition holds, verified once and extended by each answer
//! (docs/spec/sync/keys.yaml, Held); a call's sealed arguments sealed before its handler runs,
//! and each answer's sealed fields opened before the host sees it. The deployment is reached only
//! through the keyring reads this asks the driver to hold and the appends it signs, and each wait
//! ends on that read's or append's answer.

mod files;
mod keys;
mod unsent;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::{CoreAnswer, Failure, KeysDevice, KeysReport, KeysState};
use seal::Entropy;
use storage::{EmbeddedStore, KeyringDeleted, KeyringMember, KeyringsHeld, ReadSpec, StorageError};
use value::{Limits, Reader, RowId, Tag, Validator, Value};

pub(crate) use files::{Plain, Unread};
#[cfg(feature = "counters")]
pub use keys::Bench;
pub use keys::Share;
use keys::{Keys, Unopened};
pub(crate) use keys::{Listed, Moved, Read, Seated, Status, Wanted};
#[cfg(feature = "counters")]
pub use unsent::Resent;
use unsent::Unsent;

/// The links a turn's minted invites owe the host's share, each released as a `share` effect
/// (docs/spec/sync/keys.yaml, Invited).
#[derive(Default)]
pub(crate) struct Shares(pub(crate) Vec<(String, String)>);

impl Share for Shares {
    fn share(&mut self, link: &str, token: &str) {
        self.0.push((link.to_owned(), token.to_owned()));
    }
}

/// The table key a read of `_embedded/keys` is tracked under, which a move of what it reads
/// changes (docs/spec/sync/keys.yaml, Unlocked).
pub(crate) const KEYS: &str = "_keys";

/// docs/spec/sync/peers.yaml, Projected
pub(crate) type Hosted = Box<dyn Fn(&str, &str) -> Option<String>>;

/// A sealed field as the schema declares it.
struct Field {
    name: String,
    /// The field naming its audience row, and that row's table.
    audience: String,
    table: String,
    validator: Validator,
    /// Whether it holds a file's id, whose bytes are sealed in its place
    /// (docs/spec/fields/sealed.yaml, File).
    file: bool,
}

/// A membership table's `e.readers` field.
struct Readers {
    field: String,
    audience: String,
    table: String,
    verified: bool,
}

impl Readers {
    /// Whether a write that made the membership row `before` into `after` names another user or
    /// another audience (docs/spec/sync/keys.yaml, Added).
    fn moves(&self, before: &Value, after: &Value) -> bool {
        [&self.field, &self.audience]
            .into_iter()
            .any(|field| before.get(field) != after.get(field))
    }
}

/// A call's sealed argument left unsealed: its refusal, and whether it waits for an answer the
/// deployment is still to give while it is reachable (docs/spec/fields/sealed.yaml, Unkeyed).
pub(crate) struct Unsealed {
    pub(crate) failure: Box<Failure>,
    pub(crate) loading: bool,
}

impl From<Failure> for Unsealed {
    fn from(failure: Failure) -> Self {
        Self {
            failure: Box::new(failure),
            loading: false,
        }
    }
}

/// A sealed field a move sealed again (docs/spec/sync/peers.yaml, Departed): its name, the
/// envelope the run met and the one sealed again.
pub(crate) type Resealed = (String, Vec<u8>, Vec<u8>);

/// A delivery whose sealed values wait on a key the deployment has not answered yet.
pub(crate) enum Withheld {
    Publish {
        watch: u32,
        at: i64,
        answer: CoreAnswer,
    },
    Settle {
        call: u32,
        answer: CoreAnswer,
    },
}

/// docs/spec/sync/keys.yaml, Unlocked
#[derive(Default)]
enum Held {
    #[default]
    Unloaded,
    Failed {
        code: &'static str,
        failure: Failure,
    },
    Loaded(Box<Keys>),
}

impl Held {
    fn keys(&self) -> Option<&Keys> {
        match self {
            Self::Loaded(keys) => Some(keys),
            Self::Unloaded | Self::Failed { .. } => None,
        }
    }

    fn keys_mut(&mut self) -> Option<&mut Keys> {
        match self {
            Self::Loaded(keys) => Some(keys),
            Self::Unloaded | Self::Failed { .. } => None,
        }
    }

    const fn failure(&self) -> Option<(&'static str, &Failure)> {
        match self {
            Self::Failed { code, failure } => Some((*code, failure)),
            Self::Unloaded | Self::Loaded(_) => None,
        }
    }

    fn unload(&mut self) {
        if matches!(self, Self::Loaded(_)) {
            *self = Self::Unloaded;
        }
    }
}

/// What opening an answer's sealed fields made of it.
enum Opened {
    Same,
    Changed(CoreAnswer),
    Unloaded,
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent event a turn or a read answers, not a state of one machine"
)]
pub(crate) struct Sealer {
    fields: BTreeMap<String, Vec<Field>>,
    /// Each table's collaborative fields (docs/spec/sync/peers.yaml, Checked).
    merged: BTreeMap<String, BTreeSet<String>>,
    readers: BTreeMap<String, Readers>,
    /// The membership tables of `e.sealers` fields (docs/spec/sync/keys.yaml, Sealer).
    sealers: BTreeSet<String>,
    /// The deployment table number of each table with sealed fields the store holds, read once
    /// per answer opened: a page or settlement may change a number between answers.
    numbers: Option<BTreeMap<u32, String>>,
    store: Option<Arc<EmbeddedStore>>,
    held: Held,
    /// Whether a session runs, so a key not yet answered loads rather than refuses.
    pub(crate) online: bool,
    /// Whether the device key's slot is still to answer, so a store's keys may yet load.
    pub(crate) keying: bool,
    /// Whether the session's identity read answered the partition the store stands in, so the
    /// store names the user it holds, or no user, as the deployment accepts it.
    pub(crate) identified: bool,
    /// The partition the keys were last stood in, which a move of the store leaves until the turn's
    /// next stand asks its slot.
    stood: Option<String>,
    /// A keyring answer moved: what it lets this device append leaves in the turn this one owes.
    keyed: bool,
    /// Keys were loaded since the driver was last told what they read, so it hands them the
    /// answers it took before them again (docs/spec/sync/keys.yaml, Held).
    reloaded: bool,
    waiting: Vec<Withheld>,
    /// docs/spec/fields/sealed.yaml, Unkeyed: each watch's newest publication refused for a key,
    /// delivered again once a key moves.
    refused: BTreeMap<u32, Withheld>,
    /// A sealed file's read loaded for a key the deployment has not answered: its answer runs
    /// the watches again.
    file_waited: bool,
    /// docs/spec/sync/keys.yaml, Added: each membership row this device was delivered, by table
    /// and hosted id, and the audience row and user it names.
    members: BTreeMap<(String, String), (String, String)>,
    /// The membership rows noted, and those delivered deleted, since the store last kept them.
    remembered: Vec<KeyringMember>,
    unmembered: Vec<KeyringMember>,
    /// The deletes delivered while no keys were held, which the keys load once they are.
    deletes: Vec<KeyringDeleted>,
    /// The host's label of this device its last `start` named.
    label: String,
    /// What `_embedded/keys` reads moved since the watches last heard (docs/spec/sync/keys.yaml,
    /// Unlocked).
    restated: bool,
    /// This device's removal of itself emptied its slots and let its keys go: the call that
    /// asked it is done.
    left: bool,
    /// docs/spec/sync/keys.yaml, Observed: the sealed reads refused since the store opened,
    /// `EMBEDDED_SEALED` `forged` and `shape`, and `EMBEDDED_UNHELD`.
    forged: u64,
    shape: u64,
    pending: u64,
    /// docs/spec/sync/keys.yaml, Ordered: the sender records a reopen found unanswered, appended
    /// again while the keys are not loaded.
    unsent: Option<Unsent>,
}

/// The refusal of a call whose sealed argument to the audience row `row` of `table` stayed
/// unsealed for `unsealed`.
#[cold]
#[optimize(size)]
#[inline(never)]
fn unsealed_of(unsealed: &Unopened, table: &str, row: &str) -> Unsealed {
    let (what, loading) = match *unsealed {
        Unopened::Unloaded => ("answer", true),
        Unopened::Unheld(what) => (what, false),
        Unopened::Forged => ("verified keyring", false),
    };
    Unsealed {
        failure: Box::new(unheld(&format!(
            "this device holds no {what} of audience {table}.{row}"
        ))),
        loading,
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unlabelable() -> Failure {
    let mut failure = Failure::coded(
        "EMBEDDED_INADMISSIBLE",
        "a device label longer than a signed keyring entry holds",
    );
    failure.refusal = Some("limitExceeded".to_owned());
    failure
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(code: &str, message: &str) -> Failure {
    Failure::coded(code, message)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn sealed(reason: &str, message: &str) -> Failure {
    let mut failure = Failure::coded("EMBEDDED_SEALED", message);
    failure.refusal = Some(reason.to_owned());
    failure
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn keyless() -> Failure {
    Failure::coded(
        "EMBEDDED_DEFINITION",
        "_embedded/keys: the schema seals no field, so this device holds no keys",
    )
}

const INVARIANT: &str = "EMBEDDED_INVARIANT";
const UNHELD: &str = "EMBEDDED_UNHELD";
/// docs/spec/sync/keys.yaml, Observed
const REPLICATION: &str = "EMBEDDED_REPLICATION";

/// Keys a store's logs and the slot's seed could not be loaded from: the seed is no device key, an
/// assumption the slot's own check holds (docs/spec/errors/codes.yaml, Invariant).
#[cold]
#[optimize(size)]
#[inline(never)]
fn unloaded(error: &seal::SealError) -> Failure {
    Failure::coded(
        INVARIANT,
        format!("the device's keys did not load: {error}"),
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld(message: &str) -> Failure {
    Failure::coded(UNHELD, message)
}

impl Sealer {
    /// The sealed and membership fields `schema` declares.
    pub(crate) fn new(schema: Option<&binding::Schema>) -> Self {
        let mut fields: BTreeMap<String, Vec<Field>> = BTreeMap::new();
        let mut readers = BTreeMap::new();
        let mut sealers = BTreeSet::new();
        let mut merged: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for table in schema.map_or(&[][..], |schema| schema.tables.as_slice()) {
            merged.insert(
                table.name.clone(),
                table
                    .merge_fields
                    .iter()
                    .flatten()
                    .map(|merged| match merged {
                        binding::MergeFieldDef::Text { field, .. }
                        | binding::MergeFieldDef::Rich { field, .. }
                        | binding::MergeFieldDef::Count { field, .. }
                        | binding::MergeFieldDef::Object { field, .. }
                        | binding::MergeFieldDef::List { field, .. }
                        | binding::MergeFieldDef::Tree { field, .. }
                        | binding::MergeFieldDef::Set { field, .. } => field.clone(),
                    })
                    .collect(),
            );
            for sealed in table.sealed_fields.iter().flatten() {
                let Ok(json) = Value::parse(&sealed.validator) else {
                    continue;
                };
                let file = json.get("type").and_then(Value::as_str) == Some("id")
                    && json.get("tableName").and_then(Value::as_str) == Some("_storage");
                fields.entry(table.name.clone()).or_default().push(Field {
                    name: sealed.field.clone(),
                    audience: sealed.audience.clone(),
                    table: sealed.table.clone(),
                    validator: Validator::compile(&json, &[]),
                    file,
                });
            }
            if let Some(held) = &table.readers {
                if held.sealer {
                    sealers.insert(table.name.clone());
                }
                readers.insert(
                    table.name.clone(),
                    Readers {
                        field: held.field.clone(),
                        audience: held.audience.clone(),
                        table: held.table.clone(),
                        verified: held.verified,
                    },
                );
            }
        }
        Self {
            fields,
            merged,
            readers,
            sealers,
            ..Self::default()
        }
    }

    /// The host's label of this device a `start` named, refused `limitExceeded` past what a
    /// `Labeled` entry holds (docs/spec/sync/keys.yaml, Labeled).
    pub(crate) fn label(&mut self, label: &str) -> Result<(), Failure> {
        if !seal::labelable(label) {
            return Err(unlabelable());
        }
        label.clone_into(&mut self.label);
        if let Some(keys) = self.held.keys_mut() {
            keys.label(label);
        }
        Ok(())
    }

    /// Whether the schema seals anything, without which nothing here runs.
    pub(crate) fn sealing(&self) -> bool {
        !self.fields.is_empty()
    }

    /// The keys of the partition `store` stands in, loaded from what it holds when it moved or
    /// none were: every log verified and every generation opened under `seed` once.
    pub(crate) fn stand(&mut self, store: &Arc<EmbeddedStore>, seed: Option<&seal::Seed>) -> bool {
        if !self.sealing() {
            return false;
        }
        if !self
            .store
            .as_ref()
            .is_some_and(|held| Arc::ptr_eq(held, store))
        {
            self.store = Some(Arc::clone(store));
            self.held.unload();
        }
        let partition = store.identity().key();
        if self.stood.as_ref() != Some(&partition) {
            self.held = Held::Unloaded;
            self.restated = true;
            self.stood = Some(partition.clone());
        }
        if self
            .held
            .keys()
            .is_some_and(|keys| keys.partition() == partition)
        {
            return false;
        }
        self.held.unload();
        let Some(seed) = seed else {
            return false;
        };
        self.load(store, partition, seed)
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    fn held_audiences(&self, store: &EmbeddedStore) -> Result<Vec<(String, String)>, StorageError> {
        let tables: BTreeSet<&str> = self
            .readers
            .values()
            .map(|readers| readers.table.as_str())
            .chain(
                self.fields
                    .values()
                    .flatten()
                    .map(|field| field.table.as_str()),
            )
            .collect();
        let mut met = Vec::new();
        for table in tables {
            let mut spec = ReadSpec {
                table: table.to_owned(),
                ..ReadSpec::default()
            };
            loop {
                let (rows, next) = store.doc().page().read(&spec)?;
                for row in rows.iter() {
                    if let Ok(id) = row.id()
                        && let Some(held) = hosted(store, table, &id)
                    {
                        met.push((table.to_owned(), held));
                    }
                }
                let Some(next) = next else { break };
                spec.resume_after_key = Some(next);
            }
        }
        Ok(met)
    }

    /// The keys of `partition` loaded from what `store` holds, every log verified and every
    /// generation opened under `seed`: once a partition, so out of line from the turn's check
    /// (docs/engineering/size.yaml, Compiles).
    #[inline(never)]
    fn load(&mut self, store: &Arc<EmbeddedStore>, partition: String, seed: &seal::Seed) -> bool {
        let user = match principal(store) {
            Ok(Some(user)) => user,
            Ok(None) => {
                if self.held.failure().is_some() {
                    self.held = Held::Unloaded;
                    self.restated = true;
                }
                return false;
            }
            Err(error) => return self.fail(error.code(), error.into()),
        };
        let mut held = match store.keyrings().held(&partition) {
            Ok(held) => held,
            Err(error) => return self.fail(error.code(), error.into()),
        };
        for member in std::mem::take(&mut held.members) {
            self.members
                .entry((member.members, member.member))
                .or_insert((member.audience, member.user));
        }
        held.deleted.extend(self.deletes.iter().cloned());
        let keys = match Keys::load(partition, user, seed, held) {
            Ok(keys) => keys,
            Err(error) => return self.fail(INVARIANT, unloaded(&error)),
        };
        let met = match self.held_audiences(store) {
            Ok(met) => met,
            Err(error) => return self.fail(error.code(), error.into()),
        };
        if self.held.failure().is_some() {
            self.restated = true;
        }
        self.held = Held::Loaded(Box::new(keys));
        if let Some(keys) = self.held.keys_mut() {
            keys.restored(
                store
                    .remote()
                    .envelope()
                    .span()
                    .map_or_default(|(_, newest)| newest.cast_unsigned()),
            );
            keys.label(&self.label);
            keys.sealers.clone_from(&self.sealers);
            for (table, row) in &met {
                self.keyed |= keys.met(table, row);
            }
            for ((table, id), (audience, user)) in &self.members {
                if let Some(readers) = self.readers.get(table) {
                    let row =
                        hosted(store, &readers.table, audience).unwrap_or_else(|| audience.clone());
                    keys.delivered(&readers.table, &row, user, id);
                }
            }
        }
        self.queued(store);
        self.reloaded |= self.held.keys().is_some();
        self.held.keys().is_some()
    }

    /// The keys could not load for `failure`, which `keys.state` answers from now on: a failure
    /// that moved is the event that runs its reads again.
    fn fail(&mut self, code: &'static str, failure: Failure) -> bool {
        if self.held.failure().is_none_or(|(_, held)| *held != failure) {
            self.held = Held::Failed { code, failure };
            self.restated = true;
        }
        false
    }

    /// docs/spec/sync/keys.yaml, Added: the counter of the first queued record past what a
    /// `Remove` this device owes lets go, held back until that `Remove` is ordered; none while
    /// it owes none.
    pub(crate) fn withheld(
        &self,
        store: &EmbeddedStore,
    ) -> Result<Option<u64>, storage::StorageError> {
        let floor = match (self.held.keys(), self.unsent.as_ref()) {
            (Some(keys), _) => keys.withheld(),
            (None, Some(unsent)) if self.stood.as_deref() == Some(unsent.partition()) => {
                unsent.holds().then_some(0)
            }
            (None, _) => self
                .stood
                .as_deref()
                .filter(|_| self.sealing())
                .map(|partition| store.keyrings().unsent(partition))
                .transpose()?
                .and_then(|held| held.then_some(0)),
        };
        let Some(floor) = floor else {
            return Ok(None);
        };
        let floor = i64::try_from(floor).unwrap_or(i64::MAX);
        let envelope = store.remote().envelope();
        let mut next = envelope.after(Some((floor, "")))?;
        if let Some(at) = next
            .as_ref()
            .filter(|queued| queued.push.commit_seq == floor)
        {
            let id = at.push.mutation_id.clone();
            next = envelope.after(Some((floor, id.as_str())))?;
        }
        Ok(next.map(|queued| queued.push.counter))
    }

    /// docs/spec/sync/keys.yaml, Added: the memberships each push this device queued and the
    /// deployment has not answered inserted or deleted, owed again at open, so a debt lasts exactly
    /// while its record does (docs/spec/storage/outbox.md).
    fn queued(&mut self, store: &EmbeddedStore) {
        if let Some(keys) = self.held.keys_mut() {
            queued(&self.readers, store, keys);
        }
    }

    /// docs/spec/fields/sealed.yaml, Call and Unkeyed: seals each of `sealed`'s arguments in `args`
    /// in place, each `(argument, audience argument, table and field)`, refusing the call
    /// `EMBEDDED_UNHELD` when the audience's keyring, its newest generation or this device's
    /// sender key is not held, loading while a session runs and an answer is still to come.
    #[inline(never)]
    pub(crate) fn seal(
        &mut self,
        store: &EmbeddedStore,
        entropy: &mut Entropy,
        sealed: &[crate::handlers::SealedArg],
        args: &mut Value,
    ) -> Result<(), Unsealed> {
        let Value::Object(object) = args else {
            return Ok(());
        };
        for crate::handlers::SealedArg {
            name: argument,
            audience,
            placed,
        } in sealed
        {
            let Some(plain) = object.get(argument) else {
                continue;
            };
            let Some((table, field)) = placed else {
                return Err(refused(
                    "EMBEDDED_DEFINITION",
                    &format!(
                        "sealed argument {argument}'s e.sealed validator is no table field's: declare it once in the schema and reuse it"
                    ),
                )
                .into());
            };
            let declared = self
                .fields
                .get(table)
                .and_then(|fields| fields.iter().find(|held| held.name == *field))
                .ok_or_else(|| {
                    refused(
                        "EMBEDDED_DEFINITION",
                        &format!("{table}.{field} is no sealed field of the schema"),
                    )
                })?;
            if declared
                .validator
                .refusal(plain, argument, &|table| {
                    store.id().hosted().number(table).ok().flatten()
                })
                .is_some()
            {
                return Err(refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("sealed argument {argument} is not what its validator declares"),
                )
                .into());
            }
            let row = object
                .get(audience)
                .and_then(Value::as_str)
                .and_then(|row| hosted(store, &declared.table, row));
            let Some(row) = row else {
                return Err(Unsealed {
                    failure: Box::new(unheld(&format!(
                        "sealed argument {argument} names an audience row of {} the deployment has not filed",
                        declared.table
                    ))),
                    loading: self.online,
                });
            };
            if declared.file {
                let Some(id) = plain.as_str() else {
                    continue;
                };
                let audience_table = declared.table.clone();
                self.attach(store, entropy, id, (&audience_table, &row), (table, field))?;
                continue;
            }
            let asking = self.online;
            let Some(keys) = self.held.keys_mut() else {
                return Err(match self.unloaded() {
                    Ok(()) => Unsealed {
                        failure: Box::new(unheld(
                            "this device holds no key of the signed-in user's account",
                        )),
                        loading: true,
                    },
                    Err(failure) => failure.into(),
                });
            };
            let envelope = keys
                .seal(
                    entropy,
                    (&declared.table, &row),
                    (table, field),
                    &plain.encode(),
                    &|table, row| hosted(store, table, row),
                    asking,
                )
                .map_err(|unsealed| unsealed_of(&unsealed, &declared.table, &row))?;
            object.insert(argument.as_str(), Value::Bytes(envelope));
        }
        Ok(())
    }

    /// Whether the encoded `value` holds a record keyed by a sealed field or by a membership
    /// row's user or audience, read off the encoding without building it: an answer holding none
    /// has nothing for the sealer to open or note.
    fn names(&self, value: &[u8]) -> bool {
        self.keyed_in(&mut Reader::new(value), 0).unwrap_or(true)
    }

    fn keyed_in(&self, input: &mut Reader<'_>, depth: usize) -> Result<bool, value::Refusal> {
        let named = match input.clone().byte()? {
            Tag::ARRAY if depth < Limits::VALUE_NESTING => false,
            Tag::OBJECT if depth < Limits::VALUE_NESTING => true,
            Tag::ARRAY | Tag::OBJECT => return Ok(true),
            _ => {
                Value::skip(input)?;
                return Ok(false);
            }
        };
        input.byte()?;
        for _ in 0..input.count()? {
            if named {
                let key = input.text()?;
                if self
                    .fields
                    .values()
                    .flatten()
                    .any(|field| field.name == key)
                    || self
                        .readers
                        .values()
                        .any(|readers| readers.field == key || readers.audience == key)
                {
                    return Ok(true);
                }
            }
            if self.keyed_in(input, depth + 1)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// docs/spec/fields/sealed.yaml, Delivered: what `answer` becomes with every sealed field of
    /// each document it carries opened or refused: `Same` when none moved, `Unloaded` while a key
    /// it waits on loads.
    fn opened(&mut self, answer: &CoreAnswer) -> Opened {
        let CoreAnswer::Returned { value } = answer else {
            return Opened::Same;
        };
        let Some(store) = self.store.clone() else {
            return Opened::Same;
        };
        if !self.names(value) {
            return Opened::Same;
        }
        let Ok(mut decoded) = Value::decode(value) else {
            return Opened::Same;
        };
        let mut loading = false;
        self.numbers = None;
        match self.walk(&store, &mut decoded, 0, &mut loading) {
            Err(failure) => Opened::Changed(CoreAnswer::Failed { failure }),
            Ok(_) if loading => Opened::Unloaded,
            Ok(false) => Opened::Same,
            Ok(true) => Opened::Changed(CoreAnswer::Returned {
                value: decoded.encode(),
            }),
        }
    }

    /// docs/spec/fields/sealed.yaml, Delivered: `value`, the answer of a device action's
    /// `runQuery` or `runMutation`, with every sealed field of each document it carries opened, as
    /// the application's answer is; a key still loading refuses it `EMBEDDED_UNHELD`, as a sealed
    /// argument of that call does, since the action awaits a value.
    pub(crate) fn open(&mut self, value: &mut Value) -> Result<(), Failure> {
        if !self.sealing() {
            return Ok(());
        }
        let Some(store) = self.store.clone() else {
            return Ok(());
        };
        let mut loading = false;
        self.numbers = None;
        self.walk(&store, value, 0, &mut loading)?;
        if loading {
            return Err(unheld(
                "a sealed value this action read waits on a key the deployment has not answered",
            ));
        }
        Ok(())
    }

    /// What delivering `waiting` hands on now: `None` while it waits on a key, held here. A
    /// watch's publication supersedes every earlier one of it held or refused, so none lands
    /// after it (principles.Deterministic).
    pub(crate) fn deliver(&mut self, waiting: Withheld) -> Option<Withheld> {
        if !self.sealing() {
            return Some(waiting);
        }
        if let Withheld::Publish { watch, .. } = &waiting {
            self.supersede(*watch);
        }
        let opened = match &waiting {
            Withheld::Publish { answer, .. } | Withheld::Settle { answer, .. } => {
                self.opened(answer)
            }
        };
        let answer = match opened {
            Opened::Same => return Some(waiting),
            Opened::Unloaded => {
                self.waiting.push(waiting);
                return None;
            }
            Opened::Changed(answer) => answer,
        };
        Some(match waiting {
            Withheld::Publish {
                watch,
                at,
                answer: sealed,
            } => {
                if matches!(&answer, CoreAnswer::Failed { failure } if failure.code.as_deref() == Some("EMBEDDED_UNHELD"))
                {
                    self.refused.insert(
                        watch,
                        Withheld::Publish {
                            watch,
                            at,
                            answer: sealed,
                        },
                    );
                }
                Withheld::Publish { watch, at, answer }
            }
            Withheld::Settle { call, .. } => Withheld::Settle { call, answer },
        })
    }

    /// Drops what `watch` published before, held for a key or refused for one: its newer
    /// publication stands in their place.
    pub(crate) fn supersede(&mut self, watch: u32) {
        self.refused.remove(&watch);
        self.waiting.retain(
            |held| !matches!(held, Withheld::Publish { watch: each, .. } if *each == watch),
        );
    }

    /// The deliveries held for a key, and each watch's publication refused for one, handed back
    /// once a key moved: each delivers, or waits or refuses again.
    pub(crate) fn unheld(&mut self) -> Vec<Withheld> {
        let mut unheld = std::mem::take(&mut self.waiting);
        unheld.extend(std::mem::take(&mut self.refused).into_values());
        unheld
    }

    /// docs/spec/sync/keys.yaml, Added: a row a turn changed: a membership row this device holds
    /// is noted, and one a deployment's record delivered deleted while the audience's log names
    /// its user a member makes sealing to that audience wait for the `Remove`.
    pub(crate) fn changed(&mut self, store: &EmbeddedStore, row: &remote::ChangedRow) {
        let (table, id) = (row.table.as_str(), row.id.as_str());
        // docs/spec/sync/peers.yaml, Keyrings
        if !row.deleted
            && self.audience(table)
            && let Some(held) = hosted(store, table, id)
            && let Some(keys) = self.held.keys_mut()
        {
            self.keyed |= keys.met(table, &held);
        }
        let Some(readers) = self.readers.get(table) else {
            return;
        };
        let held = hosted(store, table, id).unwrap_or_else(|| id.to_owned());
        // A row a settlement or a release stops holding is no delete: only a deployment's record
        // of one is (docs/spec/storage/ids.md, Settled).
        if row.deleted {
            let Some((audience, user)) = self.members.remove(&(table.to_owned(), held.clone()))
            else {
                return;
            };
            self.unmembered.push(KeyringMember {
                members: table.to_owned(),
                member: held.clone(),
                audience: audience.clone(),
                user: user.clone(),
            });
            let row = hosted(store, &readers.table, &audience).unwrap_or(audience);
            let queued = store
                .remote()
                .envelope()
                .span()
                .map_or_default(|(_, newest)| newest.cast_unsigned());
            match self.held.keys_mut() {
                Some(keys) => keys.deleted(&readers.table, &row, &user, &held, queued),
                None => self.deletes.push(KeyringDeleted {
                    table: readers.table.clone(),
                    row,
                    user,
                    member: held,
                    at: None,
                    queued,
                }),
            }
            return;
        }
        let Some(filed) = RowId::decode(id)
            .and_then(|row| store.id().resolve(table, row).ok())
            .map(|filing| filing.id().to_owned())
        else {
            return;
        };
        if let Ok(Some(doc)) = store.doc().image(table, &filed) {
            let audience = doc.get(&readers.audience).and_then(Value::as_str);
            let user = doc.get(&readers.field).and_then(Value::as_str);
            self.member(store, table, &held, audience, user);
        }
    }

    /// docs/spec/sync/keys.yaml, Added: the membership row `id` of `table` held naming `audience`
    /// and `user`, kept in the store when it moved, and a delete of another row of that user there
    /// no longer pending.
    fn member(
        &mut self,
        store: &EmbeddedStore,
        table: &str,
        id: &str,
        audience: Option<&str>,
        user: Option<&str>,
    ) {
        let (Some(audience), Some(user), Some(readers)) = (audience, user, self.readers.get(table))
        else {
            return;
        };
        let named = (audience.to_owned(), user.to_owned());
        let held = self.members.get(&(table.to_owned(), id.to_owned()));
        if held != Some(&named) {
            self.remembered.push(KeyringMember {
                members: table.to_owned(),
                member: id.to_owned(),
                audience: audience.to_owned(),
                user: user.to_owned(),
            });
            self.members
                .insert((table.to_owned(), id.to_owned()), named);
        }
        if let Some(keys) = self.held.keys_mut() {
            let row =
                hosted(store, &readers.table, audience).unwrap_or_else(|| audience.to_owned());
            keys.delivered(&readers.table, &row, user, id);
        }
    }

    /// Whether `value` holds a document of a table with sealed fields, each opened in place.
    fn walk(
        &mut self,
        store: &EmbeddedStore,
        value: &mut Value,
        depth: usize,
        loading: &mut bool,
    ) -> Result<bool, Failure> {
        if depth > Limits::VALUE_NESTING {
            return Ok(false);
        }
        let mut moved = false;
        match value {
            Value::Array(items) => {
                for item in items {
                    moved |= self.walk(store, item, depth + 1, loading)?;
                }
            }
            Value::Object(object) => {
                let id = object.get("_id").and_then(Value::as_str);
                let table = id.and_then(|id| self.table_of(store, id));
                if let (Some(table), Some(id)) = (&table, id)
                    && let Some(readers) = self.readers.get(table)
                {
                    let audience = object.get(&readers.audience).and_then(Value::as_str);
                    let user = object.get(&readers.field).and_then(Value::as_str);
                    let (table, id) = (table.clone(), id.to_owned());
                    let (audience, user) = (audience.map(str::to_owned), user.map(str::to_owned));
                    self.member(store, &table, &id, audience.as_deref(), user.as_deref());
                }
                if let Some(table) = table
                    && self.fields.contains_key(&table)
                {
                    return self.document(store, &table, object, loading);
                }
                for (_, field) in object.iter_mut() {
                    moved |= self.walk(store, field, depth + 1, loading)?;
                }
            }
            _ => {}
        }
        Ok(moved)
    }

    /// The table with sealed fields, or the membership table, `id` names a row of.
    fn table_of(&mut self, store: &EmbeddedStore, id: &str) -> Option<String> {
        match RowId::decode(id)? {
            RowId::Minted { table, .. } => (self.fields.contains_key(table)
                || self.readers.contains_key(table))
            .then(|| table.to_owned()),
            RowId::Hosted { number, .. } => self
                .numbers
                .get_or_insert_with(|| {
                    self.fields
                        .keys()
                        .chain(self.readers.keys())
                        .filter_map(|table| {
                            let held = store.id().hosted().number(table).ok().flatten()?;
                            Some((held, table.clone()))
                        })
                        .collect()
                })
                .get(&number)
                .cloned(),
        }
    }

    fn document(
        &mut self,
        store: &EmbeddedStore,
        table: &str,
        object: &mut value::Object,
        loading: &mut bool,
    ) -> Result<bool, Failure> {
        let Some(fields) = self.fields.get(table) else {
            return Ok(false);
        };
        let mut moved = false;
        for field in fields {
            let Some(Value::Bytes(envelope)) = object.get(&field.name) else {
                continue;
            };
            let row = object
                .get(&field.audience)
                .and_then(Value::as_str)
                .and_then(|row| hosted(store, &field.table, row));
            let named = row.is_some();
            let (Some(keys), Some(row)) = (self.held.keys_mut(), row) else {
                if self.keying && named {
                    *loading = true;
                    continue;
                }
                self.pending = self.pending.saturating_add(1);
                return Err(unheld(&format!(
                    "this device holds no key of {table}.{}",
                    field.name
                )));
            };
            let plain = match keys.open(
                (&field.table, &row),
                (table, &field.name),
                envelope,
                self.online,
            ) {
                Ok(plain) => plain,
                Err(Unopened::Unloaded) => {
                    *loading = true;
                    continue;
                }
                Err(Unopened::Unheld(what)) => {
                    self.pending = self.pending.saturating_add(1);
                    return Err(unheld(&format!(
                        "this device holds no {what} of audience {}.{row}",
                        field.table
                    )));
                }
                Err(Unopened::Forged) => {
                    self.forged = self.forged.saturating_add(1);
                    return Err(sealed(
                        "forged",
                        &format!("{table}.{} does not authenticate", field.name),
                    ));
                }
            };
            let mut input = value::Reader::new(&plain);
            let Ok(opened) = Value::read(&mut input) else {
                self.shape = self.shape.saturating_add(1);
                return Err(sealed(
                    "shape",
                    &format!("{table}.{} holds no value", field.name),
                ));
            };
            if field
                .validator
                .refusal(&opened, &field.name, &|table| {
                    store.id().hosted().number(table).ok().flatten()
                })
                .is_some()
            {
                self.shape = self.shape.saturating_add(1);
                return Err(sealed(
                    "shape",
                    &format!("{table}.{} is not what its validator declares", field.name),
                ));
            }
            object.insert(field.name.as_str(), opened);
            moved = true;
        }
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    fn audience(&self, table: &str) -> bool {
        self.readers.values().any(|readers| readers.table == table)
            || self
                .fields
                .values()
                .flatten()
                .any(|field| field.table == table)
    }

    /// Whether `table` holds memberships, whose inserts the deployment never decides.
    pub(crate) fn membership(&self, table: &str) -> bool {
        self.readers.contains_key(table)
    }

    /// The user and audience fields of the membership table `table`, none for another table.
    pub(crate) fn named(&self, table: &str) -> Option<[String; 2]> {
        self.readers
            .get(table)
            .map(|readers| [readers.field.clone(), readers.audience.clone()])
    }

    /// The fields of `table` that name the audience a sealed field of it seals to.
    pub(crate) fn audienced(&self, table: &str) -> Vec<&str> {
        self.fields.get(table).map_or_else(Vec::new, |fields| {
            fields.iter().map(|field| field.audience.as_str()).collect()
        })
    }

    /// docs/spec/fields/sealed.yaml, Audience; docs/spec/sync/peers.yaml, Departed: each sealed
    /// field of `table`'s row that a run moved from the audience row `before` names to the one
    /// `after` names, still holding the envelope the run met, opened and sealed again to the
    /// destination's newest generation, as `(field, envelope met, envelope sealed again)`. A
    /// destination this device holds no generation of refuses the move
    /// `EMBEDDED_INVALID_ARGUMENT`; a key still to be answered while a session runs loads.
    #[inline(never)]
    pub(crate) fn reseal(
        &mut self,
        store: &EmbeddedStore,
        entropy: &mut Entropy,
        table: &str,
        before: &Value,
        after: &Value,
    ) -> Result<Vec<Resealed>, Unsealed> {
        let moved: Vec<(String, String, String, String, Vec<u8>)> = self
            .fields
            .get(table)
            .into_iter()
            .flatten()
            .filter(|field| !field.file)
            .filter_map(|field| {
                let from = before.get(&field.audience).and_then(Value::as_str)?;
                let to = after.get(&field.audience).and_then(Value::as_str)?;
                let Some(Value::Bytes(envelope)) = after.get(&field.name) else {
                    return None;
                };
                (from != to && before.get(&field.name) == after.get(&field.name)).then(|| {
                    (
                        field.name.clone(),
                        field.table.clone(),
                        from.to_owned(),
                        to.to_owned(),
                        envelope.clone(),
                    )
                })
            })
            .collect();
        if moved.is_empty() {
            return Ok(Vec::new());
        }
        let asking = self.online;
        let Some(keys) = self.held.keys_mut() else {
            return Err(match self.unloaded() {
                Ok(()) => Unsealed {
                    failure: Box::new(unheld(
                        "this device holds no key of the signed-in user's account",
                    )),
                    loading: true,
                },
                Err(failure) => failure.into(),
            });
        };
        let mut swaps = Vec::with_capacity(moved.len());
        for (field, audience, from, to, envelope) in moved {
            let (Some(from), Some(to)) = (
                hosted(store, &audience, &from),
                hosted(store, &audience, &to),
            ) else {
                return Err(Unsealed {
                    failure: Box::new(unheld(&format!(
                        "a move of {table}.{field} names an audience row of {audience} the deployment has not filed"
                    ))),
                    loading: asking,
                });
            };
            let plain = keys
                .open((&audience, &from), (table, &field), &envelope, asking)
                .map_err(|unopened| unsealed_of(&unopened, &audience, &from))?;
            let sealed = keys
                .seal(
                    entropy,
                    (&audience, &to),
                    (table, &field),
                    &plain,
                    &|table, row| hosted(store, table, row),
                    asking,
                )
                .map_err(|unopened| match unopened {
                    Unopened::Unloaded => unsealed_of(&unopened, &audience, &to),
                    Unopened::Unheld(_) | Unopened::Forged => Unsealed::from(refused(
                        "EMBEDDED_INVALID_ARGUMENT",
                        &format!(
                            "a move of {table}.{field} to audience {audience}.{to}, which this device holds no generation of to seal it again under"
                        ),
                    )),
                })?;
            swaps.push((field, envelope, sealed));
        }
        Ok(swaps)
    }

    /// docs/spec/sync/keys.yaml, Added: whether this device holds keys to owe a membership's
    /// `Add` or `Remove` to: not while `keys.state` loads, refused with what it answers.
    pub(crate) fn owable(&self) -> Result<bool, Failure> {
        if !self.sealing() || self.held.keys().is_some() {
            return Ok(true);
        }
        self.unloaded().map(|()| false)
    }

    /// docs/spec/sync/keys.yaml, Added: the audience and user each membership row this device's
    /// own commit `rows` inserted names, which it adds once it holds both, and each row `removed`
    /// held before the commit deleted it, which it removes; a row the deployment delivered never
    /// reaches this, and a write to a row the deployment filed is no insert, unless it moved the
    /// row to another user or audience than `moved` holds it named before: then it removes the
    /// row as it was and adds it as it is; each owed by the queued push `pushed` names.
    pub(crate) fn committed(
        &mut self,
        store: &EmbeddedStore,
        pushed: Option<&str>,
        rows: &[binding::WatchedDoc],
        removed: &[(String, Value)],
        moved: &[(String, String, Value)],
    ) {
        let Some(keys) = self.held.keys_mut() else {
            return;
        };
        let push = pushed
            .and_then(|mutation| store.remote().envelope().seq(mutation).ok().flatten())
            .map_or_default(i64::cast_unsigned);
        if push > 0 {
            keys.bind(push);
        }
        if removed.is_empty()
            && moved.is_empty()
            && !rows.iter().any(|row| self.readers.contains_key(&row.table))
        {
            return;
        }
        for (table, id, before) in moved {
            let Some(readers) = self.readers.get(table) else {
                continue;
            };
            let after = rows
                .iter()
                .find(|row| row.table == *table && row.id == *id)
                .and_then(|row| row.doc.as_ref());
            if let Some(after) = after
                && readers.moves(before, after)
            {
                owe(keys, store, readers, (table, id), before, (true, push));
                owe(keys, store, readers, (table, id), after, (false, push));
            }
        }
        for (table, doc) in removed {
            let Some(readers) = self.readers.get(table) else {
                continue;
            };
            if let Some(member) = doc.get("_id").and_then(Value::as_str) {
                owe(keys, store, readers, (table, member), doc, (true, push));
            }
        }
        for row in rows {
            let Some(readers) = self.readers.get(&row.table) else {
                continue;
            };
            if hosted(store, &row.table, &row.id).is_some() {
                continue;
            }
            if let Some(doc) = &row.doc {
                owe(
                    keys,
                    store,
                    readers,
                    (&row.table, &row.id),
                    doc,
                    (false, push),
                );
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Ordered: keeps what this turn's commits owe, online or not, so a
    /// close before the session answers loses no membership.
    pub(crate) fn keep(&mut self) -> Result<(), storage::StorageError> {
        let Some(store) = self.store.as_ref() else {
            return Ok(());
        };
        if !self.remembered.is_empty() || !self.unmembered.is_empty() || !self.deletes.is_empty() {
            let kept = KeyringsHeld {
                members: std::mem::take(&mut self.remembered),
                unmembered: std::mem::take(&mut self.unmembered),
                deleted: std::mem::take(&mut self.deletes),
                ..KeyringsHeld::default()
            };
            store.keyrings().keep(&store.identity().key(), &kept)?;
        }
        match self.held.keys_mut() {
            Some(keys) => keys.keep(store),
            None => Ok(()),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings: how many keeps moved a keyring this device holds, one
    /// past it once keys load and 0 before, so their load moves it too.
    pub(crate) fn moves(&self) -> u64 {
        self.held.keys().map_or_default(|keys| keys.moves + 1)
    }

    /// docs/spec/sync/peers.yaml, Keyrings: what this device holds of each keyring.
    pub(crate) fn tips(&self) -> Result<Vec<remote::link::wire::Tip>, storage::StorageError> {
        match (self.held.keys(), self.store.as_ref()) {
            (Some(keys), Some(store)) => keys.tips(store),
            _ => Ok(Vec::new()),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings: the key records a peer's tips show it lacks, and
    /// whether it holds what this device lacks.
    pub(crate) fn lacks(
        &self,
        far: &[remote::link::wire::Tip],
    ) -> Result<(Vec<remote::link::wire::Records>, bool), storage::StorageError> {
        match (self.held.keys(), self.store.as_ref()) {
            (Some(keys), Some(store)) => keys.lacks(store, far),
            _ => Ok((Vec::new(), false)),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings: a peer's sender ranges of the keyring `root`,
    /// answered with the records it lacks and this device's ranges.
    pub(crate) fn ranged(
        &self,
        root: &[u8; 32],
        far: &[remote::link::senders::Range],
    ) -> Result<Option<remote::link::wire::Records>, storage::StorageError> {
        match (self.held.keys(), self.store.as_ref()) {
            (Some(keys), Some(store)) => keys.ranged(store, root, far),
            _ => Ok(None),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings: a link's key records, taken as the deployment's
    /// answers of them are, and what they let this device append signed; whether a key moved.
    pub(crate) fn linked(
        &mut self,
        entropy: &mut Entropy,
        records: Vec<remote::link::wire::Records>,
    ) -> Result<bool, storage::StorageError> {
        let (Some(keys), Some(store)) = (self.held.keys_mut(), self.store.as_ref()) else {
            return Ok(false);
        };
        if records.is_empty() {
            return Ok(false);
        }
        let linked = keys.linked(store, records)?;
        let advanced = keys.advance(store, entropy)?;
        self.keyed |= linked || advanced;
        Ok(linked || advanced)
    }

    /// One keyring turn: the deployment's answers taken, what they let this device append signed,
    /// and whether a key moved.
    #[inline(never)]
    pub(crate) fn turn(
        &mut self,
        entropy: &mut Entropy,
        answers: Vec<remote::KeyringAnswer>,
    ) -> Result<bool, storage::StorageError> {
        let Some(store) = self.store.as_ref() else {
            return Ok(false);
        };
        let Some(keys) = self.held.keys_mut() else {
            return self.unsent_turn(&answers);
        };
        self.unsent = None;
        let answered = keys.answered(store, answers)?;
        let advanced = keys.advance(store, entropy)?;
        self.keyed |= answered || advanced;
        Ok(answered || advanced)
    }

    /// docs/spec/sync/keys.yaml, Ordered: while the keys are not loaded, the sender records the
    /// store holds unanswered are appended again from their kept bytes, opened once a partition,
    /// and their answers end the hold on the pushes. Whether the hold ended.
    fn unsent_turn(
        &mut self,
        answers: &[remote::KeyringAnswer],
    ) -> Result<bool, storage::StorageError> {
        self.unsent_open()?;
        match (self.unsent.as_mut(), self.store.as_ref()) {
            (Some(unsent), Some(store)) => unsent.answered(store, answers),
            _ => Ok(false),
        }
    }

    /// The unanswered sender records of the partition the store stands in, read once it is.
    fn unsent_open(&mut self) -> Result<(), storage::StorageError> {
        let (Some(store), Some(partition)) = (self.store.as_ref(), self.stood.as_deref()) else {
            return Ok(());
        };
        if self.sealing()
            && self
                .unsent
                .as_ref()
                .is_none_or(|unsent| unsent.partition() != partition)
        {
            self.unsent = Some(Unsent::open(store, partition)?);
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Unlocked: what `keys.state` answers, none while it waits on an
    /// answer the deployment or the slot may still give, refused `EMBEDDED_UNHELD` once neither
    /// can.
    pub(crate) fn status(&self) -> Result<Option<Status>, Failure> {
        if !self.sealing() {
            return Err(keyless());
        }
        match self.held.keys() {
            Some(keys) => Self::read(keys.status(self.answerable())),
            None => self.unloaded().map(|()| None),
        }
    }

    /// What `keys.devices` answers, as `keys.state` does.
    pub(crate) fn devices(&mut self) -> Result<Option<Vec<Listed>>, Failure> {
        if !self.sealing() {
            return Err(keyless());
        }
        let answerable = self.answerable();
        match self.held.keys_mut() {
            Some(keys) => Self::read(keys.devices(answerable)),
            None => self.unloaded().map(|()| None),
        }
    }

    /// docs/spec/sync/keys.yaml, Observed
    #[inline(never)]
    pub(crate) fn report(&mut self) -> KeysReport {
        let state = match self.status() {
            Err(_) if !self.sealing() => KeysState::Keyless,
            Err(failure) if failure.code.as_deref() == Some(UNHELD) => KeysState::Pending,
            Err(failure) => KeysState::Refused {
                code: failure.code.unwrap_or_else(|| REPLICATION.to_owned()),
                refusal: failure.refusal,
            },
            Ok(None) => KeysState::Loading,
            Ok(Some(status)) if status.unlocked => KeysState::Unlocked,
            Ok(Some(_)) => KeysState::Locked,
        };
        let devices = match self.devices() {
            Ok(Some(listed)) => listed
                .into_iter()
                .map(|listed| KeysDevice {
                    key: listed.device.to_vec(),
                    label: listed.name,
                    current: listed.current,
                })
                .collect(),
            _ => Vec::new(),
        };
        let count = |count: u64| i64::try_from(count).unwrap_or(i64::MAX);
        KeysReport {
            state,
            devices,
            keyrings: self.held.keys().map_or_default(Keys::rings),
            waiting: u32::try_from(self.waiting.len()).unwrap_or(u32::MAX),
            withheld: u32::try_from(self.refused.len()).unwrap_or(u32::MAX),
            forged: count(self.forged),
            shape: count(self.shape),
            pending: count(self.pending),
        }
    }

    fn read<T>(read: Read<T>) -> Result<Option<T>, Failure> {
        match read {
            Read::Held(held) => Ok(Some(held)),
            Read::Unloaded => Ok(None),
            Read::Unheld => Err(unheld(
                "the device's keys, which only the deployment answers",
            )),
            Read::Refused(failure) => Err(failure),
        }
    }

    /// Whether the deployment or the device key's slot may still answer what the keys wait on.
    fn answerable(&self) -> bool {
        self.online || self.keying
    }

    /// What unloaded keys answer: the failure that kept them from loading; loading while they may
    /// still load, their slot still to answer, the store moved since the keys last stood, or,
    /// online, the session's identity read still to answer the partition the store stands in; and
    /// refused `EMBEDDED_UNHELD` past all three, signed out or offline. Unloaded keys hold no
    /// read, so nothing the deployment sends after its identity answer loads them
    /// (docs/spec/sync/keys.yaml, Unlocked).
    fn unloaded(&self) -> Result<(), Failure> {
        if let Some((_, failure)) = self.held.failure() {
            return Err(failure.clone());
        }
        let moved = self.store.as_deref().is_some_and(|store| {
            !self
                .stood
                .as_deref()
                .is_some_and(|stood| store.identity().named(stood))
        });
        if self.keying || moved || (self.online && !self.identified) {
            return Ok(());
        }
        Err(unheld(
            "the device's keys, which only the deployment answers",
        ))
    }

    /// The deployment's reachability, the slot's answer or the session's identity answer moved,
    /// which what `_embedded/keys` reads depends on.
    pub(crate) fn reached(&mut self, online: bool, keying: bool, identified: bool) {
        if self.online != online || self.keying != keying || self.identified != identified {
            self.restated = true;
        }
        self.online = online;
        self.keying = keying;
        self.identified = identified;
    }

    /// docs/spec/sync/keys.yaml, Unlock: the act `text` names, started or continued.
    pub(crate) fn unlock(&mut self, entropy: &mut Entropy, text: &str) -> Moved {
        let online = self.online;
        self.moving(|keys| keys.unlock(entropy, text, online))
    }

    /// docs/spec/sync/keys.yaml, Invited: the invite act on the audience row `audience`, whose
    /// link `url` carries.
    pub(crate) fn invite(
        &mut self,
        entropy: &mut Entropy,
        store: &EmbeddedStore,
        audience: &str,
        url: &str,
    ) -> Moved {
        let name = self.audience_of(store, audience);
        let online = self.online;
        self.moving(|keys| keys.invite(entropy, name, url, online))
    }

    /// docs/spec/sync/peers.yaml, Room: the rooms of this device `device`, from the logs its keys
    /// verified.
    pub(crate) fn seated(&self, store: &Arc<EmbeddedStore>, device: &[u8; 32]) -> Vec<Seated> {
        let mut seated = self.held.keys().map_or_default(|keys| keys.seated(device));
        for seat in &mut seated {
            if let crate::rooms::Scope::Audience { audience } = &seat.scope {
                seat.tables = self.tables(&audience.0);
                seat.rule = self.ours(store, audience);
            }
        }
        seated
    }

    /// docs/spec/sync/peers.yaml, Scope; docs/spec/sync/keys.yaml, Approved
    pub(crate) fn account(&self, device: &[u8; 32]) -> Option<crate::rooms::Approval> {
        self.held.keys()?.account(device, self.own())
    }

    /// docs/spec/sync/peers.yaml, Scope, Checked, Projected
    pub(crate) fn own(&self) -> (remote::link::room::Tables, remote::link::room::Rule) {
        let audiences: BTreeSet<&str> = self
            .fields
            .values()
            .flatten()
            .map(|field| field.table.as_str())
            .chain(self.readers.values().map(|readers| readers.table.as_str()))
            .collect();
        let tables: remote::link::room::Tables = self
            .merged
            .iter()
            .filter(|(table, _)| {
                !audiences.contains(table.as_str())
                    && !self.fields.contains_key(*table)
                    && !self.readers.contains_key(*table)
            })
            .map(|(table, merged)| (table.clone(), merged.clone()))
            .collect();
        let owned: BTreeSet<String> = tables.keys().cloned().collect();
        (
            tables,
            std::rc::Rc::new(move |table: &str, _: &str, _: Option<&Value>| owned.contains(table)),
        )
    }

    /// docs/spec/sync/peers.yaml, Checked: the tables whose rows a room of the audience table
    /// `audience` may hold, each with its collaborative fields: the audience table and every table
    /// a sealed field of which names it.
    pub(crate) fn tables(&self, audience: &str) -> remote::link::room::Tables {
        self.merged
            .iter()
            .filter(|(table, _)| {
                *table == audience
                    || self
                        .fields
                        .get(*table)
                        .into_iter()
                        .flatten()
                        .any(|field| field.table == audience)
            })
            .map(|(table, merged)| (table.clone(), merged.clone()))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) fn rule(
        &self,
        audience: &(String, String),
        hosted: Hosted,
    ) -> remote::link::room::Rule {
        let named: BTreeMap<String, Vec<String>> = self
            .fields
            .iter()
            .map(|(table, fields)| {
                let named = fields
                    .iter()
                    .filter(|field| field.table == audience.0)
                    .map(|field| field.audience.clone())
                    .collect::<Vec<_>>();
                (table.clone(), named)
            })
            .filter(|(_, named)| !named.is_empty())
            .collect();
        let audience = audience.clone();
        std::rc::Rc::new(move |table: &str, row: &str, value: Option<&Value>| {
            if table == audience.0 && hosted(table, row).as_deref() == Some(audience.1.as_str()) {
                return true;
            }
            let Some(Value::Object(object)) = value else {
                return false;
            };
            named.get(table).into_iter().flatten().any(|field| {
                object
                    .get(field)
                    .and_then(|named| match named {
                        Value::String(id) => hosted(&audience.0, id),
                        _ => None,
                    })
                    .as_deref()
                    == Some(audience.1.as_str())
            })
        })
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) fn ours(
        &self,
        store: &Arc<EmbeddedStore>,
        audience: &(String, String),
    ) -> remote::link::room::Rule {
        let store = Arc::clone(store);
        self.rule(
            audience,
            Box::new(move |table: &str, id: &str| hosted(&store, table, id)),
        )
    }

    /// The audience table and hosted row the id `id` names: a row of a table a membership table
    /// names as its audience.
    fn audience_of(&self, store: &EmbeddedStore, id: &str) -> Option<(String, String)> {
        let mut tables = self.readers.values().map(|readers| readers.table.as_str());
        let table = match RowId::decode(id)? {
            RowId::Minted { table, .. } => tables.find(|each| *each == table)?.to_owned(),
            RowId::Hosted { number, .. } => tables
                .find(|each| store.id().hosted().number(each).ok().flatten() == Some(number))?
                .to_owned(),
        };
        let row = hosted(store, &table, id)?;
        Some((table, row))
    }

    /// Hands each link a minted invite owes to `host`'s share, once the store keeps its seed: the
    /// link leaves the device, so a restart registers it (docs/spec/sync/keys.yaml, Invited).
    ///
    /// # Errors
    /// A store that could not keep the seed, which presents nothing.
    pub(crate) fn present(&mut self, host: &mut dyn Share) -> Result<(), storage::StorageError> {
        if self.held.keys().is_some_and(Keys::sharing) {
            self.keep()?;
        }
        if let Some(keys) = self.held.keys_mut() {
            keys.present(host);
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Leave: the other devices of this account a room's proof convicts,
    /// as the rooms hold them this turn; a set that moved keys a turn, which removes them.
    pub(crate) fn convicted(&mut self, devices: BTreeSet<[u8; 32]>) {
        if let Some(keys) = self.held.keys_mut()
            && keys.convict(devices)
        {
            self.keyed = true;
        }
    }

    /// docs/spec/sync/keys.yaml, Leave: this account's device `device` removed.
    pub(crate) fn remove(&mut self, entropy: &mut Entropy, device: &str) -> Moved {
        if std::mem::take(&mut self.left) {
            return Moved::Done;
        }
        let online = self.online;
        self.moving(|keys| keys.leave(entropy, device, online))
    }

    fn moving(&mut self, act: impl FnOnce(&mut Keys) -> Moved) -> Moved {
        if !self.sealing() {
            return Moved::Refused("EMBEDDED_DEFINITION", keyless().message);
        }
        let Some(keys) = self.held.keys_mut() else {
            return match (self.unloaded(), self.held.failure()) {
                (Ok(()), _) => Moved::Waits,
                (Err(failure), Some((code, _))) => Moved::Refused(code, failure.message),
                (Err(_), None) => Moved::Refused(
                    "EMBEDDED_UNHELD",
                    "this device holds no keys of its account yet".to_owned(),
                ),
            };
        };
        let before = keys.appends_signed();
        let moved = act(keys);
        self.keyed |= keys.appends_signed() != before;
        moved
    }

    /// What the recovery slot is asked this turn (docs/spec/sync/keys.yaml, Recovery).
    pub(crate) fn recovery_wanted(&mut self) -> Option<Wanted> {
        self.held.keys_mut()?.recovery_wanted()
    }

    /// The recovery slot holds `code` for the account root `root`, or none; whether the keys took
    /// it as the code their account's root waited on, which the next keyring advance signs.
    pub(crate) fn slotted(&mut self, root: &value::Digest, code: Option<&seal::Code>) -> bool {
        let Some(keys) = self.held.keys_mut() else {
            return false;
        };
        let rooting = code.is_some_and(|code| keys.recover(root, code));
        keys.slotted(root, code);
        rooting
    }

    /// This device's slots were emptied after its removal: its keys are let go, and the next held
    /// seed is a fresh device's.
    pub(crate) fn left(&mut self, result: Result<(), String>) {
        let Some(keys) = self.held.keys_mut() else {
            return;
        };
        keys.left(result);
        if keys.leaving() {
            self.held = Held::Unloaded;
            self.left = true;
        }
        self.restated = true;
    }

    /// Whether what `_embedded/keys` reads moved since this was last asked.
    pub(crate) fn restated(&mut self) -> bool {
        let keys = self.held.keys_mut().is_some_and(Keys::restated);
        std::mem::take(&mut self.restated) | keys
    }

    /// Whether a keyring answer moved since this was last asked.
    pub(crate) fn keyed(&mut self) -> bool {
        std::mem::take(&mut self.keyed)
    }

    /// Whether a sealed file's read loaded for a key since this was last asked.
    pub(crate) fn file_waited(&mut self) -> bool {
        std::mem::take(&mut self.file_waited)
    }

    /// What the driver holds and sends for the keys, none while no key is held, and whether the
    /// keys were loaded since it was last told.
    pub(crate) fn wanted(
        &mut self,
    ) -> (
        BTreeMap<String, remote::KeyringRead>,
        Vec<remote::KeyringAppend>,
        bool,
    ) {
        let reloaded = std::mem::take(&mut self.reloaded);
        if self.held.keys().is_none() && self.unsent_open().is_err() {
            self.unsent = None;
        }
        match (self.held.keys_mut(), self.unsent.as_mut()) {
            (Some(keys), _) => (keys.reads(), keys.appends(), reloaded),
            (None, Some(unsent)) => (BTreeMap::new(), unsent.appends(), reloaded),
            (None, None) => (BTreeMap::new(), Vec::new(), reloaded),
        }
    }
}

/// docs/spec/sync/keys.yaml, Added: what `store`'s queued pushes owe `keys`: each membership row a
/// push inserted, from its after-image, and each one a push deleted, from the row as it stood
/// before, the image an earlier queued push left of it or the deployment's own copy.
fn queued(readers: &BTreeMap<String, Readers>, store: &EmbeddedStore, keys: &mut Keys) {
    let envelope = store.remote().envelope();
    let mut images: BTreeMap<(String, String), Value> = BTreeMap::new();
    let mut named: BTreeSet<(bool, String, String, u64)> = BTreeSet::new();
    let mut previous: Option<(i64, String)> = None;
    let mut owing = |keys: &mut Keys, table: &str, member: &str, doc: &Value, owed: (bool, u64)| {
        let Some(readers) = readers.get(table) else {
            return;
        };
        let Some(user) = doc.get(&readers.field).and_then(Value::as_str) else {
            return;
        };
        let (removed, push) = owed;
        named.insert((removed, member.to_owned(), user.to_owned(), push));
        if !keys.settles(removed, member, user, push) {
            owe(keys, store, readers, (table, member), doc, owed);
        }
    };
    while let Ok(Some(queued)) =
        envelope.whole(previous.as_ref().map(|(seq, id)| (*seq, id.as_str())))
    {
        let push = queued.push;
        let seq = push.commit_seq.cast_unsigned();
        let inserted: BTreeSet<(&str, &str)> = push
            .inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect();
        for insert in &push.inserts {
            if !readers.contains_key(&insert.table) {
                continue;
            }
            let written = push.after_images.iter().find_map(|image| match image {
                storage::push::Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                } if *table == insert.table && *row_id == insert.local_id => Some(value),
                _ => None,
            });
            if let Some(doc) = written {
                owing(keys, &insert.table, &insert.local_id, doc, (false, seq));
            }
        }
        for image in push.after_images {
            match image {
                storage::push::Image::Deleted { table, row_id } => {
                    if !readers.contains_key(&table) {
                        continue;
                    }
                    let before = match images.remove(&(table.clone(), row_id.clone())) {
                        Some(doc) => Some(doc),
                        None => store.remote().doc().base(&table, &row_id).ok().flatten(),
                    };
                    if let Some(doc) = before {
                        owing(keys, &table, &row_id, &doc, (true, seq));
                    }
                }
                storage::push::Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                } if readers.contains_key(&table) => {
                    if !inserted.contains(&(table.as_str(), row_id.as_str())) {
                        let before = match images.get(&(table.clone(), row_id.clone())) {
                            Some(doc) => Some(doc.clone()),
                            None => store.remote().doc().base(&table, &row_id).ok().flatten(),
                        };
                        if let (Some(before), Some(readers)) = (before, readers.get(&table))
                            && readers.moves(&before, &value)
                        {
                            owing(keys, &table, &row_id, &before, (true, seq));
                            owing(keys, &table, &row_id, &value, (false, seq));
                        }
                    }
                    images.insert((table, row_id), value);
                }
                storage::push::Image::Value { .. } => {}
            }
        }
        previous = Some((push.commit_seq, push.mutation_id));
    }
    keys.sweep(&named);
}

/// docs/spec/sync/keys.yaml, Added: the membership `doc`, the row `member` of its membership table,
/// owed to `keys` by the queued push of commit sequence `push` as an `Add` of the user it names,
/// or with `removed` its `Remove`, from the length of the audience's log this device holds now.
fn owe(
    keys: &mut Keys,
    store: &EmbeddedStore,
    readers: &Readers,
    member: (&str, &str),
    doc: &Value,
    (removed, push): (bool, u64),
) {
    let audience = doc.get(&readers.audience).and_then(Value::as_str);
    let user = doc.get(&readers.field).and_then(Value::as_str);
    let (Some(audience), Some(user)) = (audience, user) else {
        return;
    };
    let at = keys.length(&readers.table, hosted(store, &readers.table, audience));
    keys.owe(storage::KeyringOwed {
        table: readers.table.clone(),
        row: audience.to_owned(),
        user: user.to_owned(),
        verified: readers.verified,
        removed,
        members: member.0.to_owned(),
        member: member.1.to_owned(),
        push,
        at,
        settled: false,
    });
}

/// The hosted id of `table`'s row `id`, once the deployment filed one.
fn hosted(store: &EmbeddedStore, table: &str, id: &str) -> Option<String> {
    let row = RowId::decode(id)?;
    let hosted_id = matches!(row, RowId::Hosted { .. });
    store
        .id()
        .resolve(table, row)
        .ok()?
        .hosted()
        .or_else(|| hosted_id.then(|| id.to_owned()))
}

/// The name an account root gives the signed-in user, as the deployment's keyrings module does:
/// its Convex Auth user, else its token's identifier.
fn principal(store: &EmbeddedStore) -> Result<Option<String>, storage::StorageError> {
    if let Some(user) = store.identity().user()? {
        return Ok(Some(user));
    }
    let (_, identity) = store.identity().read()?;
    Ok(identity
        .as_ref()
        .and_then(|identity| identity.get("tokenIdentifier"))
        .and_then(Value::as_str)
        .map(str::to_owned))
}
