//! docs/spec/fields/sealed.yaml, Call, Delivered, Unkeyed; docs/spec/sync/keys.yaml, Held; docs/spec/sync/sealer.yaml, Declared

mod files;
mod kept;
mod keys;
mod unsent;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::{CoreAnswer, Failure, KeysDevice, KeysReport, KeysState};
use seal::Entropy;
use storage::{EmbeddedStore, KeyringDeleted, KeyringMember, KeyringsHeld, ReadSpec, StorageError};
use value::{Limits, Reader, RowId, Tag, Validator, Value};

pub(crate) use files::{Plain, Unread};
pub(crate) use kept::{Kept, Place, marked};
#[cfg(feature = "counters")]
pub use keys::Bench;
pub use keys::Share;
use keys::{Keys, Unopened};
pub(crate) use keys::{Listed, Moved, Read, Seated, Status, Wanted};
#[cfg(feature = "counters")]
pub use unsent::Resent;
use unsent::Unsent;

/// docs/spec/sync/keys.yaml, Invited
#[derive(Default)]
pub(crate) struct Shares(pub(crate) Vec<(String, String)>);

impl Share for Shares {
    fn share(&mut self, link: &str, token: &str) {
        self.0.push((link.to_owned(), token.to_owned()));
    }
}

/// docs/spec/sync/keys.yaml, Unlocked; docs/spec/sync/sealer.yaml, Restated
pub(crate) const KEYS: &str = "_keys";

/// docs/spec/sync/peers.yaml, Projected
pub(crate) type Hosted = Box<dyn Fn(&str, &str) -> Option<String>>;

/// docs/spec/sync/sealer.yaml, Declared
struct Field {
    name: String,
    /// docs/spec/sync/sealer.yaml, Declared
    audience: String,
    table: String,
    validator: Validator,
    /// docs/spec/fields/sealed.yaml, File
    file: bool,
}

/// docs/spec/sync/sealer.yaml, Declared
struct Readers {
    field: String,
    audience: String,
    table: String,
    verified: bool,
}

impl Readers {
    /// docs/spec/sync/keys.yaml, Added
    fn moves(&self, before: &Value, after: &Value) -> bool {
        [&self.field, &self.audience]
            .into_iter()
            .any(|field| before.get(field) != after.get(field))
    }
}

/// docs/spec/fields/sealed.yaml, Attached
pub(crate) struct Attachment {
    id: String,
    audience: (String, String),
    place: (String, String),
}

/// docs/spec/fields/sealed.yaml, Unkeyed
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

/// docs/spec/sync/sealer.yaml, Walked; docs/spec/fields/sealed.yaml, Delivered
#[derive(Default)]
struct Walked {
    loading: bool,
    unopened: u64,
}

/// docs/spec/sync/peers.yaml, Departed
pub(crate) type Resealed = (String, Vec<u8>, Vec<u8>);

/// docs/spec/sync/sealer.yaml, Withheld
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
    /// docs/spec/sync/sealer.yaml, Stood; docs/spec/runtime/kernel.yaml, Gated
    Unnamed {
        changes: u32,
    },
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
            Self::Unloaded | Self::Unnamed { .. } | Self::Failed { .. } => None,
        }
    }

    fn keys_mut(&mut self) -> Option<&mut Keys> {
        match self {
            Self::Loaded(keys) => Some(keys),
            Self::Unloaded | Self::Unnamed { .. } | Self::Failed { .. } => None,
        }
    }

    const fn failure(&self) -> Option<(&'static str, &Failure)> {
        match self {
            Self::Failed { code, failure } => Some((*code, failure)),
            Self::Unloaded | Self::Unnamed { .. } | Self::Loaded(_) => None,
        }
    }

    fn unload(&mut self) {
        if matches!(self, Self::Loaded(_)) {
            *self = Self::Unloaded;
        }
    }
}

/// docs/spec/sync/sealer.yaml, Walked
enum Opened {
    Same,
    Changed(CoreAnswer),
    /// docs/spec/fields/sealed.yaml, Delivered
    Kept(CoreAnswer),
    Unloaded,
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent event a turn or a read answers, not a state of one machine"
)]
pub(crate) struct Sealer {
    fields: BTreeMap<String, Vec<Field>>,
    /// docs/spec/sync/peers.yaml, Checked
    merged: BTreeMap<String, BTreeSet<String>>,
    readers: BTreeMap<String, Readers>,
    /// docs/spec/sync/sealer.yaml, Walked
    named: BTreeSet<String>,
    /// docs/spec/sync/keys.yaml, Sealer
    sealers: BTreeSet<String>,
    /// docs/spec/sync/sealer.yaml, Walked
    numbers: Option<BTreeMap<u32, String>>,
    store: Option<Arc<EmbeddedStore>>,
    held: Held,
    /// docs/spec/sync/sealer.yaml, Stood
    pub(crate) online: bool,
    /// docs/spec/sync/sealer.yaml, Stood
    pub(crate) keying: bool,
    /// docs/spec/sync/sealer.yaml, Stood
    pub(crate) identified: bool,
    /// docs/spec/sync/sealer.yaml, Stood
    stood: Option<String>,
    /// docs/spec/sync/sealer.yaml, Turn
    keyed: bool,
    /// docs/spec/sync/keys.yaml, Held
    reloaded: bool,
    waiting: Vec<Withheld>,
    /// docs/spec/fields/sealed.yaml, Delivered; docs/spec/sync/sealer.yaml, Withheld
    unopened: BTreeMap<u32, Withheld>,
    /// docs/spec/sync/sealer.yaml, Withheld
    file_waited: bool,
    /// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Noted
    members: BTreeMap<(String, String), (String, String)>,
    /// docs/spec/sync/sealer.yaml, Noted
    remembered: Vec<KeyringMember>,
    unmembered: Vec<KeyringMember>,
    /// docs/spec/sync/sealer.yaml, Noted
    deletes: Vec<KeyringDeleted>,
    /// docs/spec/sync/sealer.yaml, Stood
    label: String,
    /// docs/spec/sync/keys.yaml, Unlocked; docs/spec/sync/sealer.yaml, Restated
    restated: bool,
    /// docs/spec/sync/keys.yaml, Leave
    left: bool,
    /// docs/spec/sync/keys.yaml, Observed; docs/spec/sync/sealer.yaml, Counted
    forged: u64,
    shape: u64,
    pending: u64,
    /// docs/spec/sync/keys.yaml, Ordered
    unsent: Option<Unsent>,
}

/// docs/spec/fields/sealed.yaml, Unkeyed
#[cold]
#[optimize(size)]
#[inline(never)]
fn unsealed_of(unsealed: &Unopened, table: &str, row: &str) -> Unsealed {
    let (what, loading) = match *unsealed {
        Unopened::Unloaded => ("answer", true),
        Unopened::Unheld(what) => (what, false),
        Unopened::Forged => ("verified keyring", false),
        Unopened::Unsuited(suite) => {
            return Unsealed::from(sealed(
                "unsuited",
                &format!(
                    "audience {table}.{row}'s keyring holds an entry of suite {suite}, which this version does not read"
                ),
            ));
        }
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

/// docs/spec/errors/codes.yaml, Invariant; docs/spec/sync/sealer.yaml, Stood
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
    /// docs/spec/sync/sealer.yaml, Declared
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
        let named =
            fields
                .values()
                .flatten()
                .map(|field| field.name.clone())
                .chain(readers.values().flat_map(|readers: &Readers| {
                    [readers.field.clone(), readers.audience.clone()]
                }))
                .collect();
        Self {
            fields,
            merged,
            readers,
            named,
            sealers,
            ..Self::default()
        }
    }

    /// docs/spec/sync/keys.yaml, Labeled; docs/spec/sync/sealer.yaml, Stood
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

    /// docs/spec/sync/sealer.yaml, Declared
    pub(crate) fn sealing(&self) -> bool {
        !self.fields.is_empty()
    }

    /// docs/spec/sync/sealer.yaml, Stood
    pub(crate) fn stand(
        &mut self,
        store: &Arc<EmbeddedStore>,
        seed: Option<&seal::Seed>,
        changes: u32,
    ) -> bool {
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
        let partition = store.standing().key();
        if self.stood.as_ref() != Some(&partition) {
            self.held = Held::Unloaded;
            self.restated = true;
            self.stood = Some(partition.clone());
        }
        if self
            .held
            .keys()
            .is_some_and(|keys| keys.partition() == partition)
            || matches!(self.held, Held::Unnamed { changes: unnamed } if unnamed == changes)
        {
            return false;
        }
        self.held.unload();
        let Some(seed) = seed else {
            return false;
        };
        let loaded = crate::broken::stepped(store, |step| {
            Ok(self.load(step, (partition, changes), seed))
        });
        loaded.unwrap_or_else(|error| self.fail(error.code(), error.into()))
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    fn held_audiences(
        &self,
        store: &storage::Step<'_>,
    ) -> Result<Vec<(String, String)>, StorageError> {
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

    /// docs/engineering/size.yaml, Compiles; docs/spec/sync/sealer.yaml, Stood
    #[inline(never)]
    fn load(
        &mut self,
        store: &storage::Step<'_>,
        (partition, changes): (String, u32),
        seed: &seal::Seed,
    ) -> bool {
        let user = match principal(store) {
            Ok(Some(user)) => user,
            Ok(None) => {
                if self.held.failure().is_some() {
                    self.restated = true;
                }
                self.held = Held::Unnamed { changes };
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
        if let Err(error) = self.queued(store) {
            return self.fail(error.code(), error.into());
        }
        self.reloaded |= self.held.keys().is_some();
        self.held.keys().is_some()
    }

    /// docs/spec/sync/sealer.yaml, Stood
    fn fail(&mut self, code: &'static str, failure: Failure) -> bool {
        if self.held.failure().is_none_or(|(_, held)| *held != failure) {
            self.held = Held::Failed { code, failure };
            self.restated = true;
        }
        false
    }

    /// docs/spec/sync/keys.yaml, Added
    pub(crate) fn withheld(
        &self,
        store: &storage::Step<'_>,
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

    /// docs/spec/sync/sealer.yaml, Owes; docs/spec/sync/keys.yaml, Added
    fn queued(&mut self, store: &storage::Step<'_>) -> Result<(), storage::StorageError> {
        if let Some(keys) = self.held.keys_mut() {
            queued(&self.readers, store, keys)?;
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Call, Unkeyed
    #[inline(never)]
    pub(crate) fn seal(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        sealed: &[crate::handlers::SealedArg],
        args: &mut Value,
    ) -> Result<Vec<Attachment>, Unsealed> {
        let mut attaching = Vec::new();
        let Value::Object(object) = args else {
            return Ok(attaching);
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
                .refusal(plain, argument, &|table| store.id().hosted().number(table))
                .map_err(Failure::from)?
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
                attaching.push(Attachment {
                    id: id.to_owned(),
                    audience: (declared.table.clone(), row),
                    place: (table.clone(), field.clone()),
                });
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
        Ok(attaching)
    }

    /// docs/spec/sync/sealer.yaml, Walked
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
            if named && self.named.contains(input.text()?) {
                return Ok(true);
            }
            if self.keyed_in(input, depth + 1)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// docs/spec/fields/sealed.yaml, Delivered; docs/spec/sync/sealer.yaml, Walked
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
        let mut walked = Walked::default();
        self.numbers = None;
        let moved = crate::broken::stepped(&store, |step| {
            Ok(self.walk(step, &mut decoded, 0, &mut walked))
        })
        .unwrap_or_else(|error| Err(error.into()));
        let kept = walked.unopened > 0;
        if !walked.loading && moved.is_ok() {
            self.pending = self.pending.saturating_add(walked.unopened);
        }
        match moved {
            Err(failure) => Opened::Changed(CoreAnswer::Failed { failure }),
            Ok(_) if walked.loading => Opened::Unloaded,
            Ok(false) if kept => Opened::Kept(answer.clone()),
            Ok(false) => Opened::Same,
            Ok(true) if kept => Opened::Kept(CoreAnswer::Returned {
                value: decoded.encode(),
            }),
            Ok(true) => Opened::Changed(CoreAnswer::Returned {
                value: decoded.encode(),
            }),
        }
    }

    /// docs/spec/fields/sealed.yaml, Delivered; docs/spec/sync/sealer.yaml, Walked
    pub(crate) fn open(&mut self, value: &mut Value) -> Result<(), Failure> {
        if !self.sealing() {
            return Ok(());
        }
        let Some(store) = self.store.clone() else {
            return Ok(());
        };
        let mut walked = Walked::default();
        self.numbers = None;
        crate::broken::stepped(&store, |step| Ok(self.walk(step, value, 0, &mut walked)))
            .map_err(Failure::from)??;
        if walked.loading {
            return Err(unheld(
                "a sealed value this action read waits on a key the deployment has not answered",
            ));
        }
        self.pending = self.pending.saturating_add(walked.unopened);
        Ok(())
    }

    /// docs/spec/sync/sealer.yaml, Withheld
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
        let (answer, kept) = match opened {
            Opened::Same => return Some(waiting),
            Opened::Unloaded => {
                self.waiting.push(waiting);
                return None;
            }
            Opened::Changed(answer) => (answer, false),
            Opened::Kept(answer) => (answer, true),
        };
        Some(match waiting {
            Withheld::Publish {
                watch,
                at,
                answer: sealed,
            } => {
                if kept {
                    self.unopened.insert(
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

    /// docs/spec/sync/sealer.yaml, Withheld
    pub(crate) fn supersede(&mut self, watch: u32) {
        self.unopened.remove(&watch);
        self.waiting.retain(
            |held| !matches!(held, Withheld::Publish { watch: each, .. } if *each == watch),
        );
    }

    /// docs/spec/sync/sealer.yaml, Withheld
    pub(crate) fn unheld(&mut self) -> Vec<Withheld> {
        let mut unheld = std::mem::take(&mut self.waiting);
        unheld.extend(std::mem::take(&mut self.unopened).into_values());
        unheld
    }

    /// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Noted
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
        // docs/spec/storage/ids.md, Settled; docs/spec/sync/sealer.yaml, Noted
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
            let queued = crate::broken::stepped(store, |step| step.remote().envelope().span())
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
            .and_then(|row| {
                crate::broken::stepped(store, |step| step.id().resolve(table, row)).ok()
            })
            .map(|filing| filing.id().to_owned())
        else {
            return;
        };
        if let Ok(Some(doc)) = crate::broken::stepped(store, |step| step.doc().image(table, &filed))
        {
            let audience = doc.get(&readers.audience).and_then(Value::as_str);
            let user = doc.get(&readers.field).and_then(Value::as_str);
            self.member(store, table, &held, audience, user);
        }
    }

    /// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Noted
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

    /// docs/spec/sync/sealer.yaml, Walked
    fn walk(
        &mut self,
        store: &storage::Step<'_>,
        value: &mut Value,
        depth: usize,
        walked: &mut Walked,
    ) -> Result<bool, Failure> {
        if depth > Limits::VALUE_NESTING {
            return Ok(false);
        }
        let mut moved = false;
        match value {
            Value::Array(items) => {
                for item in items {
                    moved |= self.walk(store, item, depth + 1, walked)?;
                }
            }
            Value::Object(object) => {
                let id = object.get("_id").and_then(Value::as_str);
                let table = match id {
                    Some(id) => self.table_of(store, id)?,
                    None => None,
                };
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
                    return self.document(store, &table, object, walked);
                }
                for (_, field) in object.iter_mut() {
                    moved |= self.walk(store, field, depth + 1, walked)?;
                }
            }
            _ => {}
        }
        Ok(moved)
    }

    /// docs/spec/sync/sealer.yaml, Walked
    fn table_of(&mut self, store: &storage::Step<'_>, id: &str) -> Result<Option<String>, Failure> {
        let Some(row) = RowId::decode(id) else {
            return Ok(None);
        };
        Ok(match row {
            RowId::Minted { table, .. } => (self.fields.contains_key(table)
                || self.readers.contains_key(table))
            .then(|| table.to_owned()),
            RowId::Hosted { number, .. } => {
                if self.numbers.is_none() {
                    let mut numbers = BTreeMap::new();
                    for table in self.fields.keys().chain(self.readers.keys()) {
                        if let Some(held) = store.id().hosted().number(table)? {
                            numbers.insert(held, table.clone());
                        }
                    }
                    self.numbers = Some(numbers);
                }
                self.numbers
                    .as_ref()
                    .and_then(|numbers| numbers.get(&number))
                    .cloned()
            }
        })
    }

    fn document(
        &mut self,
        store: &storage::Step<'_>,
        table: &str,
        object: &mut value::Object,
        walked: &mut Walked,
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
                    walked.loading = true;
                    continue;
                }
                // docs/spec/fields/sealed.yaml, Delivered
                walked.unopened = walked.unopened.saturating_add(1);
                continue;
            };
            let plain = match keys.open(
                (&field.table, &row),
                (table, &field.name),
                envelope,
                self.online,
            ) {
                Ok(plain) => plain,
                Err(Unopened::Unloaded) => {
                    walked.loading = true;
                    continue;
                }
                Err(Unopened::Unheld(_)) => {
                    walked.unopened = walked.unopened.saturating_add(1);
                    continue;
                }
                Err(Unopened::Forged) => {
                    self.forged = self.forged.saturating_add(1);
                    return Err(sealed(
                        "forged",
                        &format!("{table}.{} does not authenticate", field.name),
                    ));
                }
                Err(Unopened::Unsuited(suite)) => {
                    return Err(sealed(
                        "unsuited",
                        &format!(
                            "{table}.{} is sealed under suite {suite}, which this version does not read",
                            field.name
                        ),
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
                    store.id().hosted().number(table)
                })?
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

    /// docs/spec/fields/sealed.yaml, Opened
    pub(crate) fn places(&self, table: &str, row: &Value) -> Vec<(Vec<u8>, Place)> {
        self.fields
            .get(table)
            .into_iter()
            .flatten()
            .filter(|field| !field.file)
            .filter_map(|field| {
                let Some(Value::Bytes(envelope)) = row.get(&field.name) else {
                    return None;
                };
                let audience = row.get(&field.audience).and_then(Value::as_str)?;
                Some((
                    envelope.clone(),
                    Place {
                        audience: (field.table.clone(), audience.to_owned()),
                        table: table.to_owned(),
                        field: field.name.clone(),
                    },
                ))
            })
            .collect()
    }

    /// docs/spec/fields/sealed.yaml, Opened, Call
    pub(crate) fn argued(
        &self,
        sealed: &[crate::handlers::SealedArg],
        args: &Value,
    ) -> Vec<(Vec<u8>, Place)> {
        sealed
            .iter()
            .filter_map(|argument| {
                let Some(Value::Bytes(envelope)) = args.get(&argument.name) else {
                    return None;
                };
                let (table, field) = argument.placed.as_ref()?;
                let declared = self
                    .fields
                    .get(table)?
                    .iter()
                    .find(|held| held.name == *field && !held.file)?;
                let audience = args.get(&argument.audience).and_then(Value::as_str)?;
                Some((
                    envelope.clone(),
                    Place {
                        audience: (declared.table.clone(), audience.to_owned()),
                        table: table.clone(),
                        field: field.clone(),
                    },
                ))
            })
            .collect()
    }

    /// docs/spec/fields/sealed.yaml, Opened
    pub(crate) fn sealed_field(&self, table: &str, field: &str) -> bool {
        self.fields
            .get(table)
            .is_some_and(|fields| fields.iter().any(|held| held.name == field && !held.file))
    }

    /// docs/spec/fields/sealed.yaml, Opened, Unkeyed
    pub(crate) fn open_placed(
        &mut self,
        store: &storage::Step<'_>,
        place: &Place,
        envelope: &[u8],
    ) -> Result<Value, Unsealed> {
        let (audience, row) = (&place.audience.0, &place.audience.1);
        let Some(hosted) = hosted(store, audience, row) else {
            return Err(Unsealed {
                failure: Box::new(unheld(&format!(
                    "{}.{} names an audience row of {audience} the deployment has not filed",
                    place.table, place.field
                ))),
                loading: self.online,
            });
        };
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
        let plain = keys
            .open(
                (audience, &hosted),
                (&place.table, &place.field),
                envelope,
                asking,
            )
            .map_err(|unopened| unsealed_of(&unopened, audience, &hosted))?;
        Value::read(&mut Reader::new(&plain)).map_err(|_| {
            self.shape = self.shape.saturating_add(1);
            Unsealed::from(sealed(
                "shape",
                &format!("{}.{} holds no value", place.table, place.field),
            ))
        })
    }

    /// docs/spec/fields/sealed.yaml, Image, Unkeyed
    pub(crate) fn seal_written(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        (table, field): (&str, &str),
        row: &Value,
        plain: &Value,
    ) -> Result<Vec<u8>, Unsealed> {
        let Some(declared) = self
            .fields
            .get(table)
            .and_then(|fields| fields.iter().find(|held| held.name == field))
        else {
            return Err(refused(
                "EMBEDDED_DEFINITION",
                &format!("{table}.{field} is no sealed field of the schema"),
            )
            .into());
        };
        if declared
            .validator
            .refusal(plain, field, &|table| store.id().hosted().number(table))
            .map_err(Failure::from)?
            .is_some()
        {
            return Err(refused(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("ctx.open's result written to {table}.{field} is not what its validator declares"),
            )
            .into());
        }
        let audience = declared.table.clone();
        let Some(row) = row
            .get(&declared.audience)
            .and_then(Value::as_str)
            .and_then(|row| hosted(store, &audience, row))
        else {
            return Err(Unsealed {
                failure: Box::new(unheld(&format!(
                    "{table}.{field} names an audience row of {audience} the deployment has not filed"
                ))),
                loading: self.online,
            });
        };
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
        keys.seal(
            entropy,
            (&audience, &row),
            (table, field),
            &plain.encode(),
            &|table, row| hosted(store, table, row),
            asking,
        )
        .map_err(|unsealed| unsealed_of(&unsealed, &audience, &row))
    }

    /// docs/spec/sync/peers.yaml, Keyrings; docs/spec/sync/keys.yaml, Gone
    pub(crate) fn audience(&self, table: &str) -> bool {
        self.readers.values().any(|readers| readers.table == table)
            || self
                .fields
                .values()
                .flatten()
                .any(|field| field.table == table)
    }

    /// docs/spec/sync/sealer.yaml, Declared
    pub(crate) fn membership(&self, table: &str) -> bool {
        self.readers.contains_key(table)
    }

    /// docs/spec/sync/sealer.yaml, Declared
    pub(crate) fn named(&self, table: &str) -> Option<[String; 2]> {
        self.readers
            .get(table)
            .map(|readers| [readers.field.clone(), readers.audience.clone()])
    }

    /// docs/spec/sync/sealer.yaml, Declared
    pub(crate) fn audienced(&self, table: &str) -> Vec<&str> {
        self.fields.get(table).map_or_else(Vec::new, |fields| {
            fields.iter().map(|field| field.audience.as_str()).collect()
        })
    }

    /// docs/spec/fields/sealed.yaml, Audience; docs/spec/sync/peers.yaml, Departed
    #[inline(never)]
    pub(crate) fn reseal(
        &mut self,
        store: &storage::Step<'_>,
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
            let sealed = resealed(
                keys,
                entropy,
                [(&audience, &from), (&audience, &to)],
                (table, &field),
                &envelope,
                &|table, row| hosted(store, table, row),
                asking,
            )?;
            swaps.push((field, envelope, sealed));
        }
        Ok(swaps)
    }

    /// docs/spec/sync/keys.yaml, Generation
    pub(crate) fn removable(
        &self,
        store: &storage::Step<'_>,
        table: &str,
        before: &Value,
    ) -> Result<(), Failure> {
        let (Some(readers), Some(keys)) = (self.readers.get(table), self.held.keys()) else {
            return Ok(());
        };
        let audience = before.get(&readers.audience).and_then(Value::as_str);
        let user = before.get(&readers.field).and_then(Value::as_str);
        let (Some(audience), Some(user)) = (audience, user) else {
            return Ok(());
        };
        match hosted(store, &readers.table, audience) {
            Some(row) => rekeyable(keys, (&readers.table, &row), user),
            None => Ok(()),
        }
    }

    /// docs/spec/sync/keys.yaml, Added
    pub(crate) fn owable(&self) -> Result<bool, Failure> {
        if !self.sealing() || self.held.keys().is_some() {
            return Ok(true);
        }
        self.unloaded().map(|()| false)
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(crate) fn binds(&self) -> bool {
        self.held.keys().is_some()
    }

    /// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Owes
    pub(crate) fn committed(
        &mut self,
        store: &EmbeddedStore,
        seq: Option<i64>,
        rows: &[binding::WatchedDoc],
        removed: &[(String, Value)],
        moved: &[(String, String, Value)],
    ) {
        let Some(keys) = self.held.keys_mut() else {
            return;
        };
        let push = seq.map_or_default(i64::cast_unsigned);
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

    /// docs/spec/sync/keys.yaml, Ordered
    pub(crate) fn keep(&mut self, step: &storage::Step<'_>) -> Result<bool, storage::StorageError> {
        self.flush(step)?;
        let told = self.held.keys_mut().is_some_and(Keys::told);
        self.keyed |= told;
        Ok(told)
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn flush(&mut self, store: &storage::Step<'_>) -> Result<(), storage::StorageError> {
        if self.store.is_none() {
            return Ok(());
        }
        if !self.remembered.is_empty() || !self.unmembered.is_empty() || !self.deletes.is_empty() {
            let kept = KeyringsHeld {
                members: std::mem::take(&mut self.remembered),
                unmembered: std::mem::take(&mut self.unmembered),
                deleted: std::mem::take(&mut self.deletes),
                ..KeyringsHeld::default()
            };
            let written = store.keyrings().keep(&store.standing().key(), &kept);
            if written.is_err() {
                self.remembered = kept.members;
                self.unmembered = kept.unmembered;
                self.deletes = kept.deleted;
            }
            written?;
        }
        match self.held.keys_mut() {
            Some(keys) => keys.keep(store),
            None => Ok(()),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn moves(&self) -> u64 {
        self.held.keys().map_or_default(|keys| keys.moves + 1)
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Keyrings
    #[cfg(feature = "counters")]
    pub(crate) fn hold(
        &mut self,
        store: &Arc<EmbeddedStore>,
        seed: &seal::Seed,
        user: &str,
    ) -> Result<(), String> {
        let held = store
            .keyrings()
            .held("bench")
            .map_err(|error| error.to_string())?;
        let keys = Keys::load("bench".to_owned(), user.to_owned(), seed, held)
            .map_err(|error| error.to_string())?;
        self.store = Some(Arc::clone(store));
        self.held = Held::Loaded(Box::new(keys));
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn tips(&self) -> Result<Vec<remote::link::wire::Tip>, storage::StorageError> {
        match (self.held.keys(), self.store.as_ref()) {
            (Some(keys), Some(store)) => crate::broken::stepped(store, |step| keys.tips(step)),
            _ => Ok(Vec::new()),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn lacks(
        &self,
        far: &[remote::link::wire::Tip],
    ) -> Result<(Vec<remote::link::wire::Records>, bool), storage::StorageError> {
        match (self.held.keys(), self.store.as_ref()) {
            (Some(keys), Some(store)) => {
                crate::broken::stepped(store, |step| keys.lacks(step, far))
            }
            _ => Ok((Vec::new(), false)),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn ranged(
        &self,
        root: &[u8; 32],
        far: &[remote::link::senders::Range],
    ) -> Result<Option<remote::link::wire::Records>, storage::StorageError> {
        match (self.held.keys(), self.store.as_ref()) {
            (Some(keys), Some(store)) => {
                crate::broken::stepped(store, |step| keys.ranged(step, root, far))
            }
            _ => Ok(None),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings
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
        crate::broken::stepped(store, |step| {
            keys.linked(step, records)?;
            keys.advance(step, entropy)
        })?;
        let moved = keys.told();
        self.keyed |= moved;
        Ok(moved)
    }

    /// docs/spec/sync/sealer.yaml, Turn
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
        crate::broken::stepped(store, |step| {
            keys.answered(step, answers)?;
            keys.advance(step, entropy)
        })?;
        let moved = keys.told();
        self.keyed |= moved;
        Ok(moved)
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn unsent_turn(
        &mut self,
        answers: &[remote::KeyringAnswer],
    ) -> Result<bool, storage::StorageError> {
        self.unsent_open()?;
        match (self.unsent.as_mut(), self.store.as_ref()) {
            (Some(unsent), Some(store)) => {
                crate::broken::stepped(store, |step| unsent.answered(step, answers))
            }
            _ => Ok(false),
        }
    }

    /// docs/spec/sync/keys.yaml, Ordered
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
            self.unsent = Some(crate::broken::stepped(store, |step| {
                Unsent::open(step, partition)
            })?);
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Unlocked
    pub(crate) fn status(&self) -> Result<Option<Status>, Failure> {
        if !self.sealing() {
            return Err(keyless());
        }
        match self.held.keys() {
            Some(keys) => Self::read(keys.status(self.answerable())),
            None => self.unloaded().map(|()| None),
        }
    }

    /// docs/spec/sync/keys.yaml, Unlocked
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
            withheld: u32::try_from(self.unopened.len()).unwrap_or(u32::MAX),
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

    /// docs/spec/sync/sealer.yaml, Stood
    fn answerable(&self) -> bool {
        self.online || self.keying
    }

    /// docs/spec/sync/keys.yaml, Unlocked; docs/spec/sync/sealer.yaml, Stood
    fn unloaded(&self) -> Result<(), Failure> {
        if let Some((_, failure)) = self.held.failure() {
            return Err(failure.clone());
        }
        let moved = self.store.as_deref().is_some_and(|store| {
            !self
                .stood
                .as_deref()
                .is_some_and(|stood| store.standing().named(stood))
        });
        if self.keying || moved || (self.online && !self.identified) {
            return Ok(());
        }
        Err(unheld(
            "the device's keys, which only the deployment answers",
        ))
    }

    /// docs/spec/sync/sealer.yaml, Stood
    pub(crate) fn reached(&mut self, online: bool, keying: bool, identified: bool) {
        if self.online != online || self.keying != keying || self.identified != identified {
            self.restated = true;
        }
        self.online = online;
        self.keying = keying;
        self.identified = identified;
    }

    /// docs/spec/sync/keys.yaml, Unlock
    pub(crate) fn unlock(&mut self, entropy: &mut Entropy, text: &str) -> Moved {
        let online = self.online;
        self.moving(|keys| keys.unlock(entropy, text, online))
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(crate) fn invite(
        &mut self,
        entropy: &mut Entropy,
        store: &storage::Step<'_>,
        audience: &str,
        url: &str,
    ) -> Moved {
        let name = match self.audience_of(store, audience) {
            Ok(name) => name,
            Err(error) => return Moved::Refused(error.code(), error.message()),
        };
        let online = self.online;
        self.moving(|keys| keys.invite(entropy, name, url, online))
    }

    /// docs/spec/sync/peers.yaml, Room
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

    /// docs/spec/sync/peers.yaml, Checked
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

    /// docs/spec/sync/sealer.yaml, Declared
    fn audience_of(
        &self,
        store: &storage::Step<'_>,
        id: &str,
    ) -> Result<Option<(String, String)>, storage::StorageError> {
        let mut tables = self.readers.values().map(|readers| readers.table.as_str());
        let Some(decoded) = RowId::decode(id) else {
            return Ok(None);
        };
        let table = match decoded {
            RowId::Minted { table, .. } => {
                let Some(table) = tables.find(|each| *each == table) else {
                    return Ok(None);
                };
                table.to_owned()
            }
            RowId::Hosted { number, .. } => {
                let mut found = None;
                for each in tables {
                    if store.id().hosted().number(each)? == Some(number) {
                        found = Some(each.to_owned());
                        break;
                    }
                }
                let Some(table) = found else {
                    return Ok(None);
                };
                table
            }
        };
        Ok(hosted(store, &table, id).map(|row| (table, row)))
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(crate) fn present(
        &mut self,
        step: &storage::Step<'_>,
        host: &mut dyn Share,
    ) -> Result<(), storage::StorageError> {
        if self.held.keys().is_some_and(Keys::sharing) {
            self.flush(step)?;
        }
        if let Some(keys) = self.held.keys_mut() {
            keys.present(host);
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Leave
    pub(crate) fn convicted(&mut self, devices: BTreeSet<[u8; 32]>) {
        if let Some(keys) = self.held.keys_mut()
            && keys.convict(devices)
        {
            self.keyed = true;
        }
    }

    /// docs/spec/sync/keys.yaml, Leave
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

    /// docs/spec/sync/keys.yaml, Recovery
    pub(crate) fn recovery_wanted(&mut self) -> Option<Wanted> {
        self.held.keys_mut()?.recovery_wanted()
    }

    /// docs/spec/sync/keys.yaml, Recovery
    pub(crate) fn slotted(&mut self, root: &value::Digest, code: Option<&seal::Code>) -> bool {
        let Some(keys) = self.held.keys_mut() else {
            return false;
        };
        let rooting = code.is_some_and(|code| keys.recover(root, code));
        keys.slotted(root, code);
        rooting
    }

    /// docs/spec/sync/keys.yaml, Leave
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

    /// docs/spec/sync/sealer.yaml, Restated
    pub(crate) fn restated(&mut self) -> bool {
        let keys = self.held.keys_mut().is_some_and(Keys::restated);
        std::mem::take(&mut self.restated) | keys
    }

    /// docs/spec/sync/sealer.yaml, Turn
    pub(crate) fn keyed(&mut self) -> bool {
        std::mem::take(&mut self.keyed)
    }

    /// docs/spec/sync/sealer.yaml, Withheld
    pub(crate) fn file_waited(&mut self) -> bool {
        std::mem::take(&mut self.file_waited)
    }

    /// docs/spec/sync/sealer.yaml, Asked; docs/spec/sync/keys.yaml, Held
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

/// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Owes
fn queued(
    readers: &BTreeMap<String, Readers>,
    store: &storage::Step<'_>,
    keys: &mut Keys,
) -> Result<(), storage::StorageError> {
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
    while let Some(queued) =
        envelope.whole(previous.as_ref().map(|(seq, id)| (*seq, id.as_str())))?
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
                        None => store.remote().doc().base(&table, &row_id)?,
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
                            None => store.remote().doc().base(&table, &row_id)?,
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
    Ok(())
}

/// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Owes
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

/// docs/spec/sync/keys.yaml, Generation
fn rekeyable(keys: &Keys, audience: (&str, &str), user: &str) -> Result<(), Failure> {
    match keys.outpaced(&(audience.0.to_owned(), audience.1.to_owned()), user) {
        Some(suite) => Err(sealed(
            "unsuited",
            &format!(
                "a removal of {user} from audience {}.{} would re-key it to a member account whose log holds an entry of suite {suite}, which this version does not read",
                audience.0, audience.1
            ),
        )),
        None => Ok(()),
    }
}

/// docs/spec/fields/sealed.yaml, Audience, Suited
fn resealed(
    keys: &mut Keys,
    entropy: &mut Entropy,
    [from, to]: [(&str, &str); 2],
    place: (&str, &str),
    envelope: &[u8],
    resolve: keys::Resolve<'_>,
    asking: bool,
) -> Result<Vec<u8>, Unsealed> {
    let plain = keys
        .open(from, place, envelope, asking)
        .map_err(|unopened| unsealed_of(&unopened, from.0, from.1))?;
    keys.seal(entropy, to, place, &plain, resolve, asking)
        .map_err(|unopened| match unopened {
            Unopened::Unloaded | Unopened::Unsuited(_) => unsealed_of(&unopened, to.0, to.1),
            Unopened::Unheld(_) | Unopened::Forged => Unsealed::from(refused(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "a move of {}.{} to audience {}.{}, which this device holds no generation of to seal it again under",
                    place.0, place.1, to.0, to.1
                ),
            )),
        })
}

/// docs/spec/sync/sealer.yaml, Noted
fn hosted(store: &EmbeddedStore, table: &str, id: &str) -> Option<String> {
    let row = RowId::decode(id)?;
    let hosted_id = matches!(row, RowId::Hosted { .. });
    crate::broken::stepped(store, |step| step.id().resolve(table, row))
        .ok()?
        .hosted()
        .or_else(|| hosted_id.then(|| id.to_owned()))
}

/// docs/spec/sync/keys.yaml, Module, Rooted
fn principal(store: &storage::Step<'_>) -> Result<Option<String>, storage::StorageError> {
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
