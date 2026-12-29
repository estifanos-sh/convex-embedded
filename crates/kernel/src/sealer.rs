//! docs/spec/fields/sealed.yaml, Call, Delivered, Unkeyed; docs/spec/sync/keys.yaml, Held; docs/spec/sync/sealer.yaml, Declared

mod files;
mod kept;
mod keys;
pub(crate) mod queue;
mod unsent;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::{CoreAnswer, Failure, KeysDevice, KeysReport, KeysState};
use remote::link::room::Resolve;
use rustc_hash::FxHashSet;
use seal::Entropy;
use storage::{EmbeddedStore, FileSeal, KeyringDeleted, KeyringMember, KeyringsHeld, StorageError};
use value::{Limits, Reader, RowId, Tag, Validator, Value};

pub(crate) use files::{Plain, Unread};
pub(crate) use kept::{Inputs, Kept, Marked, Place, marked};

/// docs/spec/sync/keys.yaml, Resealed
pub(crate) type Swaps = Vec<(Vec<u8>, Vec<u8>)>;
pub use keys::Share;
use keys::{Keys, Lacked, Unopened};
pub(crate) use keys::{Listed, Moved, Read, Seated, Status, Unverified, Wanted};
#[cfg(feature = "counters")]
pub use queue::Carriers;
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
pub(crate) type Hosted =
    Box<dyn Fn(&Resolve<'_>, &str, &str) -> Result<Option<String>, StorageError>>;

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
    /// docs/spec/sync/sealer.yaml, Declared
    fn member<'v>(&self, row: &'v Value) -> Option<(&'v str, &'v str)> {
        let audience = row.get(&self.audience).and_then(Value::as_str)?;
        let user = row.get(&self.field).and_then(Value::as_str)?;
        Some((audience, user))
    }

    /// docs/spec/sync/keys.yaml, Moved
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

/// docs/spec/sync/keys.yaml, Owed, Gone
#[derive(Default)]
pub(crate) struct Unseated {
    pub(crate) removed: Vec<(String, Value)>,
    pub(crate) moved: Vec<(String, String, Value)>,
    pub(crate) unhoused: FxHashSet<(String, String)>,
}

/// docs/spec/fields/sealed.yaml, Unkeyed
pub(crate) struct Unsealed {
    pub(crate) failure: Box<Failure>,
    pub(crate) unready: Option<crate::handlers::Unready>,
}

impl From<Failure> for Unsealed {
    fn from(failure: Failure) -> Self {
        Self {
            failure: Box::new(failure),
            unready: None,
        }
    }
}

/// docs/spec/sync/sealer.yaml, Walked; docs/spec/fields/sealed.yaml, Delivered
#[derive(Default)]
struct Walked {
    loading: bool,
    unopened: u64,
    /// docs/spec/sync/keys.yaml, Sender
    lacking: Option<Lacked>,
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
        call: crate::calls::CallId,
        answer: CoreAnswer,
    },
}

/// docs/spec/sync/sealer.yaml, Stood
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Deployment {
    #[default]
    Unreached,
    Reached,
    /// docs/spec/sync/keys.yaml, Unlocked
    Identified,
}

/// docs/spec/sync/sealer.yaml, Stood
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Stance {
    pub(crate) deployment: Deployment,
    /// docs/spec/sync/keys.yaml, Slot
    pub(crate) keying: bool,
}

impl Stance {
    const fn online(self) -> bool {
        !matches!(self.deployment, Deployment::Unreached)
    }

    const fn identified(self) -> bool {
        matches!(self.deployment, Deployment::Identified)
    }
}

/// docs/spec/sync/keys.yaml, Unlocked
enum Held {
    Unloaded {
        phase: Unready,
        /// docs/spec/sync/sealer.yaml, Needed, Walked
        unmet: BTreeSet<(String, String)>,
    },
    Loaded(Box<Keys>),
}

/// docs/spec/sync/keys.yaml, Unlocked
#[derive(Default)]
enum Unready {
    #[default]
    Unloaded,
    /// docs/spec/sync/sealer.yaml, Stood; docs/spec/runtime/kernel.yaml, Gated
    Unnamed { changes: u32 },
    Failed {
        code: &'static str,
        failure: Failure,
    },
    /// docs/spec/storage/end.md, Failed; docs/spec/sync/sealer.yaml, Stood
    Unread,
    /// docs/spec/runtime/kernel.yaml, Slotted
    Unslotted,
}

impl Default for Held {
    fn default() -> Self {
        Self::Unloaded {
            phase: Unready::Unloaded,
            unmet: BTreeSet::new(),
        }
    }
}

impl Held {
    fn keys(&self) -> Option<&Keys> {
        match self {
            Self::Loaded(keys) => Some(keys),
            Self::Unloaded { .. } => None,
        }
    }

    fn keys_mut(&mut self) -> Option<&mut Keys> {
        match self {
            Self::Loaded(keys) => Some(keys),
            Self::Unloaded { .. } => None,
        }
    }

    const fn phase(&self) -> Option<&Unready> {
        match self {
            Self::Unloaded { phase, .. } => Some(phase),
            Self::Loaded(_) => None,
        }
    }

    const fn failure(&self) -> Option<(&'static str, &Failure)> {
        match self.phase() {
            Some(Unready::Failed { code, failure }) => Some((*code, failure)),
            _ => None,
        }
    }

    /// docs/spec/sync/sealer.yaml, Needed, Walked
    fn wait(&mut self, next: Unready) {
        match self {
            Self::Unloaded { phase, .. } => *phase = next,
            Self::Loaded(_) => {
                *self = Self::Unloaded {
                    phase: next,
                    unmet: BTreeSet::new(),
                }
            }
        }
    }

    fn unload(&mut self) {
        if matches!(self, Self::Loaded(_)) {
            *self = Self::default();
        }
    }
}

/// docs/spec/sync/sealer.yaml, Walked
enum Opened {
    Same,
    Changed(CoreAnswer),
    /// docs/spec/fields/sealed.yaml, Delivered
    Kept(CoreAnswer),
    /// docs/spec/sync/keys.yaml, Sender
    Lacked(Lacked, CoreAnswer),
    Unloaded,
}

/// docs/spec/sync/keys.yaml, Borne
pub(crate) struct Seat {
    pub(crate) membership: (String, String),
    pub(crate) audience: (String, String),
    pub(crate) user: String,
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
    /// docs/spec/sync/peers.yaml, Scope
    audiences: Arc<BTreeMap<String, binding::AudienceDef>>,
    /// docs/spec/fields/sealed.yaml, Audience
    keyed_tables: BTreeMap<String, (String, Value)>,
    /// docs/spec/sync/keys.yaml, Paged
    context: usize,
    /// docs/spec/sync/sealer.yaml, Walked
    named: BTreeSet<String>,
    /// docs/spec/sync/keys.yaml, Sealer
    sealers: BTreeSet<String>,
    /// docs/spec/sync/sealer.yaml, Walked
    numbers: Option<BTreeMap<u32, String>>,
    held: Held,
    /// docs/spec/sync/sealer.yaml, Stood
    loads: u64,
    /// docs/spec/sync/sealer.yaml, Stood
    stance: Stance,
    /// docs/spec/sync/sealer.yaml, Stood
    stood: Option<String>,
    /// docs/spec/sync/sealer.yaml, Turn
    keyed: bool,
    /// docs/spec/sync/keys.yaml, Held
    reloaded: bool,
    /// docs/spec/sync/sealer.yaml, Needed
    sessions: u64,
    waiting: Vec<Withheld>,
    /// docs/spec/fields/sealed.yaml, Delivered; docs/spec/sync/sealer.yaml, Withheld
    withheld: BTreeMap<u32, (Option<Lacked>, Withheld)>,
    /// docs/spec/sync/sealer.yaml, Withheld
    file_waited: bool,
    /// docs/spec/sync/keys.yaml, Sender; docs/spec/sync/sealer.yaml, Withheld
    lacking: BTreeSet<Lacked>,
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
    unopened: u64,
    /// docs/spec/sync/keys.yaml, Withheld
    unsent: Option<Unsent>,
    /// docs/spec/sync/keys.yaml, Borne
    queue: queue::Queue,
    /// docs/spec/runtime/dispatch.yaml, Harness
    #[cfg(feature = "counters")]
    placed: std::cell::Cell<u64>,
    /// docs/spec/sync/sealer.yaml, Noted; docs/spec/storage/lifecycle.yaml, Owed
    noting: std::collections::VecDeque<storage::Owed<remote::ChangedRow>>,
    /// docs/spec/sync/sealer.yaml, Asked; docs/spec/storage/lifecycle.yaml, Owed
    asking: storage::Owed<()>,
}

/// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
pub(crate) type Hosts = BTreeMap<(String, String), String>;

/// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
type Resolver<'a, E> = dyn Fn(&str, &str) -> Result<Option<String>, E> + 'a;

/// docs/spec/sync/sealer.yaml, Asked; docs/spec/sync/keys.yaml, Held
pub(crate) type Asks = (remote::KeyringReads, Vec<remote::KeyringAppend>, bool);

/// docs/spec/sync/peers.yaml, Room, Keyrings
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) load: u64,
    pub(crate) keeps: u64,
    pub(crate) seats: u64,
    pub(crate) audiences: u64,
}

/// docs/spec/sync/sealer.yaml, Noted
struct Noted {
    met: Option<(String, String)>,
    member: Option<Note>,
}

/// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Noted
enum Note {
    Deleted {
        table: String,
        held: String,
        row: String,
        queued: u64,
    },
    Written {
        table: String,
        held: String,
        audience: Option<String>,
        user: Option<String>,
        row: Option<String>,
    },
}

/// docs/spec/fields/sealed.yaml, Unkeyed
#[cold]
#[optimize(size)]
#[inline(never)]
fn unsealed_of(unsealed: &Unopened, table: &str, row: &str) -> Unsealed {
    let (what, loading) = match *unsealed {
        Unopened::Unloaded => ("answer", true),
        Unopened::Unheld(what) => (what, false),
        Unopened::Forged | Unopened::Lacked(_) => ("verified keyring", false),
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
        unready: loading.then_some(crate::handlers::Unready::Unlanded),
    }
}

/// docs/spec/fields/sealed.yaml, Image
fn admitted(
    declared: &Field,
    store: &storage::Step<'_>,
    (table, field): (&str, &str),
    plain: &Value,
) -> Result<(), Failure> {
    if store.ids().refusal(&declared.validator, plain)?.is_some() {
        return Err(refused(
            "EMBEDDED_INVALID_ARGUMENT",
            &format!("the value written to {table}.{field} is not what its validator declares"),
        ));
    }
    Ok(())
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
pub(crate) fn refused(code: &str, message: &str) -> Failure {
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

/// docs/spec/fields/sealed.yaml, Call, Bound
type Veiled<'a> = (&'a Validator, String, (String, String), bool);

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
        let mut keyed_tables = BTreeMap::new();
        let mut audiences = BTreeMap::new();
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
            if let Some(audience) = &table.audience {
                audiences.insert(table.name.clone(), audience.clone());
            }
            if let Some(keyed) = &table.keyed {
                keyed_tables.insert(
                    table.name.clone(),
                    (keyed.field.clone(), keyed.keyed.clone()),
                );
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
                .chain(audiences.values().map(|audience| audience.field.clone()))
                .collect();
        Self {
            fields,
            merged,
            readers,
            audiences: Arc::new(audiences),
            keyed_tables,
            named,
            sealers,
            ..Self::default()
        }
    }

    /// docs/spec/sync/keys.yaml, Paged
    pub(crate) fn sized(mut self, context: usize) -> Self {
        self.context = context;
        self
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
        !self.audiences.is_empty() || !self.readers.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/sealer.yaml, Stood
    pub(crate) fn unload(&mut self) {
        self.held.unload();
    }

    /// docs/spec/mutations/revisions.yaml, Called
    pub(crate) fn keys_of(&self, partition: &str) -> bool {
        self.held
            .keys()
            .is_some_and(|keys| keys.partition() == partition)
    }

    /// docs/spec/sync/sealer.yaml, Stood
    pub(crate) fn stand(
        &mut self,
        store: &EmbeddedStore,
        (broken, budget): (&mut crate::broken::Broken, &mut storage::Owed<()>),
        seed: Option<&seal::Seed>,
        changes: u32,
        left: &mut dyn FnMut(Withheld),
    ) -> bool {
        if !self.sealing() {
            return false;
        }
        let partition = store.identity().key();
        if self.stood.as_ref() != Some(&partition) {
            // docs/spec/sync/sealer.yaml, Withheld
            std::mem::take(&mut self.waiting)
                .into_iter()
                .chain(
                    std::mem::take(&mut self.withheld)
                        .into_values()
                        .map(|(_, kept)| kept),
                )
                .for_each(left);
            self.held = Held::default();
            self.restated = true;
            self.queue = queue::Queue::default();
            self.stood = Some(partition.clone());
        }
        if self.keys_of(&partition)
            || matches!(self.held.phase(), Some(Unready::Unnamed { changes: unnamed }) if *unnamed == changes)
        {
            return false;
        }
        self.held.unload();
        let Some(seed) = seed else {
            return false;
        };
        broken
            .read(store, budget, |step| {
                self.load(step, (partition, changes), seed)
            })
            .unwrap_or_default()
    }

    /// docs/engineering/size.yaml, Compiles; docs/spec/sync/sealer.yaml, Stood
    #[inline(never)]
    fn load(
        &mut self,
        store: &storage::Step<'_>,
        (partition, changes): (String, u32),
        seed: &seal::Seed,
    ) -> Result<bool, StorageError> {
        let user = match store.identity().principal() {
            Ok(Some(user)) => user,
            Ok(None) => {
                if self.held.failure().is_some() {
                    self.restated = true;
                }
                self.held.wait(Unready::Unnamed { changes });
                return Ok(false);
            }
            Err(error) => return self.unread(error),
        };
        let mut held = match store.keyrings().held(&partition) {
            Ok(held) => held,
            Err(error) => return self.unread(error),
        };
        for member in std::mem::take(&mut held.members) {
            self.members
                .entry((member.members, member.member))
                .or_insert((member.audience, member.user));
        }
        held.deleted.extend(self.deletes.iter().cloned());
        let seated = match seatings(&self.readers, store, &user, !held.proposed.is_empty()) {
            Ok(seated) => seated,
            Err(error) => return self.unread(error),
        };
        let unread = std::cell::RefCell::new(None);
        let resolve = |table: &str, row: &str| {
            named(store, table, row).unwrap_or_else(|error| {
                unread.borrow_mut().get_or_insert(error);
                None
            })
        };
        let loaded = Keys::load(partition, user, seed, held, (&resolve, &seated));
        if let Some(error) = unread.into_inner() {
            return self.unread(error);
        }
        let mut keys = match loaded {
            Ok(keys) => keys,
            Err(error) => return Ok(self.fail(INVARIANT, unloaded(&error))),
        };
        keys.keyed_tables.clone_from(&self.keyed_tables);
        keys.context = self.context;
        if self.held.failure().is_some() {
            self.restated = true;
        }
        self.loads += 1;
        let unmet = match std::mem::replace(&mut self.held, Held::Loaded(Box::new(keys))) {
            Held::Unloaded { unmet, .. } => unmet,
            Held::Loaded(_) => BTreeSet::new(),
        };
        let mut unread = None;
        if let Some(keys) = self.held.keys_mut() {
            keys.restored(store.writes().last().ok().flatten().unwrap_or_default());
            keys.label(&self.label);
            self.sessions += 1;
            keys.session = self.sessions;
            keys.sealers.clone_from(&self.sealers);
            // docs/spec/sync/sealer.yaml, Needed
            for (table, row) in unmet {
                self.keyed |= keys.met(&table, &row);
            }
            for ((table, id), (audience, user)) in &self.members {
                if let Some(readers) = self.readers.get(table) {
                    match named(store, &readers.table, audience) {
                        Ok(row) => {
                            let row = row.unwrap_or_else(|| audience.clone());
                            keys.delivered(&readers.table, &row, user, id);
                        }
                        Err(error) => {
                            unread = Some(error);
                            break;
                        }
                    }
                }
            }
        }
        if let Some(error) = unread {
            return self.unread(error);
        }
        if let Err(error) = self.queued(store) {
            return self.unread(error);
        }
        self.reloaded |= self.held.keys().is_some();
        Ok(self.held.keys().is_some())
    }

    /// docs/spec/storage/end.md, Failed; docs/spec/sync/sealer.yaml, Stood
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unread(&mut self, error: StorageError) -> Result<bool, StorageError> {
        if !error.rereads() {
            return Ok(self.fail(error.code(), error.into()));
        }
        if self.held.failure().is_some() {
            self.restated = true;
        }
        self.held.wait(Unready::Unread);
        Err(error)
    }

    /// docs/spec/sync/sealer.yaml, Stood
    fn fail(&mut self, code: &'static str, failure: Failure) -> bool {
        if self.held.failure().is_none_or(|(_, held)| *held != failure) {
            self.held.wait(Unready::Failed { code, failure });
            self.restated = true;
        }
        false
    }

    /// docs/spec/sync/keys.yaml, Removed
    pub(crate) fn withheld(
        &mut self,
        store: &storage::Step<'_>,
    ) -> Result<Option<u64>, storage::StorageError> {
        self.caught(store)?;
        let writes = store.writes();
        // docs/spec/sync/keys.yaml, Borne
        let queue = &self.queue;
        let borne = match self
            .held
            .keys()
            .map(|keys| keys.borne(store, queue))
            .transpose()?
        {
            Some(Some(keys::Barred::Every)) => {
                writes.after(None)?.map(|(_, record)| record.push.counter)
            }
            Some(Some(keys::Barred::From(seq))) => writes
                .after(seq.checked_sub(1))?
                .filter(|(found, _)| *found == seq)
                .map(|(_, record)| record.push.counter),
            Some(None) | None => None,
        };
        // docs/spec/sync/keys.yaml, Borne
        let signs = self.held.keys().is_some_and(Keys::signs);
        let borne = match borne {
            borne if self.sealing() && !signs => match (self.unrooted(store)?, borne) {
                (Some(unrooted), Some(borne)) => Some(unrooted.min(borne)),
                (unrooted, borne) => unrooted.or(borne),
            },
            borne => borne,
        };
        // docs/spec/sync/keys.yaml, Preceded
        let held = match self.held.keys() {
            None if self.sealing() => self.queue.deleting(store)?,
            None => None,
            Some(keys) => match keys.withheld() {
                Some(floor) => {
                    let writes = store.writes();
                    let barrier = writes.barrier()?;
                    writes
                        .after(floor.checked_sub(1))?
                        .filter(|(seq, _)| {
                            barrier.is_none_or(|barrier| seq.cast_signed() <= barrier)
                        })
                        .map(|(_, record)| record.push.counter)
                }
                None => None,
            },
        };
        Ok(held.into_iter().chain(borne).min())
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn liftable(&mut self, store: &EmbeddedStore) -> bool {
        match self.held.phase() {
            Some(Unready::Unslotted | Unready::Failed { .. }) => {
                self.unsent.as_ref().is_some_and(Unsent::sends)
            }
            Some(Unready::Unloaded | Unready::Unnamed { .. } | Unready::Unread) => true,
            None => {
                self.held.keys().is_some_and(Keys::sends)
                    || !matches!(self.status(store), Ok(Some(status)) if !status.unlocked)
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Borne; docs/spec/patterns.yaml, Settled
    pub(crate) fn settled(&mut self, seq: i64) {
        let rows = self.queue.settled(seq, self.held.keys_mut());
        if let Some(unsent) = self.unsent.as_mut() {
            unsent.settled(&rows);
        }
    }

    /// docs/spec/sync/keys.yaml, Borne
    fn caught(&mut self, store: &storage::Step<'_>) -> Result<(), storage::StorageError> {
        let readers = &self.readers;
        let audience = |table: &str| readers.values().any(|readers| readers.table == table);
        self.queue.caught(
            store,
            (&audience, &|table| {
                readers.contains_key(table) || audience(table)
            }),
        )
    }

    /// docs/spec/sync/keys.yaml, Borne
    fn unrooted(
        &mut self,
        store: &storage::Step<'_>,
    ) -> Result<Option<u64>, storage::StorageError> {
        let prepared = self
            .unsent
            .as_ref()
            .filter(|unsent| self.stood.as_deref() == Some(unsent.partition()))
            .map_or_default(Unsent::carriers);
        self.queue.unrooted(store, &prepared)
    }

    /// docs/spec/sync/keys.yaml, Borne; docs/spec/storage/outbox.md, Reconcile
    pub(crate) fn requeued(
        &mut self,
        store: &EmbeddedStore,
        (broken, budget): (&mut crate::broken::Broken, &mut storage::Owed<()>),
    ) {
        if self.held.keys().is_some() {
            broken.read(store, budget, |step| {
                self.replayed_owes(step)?;
                self.queued(step).map(|()| true)
            });
        }
    }

    /// docs/spec/sync/keys.yaml, Told
    pub(crate) fn told(&mut self, push: u64, removals: &[remote::Removal]) -> Option<bool> {
        let Some(keys) = self.held.keys_mut() else {
            return (!self.sealing() || self.unloadable()).then_some(true);
        };
        let mut owed = Vec::with_capacity(removals.len());
        let mut waits = false;
        for removal in removals {
            let Some(readers) = self.readers.get(&removal.members) else {
                return Some(true);
            };
            let debt = storage::KeyringOwed {
                table: readers.table.clone(),
                row: removal.row.clone(),
                user: removal.user.clone(),
                verified: readers.verified,
                removed: true,
                members: removal.members.clone(),
                member: removal.member.clone(),
                push,
                at: keys.length(&readers.table, Some(removal.row.clone())),
                settled: false,
            };
            match keys.orders(&debt) {
                Some(true) => owed.push(debt),
                Some(false) => return Some(true),
                None => waits = true,
            }
        }
        if waits {
            return None;
        }
        for debt in owed {
            keys.owe(debt);
        }
        Some(false)
    }

    /// docs/spec/storage/outbox.md, Seals
    fn replayed_owes(&mut self, store: &storage::Step<'_>) -> Result<(), storage::StorageError> {
        let Some(keys) = self.held.keys_mut() else {
            return Ok(());
        };
        for owed in store.keyrings().owed(keys.partition())? {
            if owed.removed
                && !owed.settled
                && !keys.settles(true, &owed.member, &owed.user, owed.push)
            {
                keys.owe(owed);
            }
        }
        Ok(())
    }

    /// docs/spec/sync/sealer.yaml, Owes, Needed; docs/spec/sync/keys.yaml, Owed
    fn queued(&mut self, store: &storage::Step<'_>) -> Result<(), storage::StorageError> {
        if let Some(keys) = self.held.keys_mut() {
            queued((&self.readers, &*self.audiences), store, keys)?;
            placed((&self.readers, &*self.audiences), store, keys)?;
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Attached
    pub(crate) fn filing(&self) -> bool {
        self.fields.values().flatten().any(|field| field.file)
    }

    /// docs/spec/fields/sealed.yaml, Attached; docs/spec/storage/lifecycle.yaml, Stepped
    pub(crate) fn attach_all(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        attaching: &[Attachment],
    ) -> Result<(), Unsealed> {
        let mut planned: Vec<(&Attachment, files::Attach)> = Vec::with_capacity(attaching.len());
        for each in attaching {
            if let Some((first, _)) = planned.iter().find(|(first, _)| first.id == each.id) {
                if first.audience == each.audience && first.place == each.place {
                    continue;
                }
                return Err(refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!(
                        "file {} is named in two sealed arguments of other audiences or fields",
                        each.id
                    ),
                )
                .into());
            }
            let attach = self.attach(
                store,
                entropy,
                &each.id,
                (&each.audience.0, &each.audience.1),
                (&each.place.0, &each.place.1),
            )?;
            planned.push((each, attach));
        }
        for (_, attach) in planned {
            Self::affix(store, entropy, attach)?;
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Attached
    #[inline(never)]
    pub(crate) fn name(
        store: &storage::Step<'_>,
        sealed_args: &[&str],
        args: &Value,
    ) -> Result<Vec<String>, Failure> {
        let Value::Object(object) = args else {
            return Ok(Vec::new());
        };
        let mut named = Vec::new();
        for (name, value) in object.iter() {
            if sealed_args.contains(&name) {
                continue;
            }
            value.held_minted(&mut |id| {
                if matches!(
                    RowId::decode(id),
                    Some(RowId::Minted {
                        table: "_storage",
                        ..
                    })
                ) {
                    named.push(id.to_owned());
                }
            });
        }
        let mut naming = Vec::new();
        for id in named {
            if store.files().unnamed(&id).map_err(Failure::from)? {
                naming.push(id);
                continue;
            }
            let Some(metadata) = store.files().read(&id).map_err(Failure::from)? else {
                continue;
            };
            // docs/spec/fields/sealed.yaml, Stated
            if metadata.sealed() {
                return Err(refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!(
                        "file {id} is sealed: name it only in a sealed argument of its audience"
                    ),
                ));
            }
        }
        Ok(naming)
    }

    /// docs/spec/fields/sealed.yaml, Attached; docs/spec/storage/lifecycle.yaml, Stepped
    pub(crate) fn name_all(store: &storage::Step<'_>, naming: &[String]) -> Result<(), Failure> {
        for id in naming {
            store.files().name(id)?;
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Call, Unkeyed
    #[inline(never)]
    pub(crate) fn seal(
        &self,
        store: &storage::Step<'_>,
        sealed: &[crate::handlers::SealedArg],
        args: &mut Value,
    ) -> Result<(Vec<Attachment>, Marked), Unsealed> {
        let mut attaching = Vec::new();
        let mut marked = Vec::new();
        let Value::Object(object) = args else {
            return Ok((attaching, marked));
        };
        for arg in sealed {
            let (argument, audience) = (&arg.name, &arg.audience);
            let Some(plain) = object.get(argument) else {
                continue;
            };
            let (validator, table, placed, file) = self.veiled(arg)?;
            if store
                .ids()
                .refusal(validator, plain)
                .map_err(Failure::from)?
                .is_some()
            {
                return Err(refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("sealed argument {argument} is not what its validator declares"),
                )
                .into());
            }
            let named_row = object
                .get(audience)
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            if !file {
                let n = u32::try_from(marked.len()).unwrap_or(u32::MAX);
                marked.push((
                    kept::Argument {
                        name: argument.clone(),
                        audience: named_row,
                        table,
                        placed,
                    },
                    plain.clone(),
                ));
                object.insert(argument.as_str(), Value::Bytes(kept::mark(n)));
                continue;
            }
            let row = match &named_row {
                Some(row) => named(store, &table, row).map_err(Failure::from)?,
                None => None,
            };
            let Some(row) = row else {
                return Err(Unsealed {
                    failure: Box::new(unheld(&format!(
                        "sealed argument {argument} names an audience row of {table} the deployment has not filed"
                    ))),
                    unready: named_row.filter(|_| self.stance.online()).map(|row| {
                        crate::handlers::Unready::Unmapped(BTreeSet::from([(table, row)]))
                    }),
                });
            };
            if let Some(id) = plain.as_str() {
                attaching.push(Attachment {
                    id: id.to_owned(),
                    audience: (table, row),
                    place: placed,
                });
            }
        }
        Ok((attaching, marked))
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
    fn opened(
        &mut self,
        (store, broken): (&EmbeddedStore, &mut crate::broken::Broken),
        answer: &CoreAnswer,
    ) -> Opened {
        let CoreAnswer::Returned { value } = answer else {
            return Opened::Same;
        };
        if self.stood.is_none() {
            return Opened::Same;
        }
        if !self.names(value) {
            return Opened::Same;
        }
        let Ok(mut decoded) = Value::decode(value) else {
            return Opened::Same;
        };
        let mut walked = Walked::default();
        self.numbers = None;
        let moved = crate::broken::Broken::held(broken.own(
            store,
            crate::broken::Asked::Somebody,
            &mut storage::Owed::Fresh(()),
            |step| Ok(self.walk(step, &mut decoded, 0, &mut walked)),
        ))
        .unwrap_or_else(|error| Err(error.unwrap_or(StorageError::Ended).into()));
        let kept = walked.unopened > 0;
        if !walked.loading && moved.is_ok() {
            self.unopened = self.unopened.saturating_add(walked.unopened);
        }
        match moved {
            Err(failure) => match walked.lacking {
                Some(lacked) => Opened::Lacked(lacked, CoreAnswer::Failed { failure }),
                None => Opened::Changed(CoreAnswer::Failed { failure }),
            },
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

    /// docs/spec/fields/sealed.yaml, Delivered, Quoted; docs/spec/sync/sealer.yaml, Walked
    pub(crate) fn open(
        &mut self,
        store: &storage::Step<'_>,
        value: &mut Value,
    ) -> Result<bool, Failure> {
        if !self.sealing() || self.stood.is_none() {
            return Ok(false);
        }
        let mut walked = Walked::default();
        self.numbers = None;
        let opened = self.walk(store, value, 0, &mut walked)?;
        if walked.loading {
            return Err(unheld(
                "a sealed value this action read waits on a key the deployment has not answered",
            ));
        }
        self.unopened = self.unopened.saturating_add(walked.unopened);
        Ok(opened)
    }

    /// docs/spec/sync/sealer.yaml, Withheld
    pub(crate) fn deliver(
        &mut self,
        (store, broken): (&EmbeddedStore, &mut crate::broken::Broken),
        waiting: Withheld,
    ) -> Option<Withheld> {
        if !self.sealing() {
            return Some(waiting);
        }
        if let Withheld::Publish { watch, .. } = &waiting {
            self.supersede(*watch);
        }
        let opened = match &waiting {
            Withheld::Publish { answer, .. } | Withheld::Settle { answer, .. } => {
                self.opened((store, broken), answer)
            }
        };
        let (answer, kept) = match opened {
            Opened::Same => return Some(waiting),
            Opened::Unloaded => {
                self.waiting.push(waiting);
                return None;
            }
            Opened::Changed(answer) => (answer, None),
            Opened::Kept(answer) => (answer, Some(None)),
            Opened::Lacked(lacked, answer) => (answer, Some(Some(lacked))),
        };
        Some(match waiting {
            Withheld::Publish {
                watch,
                at,
                answer: sealed,
            } => {
                if let Some(lacked) = kept {
                    let answer = sealed;
                    self.withheld
                        .insert(watch, (lacked, Withheld::Publish { watch, at, answer }));
                }
                Withheld::Publish { watch, at, answer }
            }
            Withheld::Settle { call, .. } => Withheld::Settle { call, answer },
        })
    }

    /// docs/spec/sync/sealer.yaml, Withheld
    pub(crate) fn waits(&self, watch: u32) -> bool {
        self.answerable()
            && self
                .waiting
                .iter()
                .any(|held| matches!(held, Withheld::Publish { watch: each, .. } if *each == watch))
    }

    /// docs/spec/sync/sealer.yaml, Withheld
    pub(crate) fn supersede(&mut self, watch: u32) {
        self.withheld.remove(&watch);
        self.waiting.retain(
            |held| !matches!(held, Withheld::Publish { watch: each, .. } if *each == watch),
        );
    }

    /// docs/spec/sync/sealer.yaml, Withheld
    pub(crate) fn unheld(&mut self) -> Vec<Withheld> {
        let mut unheld = std::mem::take(&mut self.waiting);
        // docs/spec/sync/keys.yaml, Sender
        let keys = self.held.keys();
        let forged = |lacked: &Lacked| keys.is_some_and(|keys| keys.forges(lacked));
        let (kept, moved) = std::mem::take(&mut self.withheld)
            .into_iter()
            .partition(|(_, (lacked, _))| lacked.as_ref().is_some_and(forged));
        self.withheld = kept;
        let moved: BTreeMap<u32, (Option<Lacked>, Withheld)> = moved;
        unheld.extend(moved.into_values().map(|(_, waiting)| waiting));
        let before = self.lacking.len();
        self.lacking.retain(forged);
        self.file_waited |= self.lacking.len() < before;
        unheld
    }

    /// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Noted
    pub(crate) fn changed(
        &mut self,
        store: &EmbeddedStore,
        broken: &mut crate::broken::Broken,
        row: &remote::ChangedRow,
    ) {
        self.noting.push_back(storage::Owed::Fresh(row.clone()));
        self.note(store, broken);
    }

    /// docs/spec/sync/sealer.yaml, Noted; docs/spec/storage/lifecycle.yaml, Owed
    pub(crate) fn note(&mut self, store: &EmbeddedStore, broken: &mut crate::broken::Broken) {
        while let Some(owed) = self.noting.pop_front() {
            let mut lent = &*self;
            match broken.step(store, owed, &mut lent, |row, sealer, step| {
                sealer.noted(step, row)
            }) {
                crate::broken::Took::Landed(_, noted) => self.apply(noted),
                crate::broken::Took::Owed(owed) | crate::broken::Took::Refused { owed, .. } => {
                    self.noting.push_front(owed);
                    return;
                }
                crate::broken::Took::Answer(_) | crate::broken::Took::Broke => {}
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Noted
    fn noted(
        &self,
        store: &storage::Step<'_>,
        row: &remote::ChangedRow,
    ) -> Result<Noted, StorageError> {
        let (table, id) = (row.table.as_str(), row.id.as_str());
        // docs/spec/sync/peers.yaml, Keyrings
        let met = if !row.deleted && self.audience(table) && self.held.keys().is_some() {
            room(store, table, id)?.map(|held| (table.to_owned(), held))
        } else {
            None
        };
        let Some(readers) = self.readers.get(table) else {
            return Ok(Noted { met, member: None });
        };
        let held = named(store, table, id)?.unwrap_or_else(|| id.to_owned());
        // docs/spec/storage/ids.md, Settled; docs/spec/sync/sealer.yaml, Noted
        if row.deleted {
            let Some((audience, _)) = self.members.get(&(table.to_owned(), held.clone())) else {
                return Ok(Noted { met, member: None });
            };
            let row = named(store, &readers.table, audience)?.unwrap_or_else(|| audience.clone());
            let newest = store.writes().last()?.unwrap_or_default();
            let member = Note::Deleted {
                table: table.to_owned(),
                held,
                row,
                queued: newest,
            };
            return Ok(Noted {
                met,
                member: Some(member),
            });
        }
        let Some(row) = RowId::decode(id) else {
            return Ok(Noted { met, member: None });
        };
        let filed = store.ids().resolve(table, row)?;
        let Some(doc) =
            crate::handlers::ids::at(store, table, filed.id(), |doc| store.documents().image(doc))?
        else {
            return Ok(Noted { met, member: None });
        };
        let audience = doc.get(&readers.audience).and_then(Value::as_str);
        let user = doc.get(&readers.field).and_then(Value::as_str);
        let row = match audience {
            Some(audience) => {
                Some(named(store, &readers.table, audience)?.unwrap_or_else(|| audience.to_owned()))
            }
            None => None,
        };
        let member = Note::Written {
            table: table.to_owned(),
            held,
            audience: audience.map(str::to_owned),
            user: user.map(str::to_owned),
            row,
        };
        Ok(Noted {
            met,
            member: Some(member),
        })
    }

    /// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Noted
    fn apply(&mut self, noted: Noted) {
        let Noted { met, member } = noted;
        if let (Some((table, held)), Some(keys)) = (met, self.held.keys_mut()) {
            self.keyed |= keys.met(&table, &held);
        }
        match member {
            None => {}
            Some(Note::Deleted {
                table,
                held,
                row,
                queued,
            }) => self.unnoted(table, held, row, queued),
            Some(Note::Written {
                table,
                held,
                audience,
                user,
                row,
            }) => self.member(&table, &held, (audience.as_deref(), user.as_deref()), row),
        }
    }

    /// docs/spec/storage/ids.md, Settled; docs/spec/sync/sealer.yaml, Noted
    fn unnoted(&mut self, table: String, held: String, row: String, queued: u64) {
        let Some(readers) = self.readers.get(&table) else {
            return;
        };
        let Some((audience, user)) = self.members.remove(&(table.clone(), held.clone())) else {
            return;
        };
        self.unmembered.push(KeyringMember {
            members: table,
            member: held.clone(),
            audience,
            user: user.clone(),
        });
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
    }

    /// docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Noted
    fn member(
        &mut self,
        table: &str,
        id: &str,
        (audience, user): (Option<&str>, Option<&str>),
        row: Option<String>,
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
            let row = row.unwrap_or_else(|| audience.to_owned());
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
                    let row = match audience {
                        Some(audience) => named(store, &readers.table, audience)?,
                        None => None,
                    };
                    let (audience, user) = (audience.map(str::to_owned), user.map(str::to_owned));
                    self.member(&table, &id, (audience.as_deref(), user.as_deref()), row);
                }
                // docs/spec/sync/sealer.yaml, Needed
                if let Some(audience) = table.as_ref().and_then(|table| self.audiences.get(table))
                    && let Some(row) = object.get(&audience.field).and_then(Value::as_str)
                    && let Some(held) = room(store, &audience.table, row)?
                {
                    match &mut self.held {
                        Held::Loaded(keys) => self.keyed |= keys.met(&audience.table, &held),
                        Held::Unloaded { unmet, .. } => {
                            unmet.insert((audience.table.clone(), held));
                        }
                    }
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
                || self.readers.contains_key(table)
                || self.audiences.contains_key(table))
            .then(|| table.to_owned()),
            RowId::Hosted { number, .. } => {
                if self.numbers.is_none() {
                    let mut numbers = BTreeMap::new();
                    for table in self
                        .fields
                        .keys()
                        .chain(self.readers.keys())
                        .chain(self.audiences.keys())
                    {
                        if let Some(held) = store.ids().hosted_number(table)? {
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
            let row = match object.get(&field.audience).and_then(Value::as_str) {
                Some(row) => room(store, &field.table, row)?,
                None => None,
            };
            let named = row.is_some();
            let keying = self.stance.keying
                || matches!(self.held.phase(), Some(Unready::Unloaded | Unready::Unread));
            let (Some(keys), Some(row)) = (self.held.keys_mut(), row) else {
                if keying && named {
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
                self.stance.online(),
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
                Err(unopened @ (Unopened::Forged | Unopened::Lacked(_))) => {
                    if let Unopened::Lacked(under) = unopened {
                        walked.lacking = Some((field.table.clone(), row, under));
                    }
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
            if store.ids().refusal(&field.validator, &opened)?.is_some() {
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
    pub(crate) fn places<'r>(
        &self,
        table: &str,
        row: &'r [u8],
        index: &mut Vec<(&'r str, &'r [u8])>,
    ) -> Result<Vec<(Vec<u8>, Place)>, value::Refusal> {
        let mut placed = Vec::new();
        let mut fields = self
            .fields
            .get(table)
            .into_iter()
            .flatten()
            .filter(|field| !field.file)
            .peekable();
        if fields.peek().is_none() {
            return Ok(placed);
        }
        index.clear();
        index.extend(value::Entries::new(row)?.inspect(|_| {
            #[cfg(feature = "counters")]
            self.placed.set(self.placed.get() + 1);
        }));
        let get = |name: &str| {
            index
                .binary_search_by(|(at, _)| (*at).cmp(name))
                .ok()
                .map(|at| index[at].1)
        };
        for field in fields {
            let Some(envelope) = get(&field.name) else {
                continue;
            };
            let mut envelope = value::Reader::new(envelope);
            if envelope.byte()? != value::Tag::BYTES {
                continue;
            }
            let Some(audience) = get(&field.audience)
                .map(Value::spelled)
                .transpose()?
                .flatten()
            else {
                continue;
            };
            placed.push((
                envelope.bytes()?,
                Place {
                    audience: (field.table.clone(), audience.into_owned()),
                    table: table.to_owned(),
                    field: field.name.clone(),
                },
            ));
        }
        Ok(placed)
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
                if marked(envelope).is_some() {
                    return None;
                }
                let (audience_table, (table, field)) = match &argument.veil {
                    crate::handlers::Veil::Field(table, field) => {
                        let declared = self
                            .fields
                            .get(table)?
                            .iter()
                            .find(|held| held.name == *field && !held.file)?;
                        (declared.table.clone(), (table.clone(), field.clone()))
                    }
                    crate::handlers::Veil::Argument { table, place, .. } => {
                        (table.clone()?, place.clone())
                    }
                };
                let audience = args.get(&argument.audience).and_then(Value::as_str)?;
                Some((
                    envelope.clone(),
                    Place {
                        audience: (audience_table, audience.to_owned()),
                        table,
                        field,
                    },
                ))
            })
            .collect()
    }

    /// docs/spec/fields/sealed.yaml, Opened
    pub(crate) fn sealed_field(&self, table: &str, field: &str) -> bool {
        self.fields
            .get(table)
            .is_some_and(|fields| fields.iter().any(|held| held.name == field))
    }

    /// docs/spec/fields/sealed.yaml, Opened, Unkeyed
    pub(crate) fn open_placed(
        &mut self,
        store: &storage::Step<'_>,
        place: &Place,
        envelope: &[u8],
    ) -> Result<Value, Unsealed> {
        let (audience, row) = (&place.audience.0, &place.audience.1);
        let Some(hosted) = named(store, audience, row).map_err(Failure::from)? else {
            return Err(Unsealed {
                failure: Box::new(unheld(&format!(
                    "{}.{} names an audience row of {audience} the deployment has not filed",
                    place.table, place.field
                ))),
                unready: self.stance.online().then(|| {
                    crate::handlers::Unready::Unmapped(BTreeSet::from([(
                        audience.clone(),
                        row.clone(),
                    )]))
                }),
            });
        };
        let asking = self.stance.online();
        let Some(keys) = self.held.keys_mut() else {
            return Err(self.unkeyed(store.embedded()));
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

    /// docs/spec/fields/sealed.yaml, Call, Image
    pub(crate) fn audience_at(
        &self,
        store: &storage::Step<'_>,
        (table, field): (&str, &str),
        row: &Value,
    ) -> Result<Option<(String, String)>, Failure> {
        let Some(declared) = self
            .fields
            .get(table)
            .and_then(|fields| fields.iter().find(|held| held.name == field))
        else {
            return Ok(None);
        };
        let Some(id) = row.get(&declared.audience).and_then(Value::as_str) else {
            return Ok(None);
        };
        let named = match named(store, &declared.table, id)? {
            Some(named) => Some(named),
            None => inserted(store, &declared.table, id)?.map(|_| id.to_owned()),
        };
        Ok(named.map(|named| (declared.table.clone(), named)))
    }

    /// docs/spec/fields/sealed.yaml, Opened, Call
    pub(crate) fn keyless_argument(
        &mut self,
        store: &storage::Step<'_>,
        argument: &kept::Argument,
    ) -> Result<bool, Unsealed> {
        let Some(row) = &argument.audience else {
            return Ok(false);
        };
        let Some(row) = named(store, &argument.table, row).map_err(Failure::from)? else {
            return Ok(false);
        };
        // docs/spec/fields/lineage.yaml, Pair
        let row =
            crate::handlers::ids::lineage(store, &argument.table, &row).map_err(Failure::from)?;
        self.keyless_row(store, (&argument.table, &row))
    }

    /// docs/spec/mutations/online.yaml, Unheld; docs/spec/fields/sealed.yaml, Unkeyed, Looked
    pub(crate) fn keyless_arguments(
        &mut self,
        store: &storage::Step<'_>,
        sealed: &[crate::handlers::SealedArg],
        args: &Value,
    ) -> Result<bool, Unsealed> {
        let Value::Object(object) = args else {
            return Ok(false);
        };
        for arg in sealed {
            if object.get(&arg.name).is_none() {
                continue;
            }
            let (table, placed) = match &arg.veil {
                crate::handlers::Veil::Field(table, field) => {
                    let Some(declared) = self
                        .fields
                        .get(table)
                        .and_then(|fields| fields.iter().find(|held| held.name == *field))
                    else {
                        return Ok(false);
                    };
                    (declared.table.clone(), (table.clone(), field.clone()))
                }
                crate::handlers::Veil::Argument {
                    table: Some(table),
                    place,
                    ..
                } => (table.clone(), place.clone()),
                crate::handlers::Veil::Argument { table: None, .. } => return Ok(false),
            };
            let Some(row) = object.get(&arg.audience).and_then(Value::as_str) else {
                return Ok(false);
            };
            let Some(id) = RowId::decode(row) else {
                return Ok(false);
            };
            // docs/spec/fields/sealed.yaml, Looked
            if matches!(id, RowId::Hosted { .. })
                && matches!(
                    store.ids().resolve(&table, id).map_err(Failure::from)?,
                    storage::Locus::Unbound { .. }
                )
                && crate::handlers::ids::lineage(store, &table, row).map_err(Failure::from)? == row
            {
                return Err(Unsealed {
                    failure: Box::new(unheld(&format!(
                        "sealed argument {} names an audience row of {table} the deployment has not filed",
                        arg.name
                    ))),
                    unready: Some(crate::handlers::Unready::Unmapped(BTreeSet::from([(
                        table,
                        row.to_owned(),
                    )]))),
                });
            }
            let argument = kept::Argument {
                name: arg.name.clone(),
                audience: Some(row.to_owned()),
                table,
                placed,
            };
            if !self.keyless_argument(store, &argument)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// docs/spec/fields/sealed.yaml, Audience, Unkeyed
    pub(crate) fn keyless_row(
        &mut self,
        store: &storage::Step<'_>,
        (audience, row): (&str, &str),
    ) -> Result<bool, Unsealed> {
        let (asking, keys, resolved) = self.resolver(store, &[(audience, row)])?;
        keys.keyless(
            (audience, row),
            &|_, row| resolved.get(row).cloned(),
            asking,
        )
        .map_err(|unsealed| unsealed_of(&unsealed, audience, row))
    }

    /// docs/spec/sync/keys.yaml, Trusted
    fn resolver(
        &mut self,
        store: &storage::Step<'_>,
        rows: &[(&str, &str)],
    ) -> Result<(bool, &mut Keys, BTreeMap<String, String>), Unsealed> {
        let asking = self.stance.online();
        let Some(keys) = self.held.keys_mut() else {
            return Err(self.unkeyed(store.embedded()));
        };
        let resolved = resolved(store, keys, rows).map_err(Failure::from)?;
        Ok((asking, keys, resolved))
    }

    /// docs/spec/fields/sealed.yaml, Call, Bound
    fn veiled<'a>(&'a self, arg: &'a crate::handlers::SealedArg) -> Result<Veiled<'a>, Failure> {
        match &arg.veil {
            crate::handlers::Veil::Field(table, field) => {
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
                Ok((
                    &declared.validator,
                    declared.table.clone(),
                    (table.clone(), field.clone()),
                    declared.file,
                ))
            }
            crate::handlers::Veil::Argument {
                table: Some(table),
                validator,
                place,
            } => Ok((validator, table.clone(), place.clone(), false)),
            crate::handlers::Veil::Argument { table: None, .. } => Err(refused(
                "EMBEDDED_DEFINITION",
                &format!(
                    "sealed argument {} names audience {}, which is no argument of an id",
                    arg.name, arg.audience
                ),
            )),
        }
    }

    /// docs/spec/fields/sealed.yaml, Laid; docs/spec/storage/outbox.md, Parked
    fn open_laid(
        &mut self,
        store: &storage::Step<'_>,
        argument: &str,
        (audience, row): (&str, Option<&str>),
        (table, field): &(String, String),
        envelope: &[u8],
    ) -> Result<Value, Unsealed> {
        let Some(row) = row else {
            return Err(Unsealed {
                failure: Box::new(unheld(&format!(
                    "sealed argument {argument} was laid before its device held a key of its audience"
                ))),
                unready: None,
            });
        };
        let place = kept::Place {
            audience: (audience.to_owned(), row.to_owned()),
            table: table.clone(),
            field: field.clone(),
        };
        self.open_placed(store, &place, envelope)
    }

    /// docs/spec/fields/sealed.yaml, Laid; docs/spec/storage/outbox.md, Parked
    pub(crate) fn seal_laid(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        (sealed, author): (&[crate::handlers::SealedArg], &crate::calls::Author),
        args: &mut Value,
    ) -> Result<(), Failure> {
        let own = matches!(author, crate::calls::Author::Stands(maker) if self.keys_of(maker));
        let Value::Object(object) = args else {
            return Ok(());
        };
        for arg in sealed {
            let Some(plain) = object.get(&arg.name) else {
                continue;
            };
            let (_, table, placed, file) = self.veiled(arg)?;
            if file {
                continue;
            }
            let hosted = match object.get(&arg.audience).and_then(Value::as_str) {
                Some(row) if own => named(store, &table, row)?,
                _ => None,
            };
            let laid = match hosted {
                Some(row) => self.seal_stored(store, entropy, &placed, (&table, &row), plain)?,
                None => None,
            };
            let laid = laid.unwrap_or_else(|| match author {
                crate::calls::Author::Unnamed => Value::Null,
                crate::calls::Author::Elsewhere | crate::calls::Author::Stands(_) => {
                    Value::Array(vec![Value::Null, plain.clone()])
                }
            });
            let mut mark = value::Object::with_capacity(1);
            mark.insert(storage::LAID, laid);
            object.insert(arg.name.as_str(), Value::Object(mark));
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Relaid
    pub(crate) fn covers(
        &self,
        sealed: &[crate::handlers::SealedArg],
        laid: &value::Object,
    ) -> bool {
        storage::marks(laid).iter().all(|(name, _)| {
            sealed
                .iter()
                .any(|arg| arg.name == *name && !self.veiled(arg).is_ok_and(|(_, _, _, file)| file))
        })
    }

    /// docs/spec/fields/sealed.yaml, Laid
    pub(crate) fn marked(args: &[u8]) -> bool {
        let Ok(Value::Object(object)) = Value::decode(args) else {
            return false;
        };
        object.values().any(|value| matches!(value, Value::Object(mark) if mark.len() == 1 && mark.contains_key(storage::LAID)))
    }

    /// docs/spec/fields/sealed.yaml, Laid
    pub(crate) fn unlay(
        &mut self,
        store: &storage::Step<'_>,
        sealed: &[crate::handlers::SealedArg],
        args: &mut Value,
    ) -> Result<(), Unsealed> {
        let Value::Object(object) = args else {
            return Ok(());
        };
        let marked = storage::marks(object);
        let refused = |message: String| Unsealed {
            failure: Box::new(unheld(&message)),
            unready: None,
        };
        for (name, laid) in marked {
            let Some((arg, (_, table, placed, false))) = sealed
                .iter()
                .find(|arg| arg.name == name)
                .and_then(|arg| Some((arg, self.veiled(arg).ok()?)))
            else {
                return Err(refused(format!(
                    "sealed argument {name} was laid under a declaration the application no longer makes"
                )));
            };
            let plain = match laid {
                Value::Bytes(envelope) => {
                    let row = object.get(&arg.audience).and_then(Value::as_str);
                    self.open_laid(store, &name, (&table, row), &placed, &envelope)?
                }
                laid => storage::typed(laid).ok_or_else(|| {
                    refused(format!(
                        "sealed argument {name} was laid before a sign-in named who made its call"
                    ))
                })?,
            };
            object.insert(name.as_str(), plain);
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Laid
    fn seal_stored(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        (table, field): &(String, String),
        (audience, row): (&str, &str),
        plain: &Value,
    ) -> Result<Option<Value>, StorageError> {
        let Some(keys) = self.held.keys_mut() else {
            return Ok(None);
        };
        let resolved = resolved(store, keys, &[(audience, row)])?;
        let resolve = |_: &str, row: &str| resolved.get(row).cloned();
        match keys.keyless((audience, row), &resolve, false) {
            Ok(true) => return Ok(Some(Value::Array(vec![plain.clone()]))),
            Ok(false) => {}
            Err(_) => return Ok(None),
        }
        let sealed = draw(keys, store, |keys| {
            keys.seal(
                entropy,
                (audience, row),
                (table, field),
                &plain.encode(),
                &resolve,
                false,
            )
        })?;
        Ok(sealed.ok().map(Value::Bytes))
    }

    /// docs/spec/fields/sealed.yaml, Call
    pub(crate) fn seal_argument(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        argument: &kept::Argument,
        row: &str,
        plain: &Value,
    ) -> Result<Option<Vec<u8>>, Unsealed> {
        let placed = (argument.placed.0.as_str(), argument.placed.1.as_str());
        self.seal_in(store, entropy, placed, (&argument.table, Some(row)), plain)
    }

    /// docs/spec/sync/keys.yaml, Rooted, Generation; docs/spec/fields/sealed.yaml, Call
    /// docs/spec/sync/keys.yaml, Hosted, Generation
    fn inserted_keyed(
        &self,
        store: &storage::Step<'_>,
        audience: &str,
        row: Option<&str>,
    ) -> Result<Option<bool>, Unsealed> {
        let Some(row) = row else {
            return Ok(None);
        };
        if named(store, audience, row)
            .map_err(Failure::from)?
            .is_some()
        {
            return Ok(None);
        }
        Ok(inserted(store, audience, row)
            .map_err(Failure::from)?
            .map(|doc| self.keyed_doc(audience, &doc)))
    }

    /// docs/spec/sync/keys.yaml, Generation
    fn keyed_doc(&self, audience: &str, doc: &Value) -> bool {
        self.keyed_tables
            .get(audience)
            .is_none_or(|(field, keyed)| doc.get(field) == Some(keyed))
    }

    fn root_inserted(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        audience: &str,
        row: &str,
    ) -> Result<Option<String>, Unsealed> {
        let Some(doc) = inserted(store, audience, row).map_err(Failure::from)? else {
            return Ok(None);
        };
        let keyed = self.keyed_doc(audience, &doc);
        let answerable = self.answerable();
        let Some(keys) = self.held.keys_mut() else {
            return Err(self.unkeyed(store.embedded()));
        };
        let rooted = keys
            .root_row(
                entropy,
                &(audience.to_owned(), row.to_owned()),
                (keyed, value::Minted::decode(row).is_some()),
            )
            .map_err(|error| unloaded(&error))?;
        if !rooted {
            return Err(match keys.status(answerable) {
                Read::Refused(failure) => failure.into(),
                read => Unsealed {
                    failure: Box::new(unheld(
                        "this device holds no key of the signed-in user's account",
                    )),
                    unready: (!matches!(read, Read::Unheld))
                        .then_some(crate::handlers::Unready::Unlanded),
                },
            });
        }
        Ok(Some(row.to_owned()))
    }

    /// docs/spec/fields/sealed.yaml, Image, Unkeyed
    pub(crate) fn seal_written(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        (table, field): (&str, &str),
        row: &Value,
        plain: &Value,
    ) -> Result<Option<Vec<u8>>, Unsealed> {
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
        admitted(declared, store, (table, field), plain)?;
        let audience = declared.table.clone();
        let row = row
            .get(&declared.audience)
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        self.seal_in(
            store,
            entropy,
            (table, field),
            (&audience, row.as_deref()),
            plain,
        )
    }

    /// docs/spec/fields/sealed.yaml, Audience, Image, Attached, Stated
    pub(crate) fn plain_written(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        (table, field): (&str, &str),
        row: &Value,
        plain: &Value,
    ) -> Result<(), Unsealed> {
        let Some(declared) = self
            .fields
            .get(table)
            .and_then(|fields| fields.iter().find(|held| held.name == field))
        else {
            return Ok(());
        };
        admitted(declared, store, (table, field), plain)?;
        if declared.file {
            let audience = declared.table.clone();
            let carried =
                carried(store, (table, field), row, &declared.audience).map_err(Failure::from)?;
            let id = row
                .get(&declared.audience)
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            // docs/spec/fields/sealed.yaml, Attached
            let room = if self.inserted_keyed(store, &audience, id.as_deref())? == Some(true) {
                None
            } else {
                Some(self.audience_row(
                    store,
                    entropy,
                    (table, field),
                    (&audience, id.as_deref()),
                )?)
            };
            let keyless = match &room {
                Some(room) => self.keyless_row(store, (&audience, room))?,
                None => false,
            };
            let room = room.as_deref().map(|room| (audience.as_str(), room));
            return self.file_written(store, (table, field), plain, (room, keyless, carried));
        }
        let audience = declared.table.clone();
        let id = row
            .get(&declared.audience)
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        if self.inserted_keyed(store, &audience, id.as_deref())? != Some(true) {
            let row =
                self.audience_row(store, entropy, (table, field), (&audience, id.as_deref()))?;
            if self.keyless_row(store, (&audience, &row))? {
                return Ok(());
            }
        }
        Err(refused(
            "EMBEDDED_INVALID_ARGUMENT",
            &format!(
                "{table}.{field} holds a plain value in a keyed audience: only a keyless audience's sealed field is plain"
            ),
        )
        .into())
    }

    /// docs/spec/fields/sealed.yaml, Attached, Stated
    fn file_written(
        &mut self,
        store: &storage::Step<'_>,
        (table, field): (&str, &str),
        plain: &Value,
        (room, keyless, carried): (Option<(&str, &str)>, bool, bool),
    ) -> Result<(), Unsealed> {
        let Some(id) = plain.as_str() else {
            return Ok(());
        };
        let local = files::local_file(store, id)?;
        let metadata = store.files().read(&local).map_err(Failure::from)?;
        let sealed = metadata
            .as_ref()
            .and_then(|metadata| metadata.state.seal().map(|seal| *seal != FileSeal::Plain));
        match sealed {
            Some(true) if keyless => Err(refused(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("file {id} is sealed, so {table}.{field} of a keyless audience cannot name it"),
            )
            .into()),
            Some(false) if !keyless => Err(refused(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "file {id} is plain, so {table}.{field} of a keyed audience cannot name it: seal it in a sealed argument"
                ),
            )
            .into()),
            Some(true) if !carried => {
                let opens = match (room, &metadata) {
                    (Some(room), Some(metadata)) => self.opens_in(store, metadata, room),
                    _ => Ok(false),
                };
                match opens {
                    Ok(true) => Ok(()),
                    Ok(false) => Err(refused(
                        "EMBEDDED_INVALID_ARGUMENT",
                        &format!(
                            "file {id} is sealed to another audience than the row of {table}.{field}: seal it in a sealed argument of that audience"
                        ),
                    )
                    .into()),
                    Err(files::Unread::Unloaded) => Err(self.file_unanswered(id)),
                    Err(files::Unread::Refused(failure)) => Err(failure.into()),
                }
            }
            _ => Ok(()),
        }
    }

    /// docs/spec/fields/sealed.yaml, Call; docs/spec/sync/keys.yaml, Hosted
    fn audience_row(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        (table, field): (&str, &str),
        (audience, row): (&str, Option<&str>),
    ) -> Result<String, Unsealed> {
        let named = match row {
            Some(row) => match named(store, audience, row).map_err(Failure::from)? {
                Some(named) => Some(named),
                None => self.root_inserted(store, entropy, audience, row)?,
            },
            None => None,
        };
        named.ok_or_else(|| Unsealed {
            failure: Box::new(unheld(&format!(
                "{table}.{field} names an audience row of {audience} the deployment has not filed"
            ))),
            unready: row.filter(|_| self.stance.online()).map(|row| {
                crate::handlers::Unready::Unmapped(BTreeSet::from([(
                    audience.to_owned(),
                    row.to_owned(),
                )]))
            }),
        })
    }

    /// docs/spec/fields/sealed.yaml, Image, Call, Unkeyed
    fn seal_in(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        (table, field): (&str, &str),
        (audience, row): (&str, Option<&str>),
        plain: &Value,
    ) -> Result<Option<Vec<u8>>, Unsealed> {
        let audience = audience.to_owned();
        let row = self.audience_row(store, entropy, (table, field), (&audience, row))?;
        let (asking, keys, resolved) = self.resolver(store, &[(&audience, &row)])?;
        let resolve = |_: &str, row: &str| resolved.get(row).cloned();
        // docs/spec/fields/sealed.yaml, Audience, Image
        if keys
            .keyless((&audience, &row), &resolve, asking)
            .map_err(|unsealed| unsealed_of(&unsealed, &audience, &row))?
        {
            return Ok(None);
        }
        let sealed = draw(keys, store, |keys| {
            keys.seal(
                entropy,
                (&audience, &row),
                (table, field),
                &plain.encode(),
                &resolve,
                asking,
            )
        })
        .map_err(Failure::from)?
        .map_err(|unsealed| unsealed_of(&unsealed, &audience, &row))?;
        Ok(Some(sealed))
    }

    /// docs/spec/sync/peers.yaml, Keyrings; docs/spec/sync/keys.yaml, Gone
    pub(crate) fn audience(&self, table: &str) -> bool {
        audience((&self.readers, &*self.audiences), table)
    }

    /// docs/spec/sync/sealer.yaml, Declared
    pub(crate) fn membership(&self, table: &str) -> bool {
        self.readers.contains_key(table)
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn seat(&self, (table, row): (&str, &str), value: &[u8]) -> Option<Seat> {
        let readers = self.readers.get(table)?;
        let doc = Value::decode(value).ok()?;
        let audience = doc.get(&readers.audience).and_then(Value::as_str)?;
        let user = doc.get(&readers.field).and_then(Value::as_str)?;
        Some(Seat {
            membership: (table.to_owned(), row.to_owned()),
            audience: (readers.table.clone(), audience.to_owned()),
            user: user.to_owned(),
        })
    }

    /// docs/spec/sync/keys.yaml, Borne; docs/spec/runtime/limits/transactions.yaml, Replay
    pub(crate) fn borne_by(
        &self,
        store: &storage::Step<'_>,
        (born, seats): (&[&(String, String)], &[Seat]),
        inserted: &dyn Fn(&(String, String)) -> bool,
    ) -> Result<usize, storage::StorageError> {
        let Some(keys) = self.held.keys() else {
            return Ok(0);
        };
        let rows: Vec<(String, String)> = born
            .iter()
            .filter(|(table, _)| self.audience(table))
            .map(|&row| row.clone())
            .collect();
        keys.borne_by(store, (&rows, seats), inserted)
    }

    /// docs/spec/sync/sealer.yaml, Declared
    pub(crate) fn named(&self, table: &str) -> Option<[String; 2]> {
        self.readers
            .get(table)
            .map(|readers| [readers.field.clone(), readers.audience.clone()])
    }

    /// docs/spec/sync/sealer.yaml, Declared
    pub(crate) fn audienced(&self, table: &str) -> Option<&str> {
        self.audiences
            .get(table)
            .map(|audience| audience.field.as_str())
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
        let declared = self
            .fields
            .get(table)
            .into_iter()
            .flatten()
            .filter_map(|field| {
                let from = before.get(&field.audience).and_then(Value::as_str)?;
                let to = after.get(&field.audience).and_then(Value::as_str)?;
                let held = after.get(&field.name)?;
                (from != to && before.get(&field.name) == Some(held)).then(|| {
                    let envelope = match held {
                        Value::Bytes(envelope) => Some(envelope.clone()),
                        _ => None,
                    };
                    (
                        field.name.clone(),
                        field.table.clone(),
                        from.to_owned(),
                        to.to_owned(),
                        envelope,
                    )
                })
            })
            .collect::<Vec<_>>();
        if declared.is_empty() {
            return Ok(Vec::new());
        }
        let asking = self.stance.online();
        let Some(keys) = self.held.keys_mut() else {
            return Err(self.unkeyed(store.embedded()));
        };
        let mut moved = Vec::with_capacity(declared.len());
        for (field, audience, from, to, envelope) in declared {
            let (from, to) = match (
                named(store, &audience, &from).map_err(Failure::from)?,
                named(store, &audience, &to).map_err(Failure::from)?,
            ) {
                (Some(named_from), Some(named_to)) => (named_from, named_to),
                (named_from, named_to) => {
                    let rows = [(from, named_from), (to, named_to)]
                        .into_iter()
                        .filter(|(_, named)| named.is_none())
                        .map(|(row, _)| (audience.clone(), row))
                        .collect();
                    return Err(Unsealed {
                        failure: Box::new(unheld(&format!(
                            "a move of {table}.{field} names an audience row of {audience} the deployment has not filed"
                        ))),
                        unready: asking.then_some(crate::handlers::Unready::Unmapped(rows)),
                    });
                }
            };
            let resolved = resolved(store, keys, &[(&audience, &from), (&audience, &to)])
                .map_err(Failure::from)?;
            let resolve = |_: &str, row: &str| resolved.get(row).cloned();
            // docs/spec/fields/sealed.yaml, Audience
            let kinds = (
                keys.keyless((&audience, &from), &resolve, asking)
                    .map_err(|unsealed| unsealed_of(&unsealed, &audience, &from))?,
                keys.keyless((&audience, &to), &resolve, asking)
                    .map_err(|unsealed| unsealed_of(&unsealed, &audience, &to))?,
            );
            match (kinds, envelope) {
                ((true, true), _) => {}
                ((false, false), Some(envelope)) => {
                    moved.push((field, audience, from, to, envelope));
                }
                _ => return Err(immovable((table, &field), &audience, kinds.0 == kinds.1).into()),
            }
        }
        let mut swaps = Vec::with_capacity(moved.len());
        for (field, audience, from, to, envelope) in moved {
            let resolved = resolved(store, keys, &[(&audience, &from), (&audience, &to)])
                .map_err(Failure::from)?;
            let sealed = draw(keys, store, |keys| {
                resealed(
                    keys,
                    entropy,
                    [(&audience, &from), (&audience, &to)],
                    (table, &field),
                    &envelope,
                    &|_, row| resolved.get(row).cloned(),
                    asking,
                )
            })
            .map_err(Failure::from)??;
            swaps.push((field, envelope, sealed));
        }
        Ok(swaps)
    }

    /// docs/spec/sync/keys.yaml, Owed, Moved, Gone
    pub(crate) fn unseated(&self, store: &storage::Step<'_>) -> Result<Unseated, StorageError> {
        let mut unseated = Unseated::default();
        if self.held.keys().is_none() {
            return Ok(unseated);
        }
        for (table, readers) in &self.readers {
            for changed in store.writes().run().changed(table)? {
                let before = Value::Object(changed.before);
                let Some(after) = changed.after.map(Value::Object) else {
                    unseated.removed.push((table.clone(), before));
                    continue;
                };
                if readers.moves(&before, &after) {
                    unseated.moved.push((table.clone(), changed.id, before));
                }
            }
        }
        if unseated.removed.is_empty() && unseated.moved.is_empty() {
            return Ok(unseated);
        }
        for readers in self.readers.values() {
            for row in store.writes().run().overlay(&readers.table)?.deleted {
                unseated.unhoused.insert((readers.table.clone(), row));
            }
        }
        Ok(unseated)
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(crate) fn signable(
        &mut self,
        store: &storage::Step<'_>,
        (table, before): (&str, &Value),
        unhoused: &FxHashSet<(String, String)>,
    ) -> Result<(), Unsealed> {
        let (Some(readers), Some(keys)) = (self.readers.get(table), self.held.keys_mut()) else {
            return Ok(());
        };
        let Some((audience, user)) = readers.member(before) else {
            return Ok(());
        };
        // docs/spec/sync/keys.yaml, Gone
        if unhoused.contains(&(readers.table.clone(), audience.to_owned())) {
            return Ok(());
        }
        let Some(row) = named(store, &readers.table, audience).map_err(Failure::from)? else {
            return Ok(());
        };
        // docs/spec/sync/keys.yaml, Rooted
        let unfiled = value::Minted::decode(&row).is_some()
            && hosted(store, &readers.table, &row)
                .map_err(Failure::from)?
                .is_none();
        let name = (readers.table.clone(), row);
        self.keyed |= keys.met(&name.0, &name.1);
        match keys.signs_removal(&name, user, self.stance.online(), unfiled) {
            Ok(()) => Ok(()),
            Err(Unopened::Unheld(what)) => Err(Unsealed::from(unheld(&format!(
                "removing {user} from {}.{} needs {what}",
                name.0, name.1
            )))),
            Err(unopened) => Err(unsealed_of(&unopened, &name.0, &name.1)),
        }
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
        let Some((audience, user)) = readers.member(before) else {
            return Ok(());
        };
        match named(store, &readers.table, audience)? {
            Some(row) => rekeyable(keys, (&readers.table, &row), user),
            None => Ok(()),
        }
    }

    /// docs/spec/sync/keys.yaml, Owed
    pub(crate) fn owable(&self, store: &EmbeddedStore, adds: bool) -> Result<bool, Failure> {
        if !self.sealing() {
            return Ok(true);
        }
        if let Some(keys) = self.held.keys() {
            if !adds || keys.signs() {
                return Ok(true);
            }
            if keys.unkeyed() != Some(true) && self.answerable() {
                return Ok(false);
            }
            return Err(unheld(
                "this device holds no key of the signed-in user's account",
            ));
        }
        self.unloaded(store).map(|()| false)
    }

    /// docs/spec/sync/keys.yaml, Added
    pub(crate) fn binds(&self) -> bool {
        self.held.keys().is_some()
    }

    /// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
    pub(crate) fn hosts(
        &self,
        store: &storage::Step<'_>,
        rows: &[binding::WatchedDoc],
        removed: &[(String, Value)],
        moved: &[(String, String, Value)],
    ) -> Result<Hosts, StorageError> {
        let mut hosts = Hosts::new();
        if self.held.keys().is_none() {
            return Ok(hosts);
        }
        let mut host = |table: &str, id: &str, audience: bool| -> Result<(), StorageError> {
            let key = (table.to_owned(), id.to_owned());
            let held = if audience {
                named(store, table, id)?
            } else {
                hosted(store, table, id)?
            };
            if !hosts.contains_key(&key)
                && let Some(held) = held
            {
                hosts.insert(key, held);
            }
            Ok(())
        };
        let docs = moved
            .iter()
            .map(|(table, _, doc)| (table, Some(doc)))
            .chain(removed.iter().map(|(table, doc)| (table, Some(doc))))
            .chain(rows.iter().map(|row| (&row.table, row.doc.as_ref())));
        for (table, doc) in docs {
            let Some(readers) = self.readers.get(table) else {
                continue;
            };
            if let Some(audience) = doc
                .and_then(|doc| doc.get(&readers.audience))
                .and_then(Value::as_str)
            {
                host(&readers.table, audience, true)?;
            }
        }
        for row in rows {
            if self.readers.contains_key(&row.table) {
                host(&row.table, &row.id, false)?;
            }
        }
        Ok(hosts)
    }

    /// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
    pub(crate) fn committed(
        &mut self,
        hosts: &Hosts,
        seq: Option<i64>,
        rows: &[binding::WatchedDoc],
        removed: &[(String, Value)],
        moved: &[(String, String, Value)],
    ) {
        let Some(keys) = self.held.keys_mut() else {
            return;
        };
        let hosted = |table: &str, row: &str| -> Result<Option<String>, std::convert::Infallible> {
            Ok(hosts.get(&(table.to_owned(), row.to_owned())).cloned())
        };
        let push = seq.map_or_default(i64::cast_unsigned);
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
                let Ok(()) = owe(keys, &hosted, readers, (table, id), before, (true, push));
                let Ok(()) = owe(keys, &hosted, readers, (table, id), after, (false, push));
            }
        }
        for (table, doc) in removed {
            let Some(readers) = self.readers.get(table) else {
                continue;
            };
            if let Some(member) = doc.get("_id").and_then(Value::as_str) {
                let Ok(()) = owe(keys, &hosted, readers, (table, member), doc, (true, push));
            }
        }
        for row in rows {
            let Some(readers) = self.readers.get(&row.table) else {
                continue;
            };
            if hosts.contains_key(&(row.table.clone(), row.id.clone())) {
                continue;
            }
            if let Some(doc) = &row.doc {
                let Ok(()) = owe(
                    keys,
                    &hosted,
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
        if self.stood.is_none() {
            return Ok(());
        }
        if !self.remembered.is_empty() || !self.unmembered.is_empty() || !self.deletes.is_empty() {
            let kept = KeyringsHeld {
                members: std::mem::take(&mut self.remembered),
                unmembered: std::mem::take(&mut self.unmembered),
                deleted: std::mem::take(&mut self.deletes),
                ..KeyringsHeld::default()
            };
            let written = store.keyrings().keep(&store.identity().key(), &kept);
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

    /// docs/spec/sync/keys.yaml, Resealed
    #[inline(never)]
    pub(crate) fn reseal_push(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        placed: Vec<(Vec<u8>, Place)>,
        reseals: &[remote::Reseal],
    ) -> Result<Option<Swaps>, StorageError> {
        let asking = self.stance.online();
        let Some(keys) = self.held.keys_mut() else {
            return Ok(None);
        };
        let mut waits = false;
        let mut stale: BTreeMap<Vec<u8>, (Place, &str)> = BTreeMap::new();
        for (envelope, place) in placed {
            let Ok(seal::Under { handle, .. }) = seal::sealed_under(&envelope) else {
                continue;
            };
            let Some(reseal) = reseals.iter().find(|reseal| reseal.handle == handle) else {
                continue;
            };
            if stale.contains_key(&envelope) {
                continue;
            }
            let (table, row) = (place.audience.0.as_str(), reseal.row.as_str());
            // docs/spec/sync/sealer.yaml, Needed
            self.keyed |= keys.met(table, row);
            waits |= keys.awaits_generation((table, row), reseal.generation);
            stale.insert(envelope, (place, row));
        }
        let sought = stale.values().filter(|_| waits);
        keys.seek(
            sought
                .map(|(place, row)| (place.audience.0.clone(), (*row).to_owned()))
                .collect(),
        );
        if waits {
            return Ok(None);
        }
        let mut swaps = Vec::new();
        for (envelope, (place, row)) in stale {
            let audience = (place.audience.0.as_str(), row);
            let resolved = resolved(store, keys, &[audience])?;
            let at = (place.table.as_str(), place.field.as_str());
            let sealed = draw(keys, store, |keys| {
                keys.open(audience, at, &envelope, asking)
                    .and_then(|plain| {
                        keys.seal(
                            entropy,
                            audience,
                            at,
                            &plain,
                            &|_, row| resolved.get(row).cloned(),
                            asking,
                        )
                    })
            })?;
            match sealed {
                Ok(sealed) => swaps.push((envelope, sealed)),
                Err(Unopened::Unloaded) => return Ok(None),
                Err(
                    Unopened::Unheld(_)
                    | Unopened::Forged
                    | Unopened::Lacked(_)
                    | Unopened::Unsuited(_),
                ) => {}
            }
        }
        Ok(Some(swaps))
    }

    /// docs/spec/sync/keys.yaml, Resealed; docs/spec/sync/sealer.yaml, Stood
    pub(crate) const fn unloadable(&self) -> bool {
        self.held.failure().is_some()
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed
    pub(crate) fn unslotted(&mut self) -> bool {
        let moves = self.sealing()
            && self.held.keys().is_none()
            && !matches!(self.held.phase(), Some(Unready::Unslotted));
        if moves {
            self.held.wait(Unready::Unslotted);
        }
        moves
    }

    /// docs/spec/sync/sealer.yaml, Stood; docs/spec/errors/codes.yaml, Invariant
    pub(crate) fn seedless(&mut self, failure: &Failure) {
        if self.sealing() {
            self.fail(INVARIANT, failure.clone());
        }
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub(crate) fn seen(&self) -> Option<Seen> {
        self.held.keys().map(|keys| keys.seen(self.loads))
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn kept(&self, seen: Option<&Seen>) -> Vec<value::Digest> {
        self.held
            .keys()
            .map_or_default(|keys| keys.kept_since(seen.map_or_default(|seen| seen.keeps)))
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn tip(
        &self,
        store: &storage::Step<'_>,
        root: &value::Digest,
    ) -> Result<Option<remote::link::wire::Tip>, storage::StorageError> {
        match self.held.keys() {
            Some(keys) => keys.tip(store, root),
            None => Ok(None),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn lacks(
        &self,
        store: &storage::Step<'_>,
        far: &[remote::link::wire::Tip],
    ) -> Result<(Vec<remote::link::wire::Records>, bool), storage::StorageError> {
        match self.held.keys() {
            Some(keys) => keys.lacks(store, far),
            None => Ok((Vec::new(), false)),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn ranged(
        &self,
        store: &storage::Step<'_>,
        root: &[u8; 32],
        far: &[remote::link::senders::Range],
    ) -> Result<Option<remote::link::wire::Records>, storage::StorageError> {
        match self.held.keys() {
            Some(keys) => keys.ranged(store, root, far),
            None => Ok(None),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn linked(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        records: Vec<remote::link::wire::Records>,
    ) -> Result<bool, storage::StorageError> {
        let Some(keys) = self.held.keys_mut() else {
            return Ok(false);
        };
        if records.is_empty() {
            return Ok(false);
        }
        keys.linked(store, records)?;
        keys.advance(store, entropy)?;
        let moved = keys.told();
        self.keyed |= moved;
        Ok(moved)
    }

    /// docs/spec/sync/sealer.yaml, Turn
    #[inline(never)]
    pub(crate) fn turn(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut Entropy,
        answers: &mut Vec<remote::KeyringAnswer>,
    ) -> Result<bool, storage::StorageError> {
        if self.stood.is_none() {
            answers.clear();
            return Ok(false);
        }
        self.caught(store)?;
        let Some(keys) = self.held.keys_mut() else {
            return self.unsent_turn(store, answers);
        };
        self.unsent = None;
        keys.answered(store, &self.queue, answers)?;
        keys.advance(store, entropy)?;
        let moved = keys.told();
        self.keyed |= moved;
        Ok(moved)
    }

    /// docs/spec/sync/keys.yaml, Withheld
    fn unsent_turn(
        &mut self,
        store: &storage::Step<'_>,
        answers: &mut Vec<remote::KeyringAnswer>,
    ) -> Result<bool, storage::StorageError> {
        self.unsent_open(store)?;
        let answers = std::mem::take(answers);
        match self.unsent.as_mut() {
            Some(unsent) => unsent.answered(store, &answers),
            None => Ok(false),
        }
    }

    /// docs/spec/sync/keys.yaml, Withheld
    fn unsent_open(&mut self, store: &storage::Step<'_>) -> Result<(), storage::StorageError> {
        let Some(partition) = self.stood.as_deref() else {
            return Ok(());
        };
        if self.sealing()
            && self
                .unsent
                .as_ref()
                .is_none_or(|unsent| unsent.partition() != partition)
        {
            self.unsent = Some(Unsent::open(store, partition, &self.readers)?);
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Unlocked
    pub(crate) fn status(&self, store: &EmbeddedStore) -> Result<Option<Status>, Failure> {
        if !self.sealing() {
            return Err(keyless());
        }
        match self.held.keys() {
            Some(keys) => Self::read(keys.status(self.answerable())),
            None => self.unloaded(store).map(|()| None),
        }
    }

    /// docs/spec/sync/keys.yaml, Unlocked
    pub(crate) fn devices(
        &mut self,
        store: &EmbeddedStore,
    ) -> Result<Option<Vec<Listed>>, Failure> {
        if !self.sealing() {
            return Err(keyless());
        }
        let answerable = self.answerable();
        match self.held.keys_mut() {
            Some(keys) => Self::read(keys.devices(answerable)),
            None => self.unloaded(store).map(|()| None),
        }
    }

    /// docs/spec/sync/keys.yaml, Observed
    #[inline(never)]
    pub(crate) fn report(&mut self, store: &EmbeddedStore) -> KeysReport {
        let state = match self.status(store) {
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
        let devices = match self.devices(store) {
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
            withheld: u32::try_from(self.withheld.len()).unwrap_or(u32::MAX),
            forged: count(self.forged),
            shape: count(self.shape),
            unopened: count(self.unopened),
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

    /// docs/spec/sync/sealer.yaml, Needed
    pub(crate) const fn online(&self) -> bool {
        self.stance.online()
    }

    /// docs/spec/sync/sealer.yaml, Stood
    fn answerable(&self) -> bool {
        self.stance.online() || self.stance.keying
    }

    /// docs/spec/sync/keys.yaml, Unlocked
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unkeyed(&self, store: &EmbeddedStore) -> Unsealed {
        match self.unloaded(store) {
            Ok(()) => Unsealed {
                failure: Box::new(unheld(
                    "this device holds no key of the signed-in user's account",
                )),
                unready: Some(crate::handlers::Unready::Unlanded),
            },
            Err(failure) => failure.into(),
        }
    }

    /// docs/spec/sync/keys.yaml, Unlocked; docs/spec/sync/sealer.yaml, Stood
    fn unloaded(&self, store: &EmbeddedStore) -> Result<(), Failure> {
        if let Some((_, failure)) = self.held.failure() {
            return Err(failure.clone());
        }
        let moved = self
            .stood
            .as_deref()
            .is_some_and(|stood| !store.identity().named(stood));
        if self.stance.keying
            || moved
            || self.stance.deployment == Deployment::Reached
            || matches!(self.held.phase(), Some(Unready::Unread))
        {
            return Ok(());
        }
        Err(unheld(
            "the device's keys, which only the deployment answers",
        ))
    }

    /// docs/spec/sync/sealer.yaml, Stood; docs/spec/runtime/kernel.yaml, Turn
    pub(crate) fn reached(&mut self, stance: Stance) -> bool {
        let was = std::mem::replace(&mut self.stance, stance);
        self.restated |= was != stance;
        (was.keying && !stance.keying)
            || (was.online() && !stance.online())
            || (!was.identified() && stance.identified())
    }

    /// docs/spec/sync/keys.yaml, Unlock
    pub(crate) fn unlock(
        &mut self,
        entropy: &mut Entropy,
        store: &EmbeddedStore,
        text: &str,
    ) -> Moved {
        let online = self.stance.online();
        self.moving(store, |keys| keys.unlock(entropy, text, online))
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
        let online = self.stance.online();
        self.moving(store.embedded(), |keys| {
            keys.invite(entropy, name, url, online)
        })
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(crate) fn seated(
        &self,
        step: &storage::Step<'_>,
        device: &[u8; 32],
        (seen, unplaced): (Option<&Seen>, &mut BTreeSet<(String, String)>),
    ) -> Result<crate::rooms::Seats, StorageError> {
        let mut seats = BTreeMap::new();
        let mut unnamed = BTreeSet::new();
        if let Some(keys) = self.held.keys() {
            let mut names = keys.seats_since(seen);
            if seen.is_some() {
                names.extend(unplaced.iter().cloned());
            }
            for name in names {
                let mut seat = keys.seated(device, &name);
                if let Some(held) = &mut seat
                    && let remote::link::room::Scope::Audience(row) = &mut held.scope
                {
                    if let Some(hosted) = room(step, &name.0, &name.1)? {
                        row.clone_from(&hosted);
                        held.tables = self.tables(&name.0);
                        held.rule = self.ours(&(name.0.clone(), hosted));
                    } else {
                        // docs/spec/storage/ids.md, Decoded
                        unnamed.insert(name.clone());
                        seat = None;
                    }
                }
                seats.insert(crate::rooms::Place::Audience(name), seat);
            }
        }
        let account = self.account(device).and_then(|approval| match approval {
            crate::rooms::Approval::Approved(account) => Some(*account),
            crate::rooms::Approval::Awaited => None,
        });
        seats.insert(crate::rooms::Place::Account, account);
        *unplaced = unnamed;
        Ok(match seen {
            Some(_) => crate::rooms::Seats::Moved(seats),
            None => crate::rooms::Seats::Whole(
                seats
                    .into_iter()
                    .filter_map(|(place, seat)| Some((place, seat?)))
                    .collect(),
            ),
        })
    }

    /// docs/spec/sync/peers.yaml, Scope; docs/spec/sync/keys.yaml, Approved
    pub(crate) fn account(&self, device: &[u8; 32]) -> Option<crate::rooms::Approval> {
        self.held.keys()?.account(device, self.own())
    }

    /// docs/spec/sync/peers.yaml, Admitted
    pub(crate) fn added(&self, device: &[u8; 32]) -> Option<value::Digest> {
        self.held.keys()?.added(device)
    }

    /// docs/spec/sync/peers.yaml, Scope, Checked, Projected
    pub(crate) fn own(&self) -> (remote::link::room::Tables, remote::link::room::Rule) {
        let audiences: BTreeSet<&str> = self
            .audiences
            .values()
            .map(|audience| audience.table.as_str())
            .chain(self.readers.values().map(|readers| readers.table.as_str()))
            .collect();
        let tables: remote::link::room::Tables = self
            .merged
            .iter()
            .filter(|(table, _)| {
                !audiences.contains(table.as_str())
                    && !self.audiences.contains_key(*table)
                    && !self.readers.contains_key(*table)
            })
            .map(|(table, merged)| (table.clone(), merged.clone()))
            .collect();
        let owned: BTreeSet<String> = tables.keys().cloned().collect();
        (
            tables,
            std::rc::Rc::new(
                move |_: &remote::link::room::Resolve<'_>,
                      table: &str,
                      _: &str,
                      _: Option<&Value>| { Ok(owned.contains(table)) },
            ),
        )
    }

    /// docs/spec/sync/peers.yaml, Checked
    pub(crate) fn tables(&self, audience: &str) -> remote::link::room::Tables {
        self.merged
            .iter()
            .filter(|(table, _)| {
                *table == audience
                    || self
                        .audiences
                        .get(*table)
                        .is_some_and(|named| named.table == audience)
            })
            .map(|(table, merged)| (table.clone(), merged.clone()))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) fn declared(&self) -> Arc<BTreeMap<String, binding::AudienceDef>> {
        Arc::clone(&self.audiences)
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) fn rule(
        &self,
        audience: &(String, String),
        hosted: Hosted,
    ) -> remote::link::room::Rule {
        let named: BTreeMap<String, String> = self
            .audiences
            .iter()
            .filter(|(_, named)| named.table == audience.0)
            .map(|(table, named)| (table.clone(), named.field.clone()))
            .collect();
        let audience = audience.clone();
        std::rc::Rc::new(
            move |resolve: &Resolve<'_>, table: &str, row: &str, value: Option<&Value>| {
                if table == audience.0
                    && hosted(resolve, table, row)?.as_deref() == Some(audience.1.as_str())
                {
                    return Ok(true);
                }
                let Some(Value::Object(object)) = value else {
                    return Ok(false);
                };
                let Some(Value::String(id)) = named.get(table).and_then(|field| object.get(field))
                else {
                    return Ok(false);
                };
                Ok(hosted(resolve, &audience.0, id)?.as_deref() == Some(audience.1.as_str()))
            },
        )
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) fn ours(&self, audience: &(String, String)) -> remote::link::room::Rule {
        self.rule(audience, Box::new(hosted_in))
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
                    if store.ids().hosted_number(each)? == Some(number) {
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
        Ok(named(store, &table, id)?.map(|row| (table, row)))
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
    pub(crate) fn remove(
        &mut self,
        entropy: &mut Entropy,
        store: &EmbeddedStore,
        device: &str,
    ) -> Moved {
        if std::mem::take(&mut self.left) {
            return Moved::Done;
        }
        let online = self.stance.online();
        self.moving(store, |keys| keys.leave(entropy, device, online))
    }

    fn moving(&mut self, store: &EmbeddedStore, act: impl FnOnce(&mut Keys) -> Moved) -> Moved {
        if !self.sealing() {
            return Moved::Refused("EMBEDDED_DEFINITION", keyless().message);
        }
        let Some(keys) = self.held.keys_mut() else {
            return match (self.unloaded(store), self.held.failure()) {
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
            self.held = Held::default();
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

    /// docs/spec/sync/sealer.yaml, Asked
    pub(crate) fn unhanded(&mut self) {
        if let Some(keys) = self.held.keys_mut() {
            keys.unhanded();
        }
    }

    /// docs/spec/sync/sealer.yaml, Asked; docs/spec/sync/keys.yaml, Held
    pub(crate) fn asks(
        &mut self,
        store: &EmbeddedStore,
        broken: &mut crate::broken::Broken,
    ) -> Option<Asks> {
        let mut slot = std::mem::replace(&mut self.asking, storage::Owed::Fresh(()));
        let asks = broken.read(store, &mut slot, |step| self.wanted(step));
        self.asking = slot;
        asks.unwrap_or_else(|| {
            self.unhanded();
            Some(Asks::default())
        })
    }

    /// docs/spec/sync/sealer.yaml, Asked; docs/spec/sync/keys.yaml, Held
    fn wanted(&mut self, store: &storage::Step<'_>) -> Result<Option<Asks>, StorageError> {
        if self.held.keys().is_none() && self.stood.is_some() {
            self.unsent_open(store)?;
            self.caught(store)?;
        }
        let reloaded = std::mem::take(&mut self.reloaded);
        Ok(Some(match (self.held.keys_mut(), self.unsent.as_mut()) {
            (Some(keys), _) => {
                let appends = keys.appends();
                let reads = keys.reads();
                if reads.is_none() && appends.is_empty() && !reloaded {
                    return Ok(None);
                }
                (reads.unwrap_or_default(), appends, reloaded)
            }
            (None, Some(unsent)) => (
                remote::KeyringReads::Whole(BTreeMap::new()),
                unsent.appends(store, &self.queue)?,
                reloaded,
            ),
            (None, None) => (
                remote::KeyringReads::Whole(BTreeMap::new()),
                Vec::new(),
                reloaded,
            ),
        }))
    }
}

/// docs/spec/sync/keys.yaml, Borne
pub(crate) type Seatings = BTreeMap<(String, String), (String, String)>;

/// docs/spec/sync/keys.yaml, Borne; docs/spec/storage/outbox.md, Seals
fn seatings(
    readers: &BTreeMap<String, Readers>,
    store: &storage::Step<'_>,
    user: &str,
    waiting: bool,
) -> Result<Seatings, storage::StorageError> {
    let mut seated = Seatings::new();
    if !waiting {
        return Ok(seated);
    }
    let writes = store.writes();
    let mut previous = None;
    while let Some((seq, queued)) = writes.after(previous)? {
        let push = queued.push;
        previous = Some(seq);
        for image in &push.after_images {
            let storage::push::Image::Value {
                table,
                row_id,
                value,
                ..
            } = image
            else {
                continue;
            };
            let Some(readers) = readers.get(table) else {
                continue;
            };
            let (Some(audience), Some(member)) = (
                value.get(&readers.audience).and_then(Value::as_str),
                value.get(&readers.field).and_then(Value::as_str),
            ) else {
                continue;
            };
            let inserted = || {
                (push.inserts.iter())
                    .any(|insert| insert.table == *table && insert.local_id == *row_id)
            };
            if member != user || !inserted() {
                continue;
            }
            let row = named(store, &readers.table, audience)?;
            let name = (
                readers.table.clone(),
                row.unwrap_or_else(|| audience.to_owned()),
            );
            seated
                .entry(name)
                .or_insert_with(|| (table.clone(), row_id.clone()));
        }
    }
    Ok(seated)
}

/// docs/spec/sync/sealer.yaml, Owes
fn written<'a>(
    images: &'a [storage::push::Image],
    readers: &BTreeMap<String, Readers>,
    keys: &mut Keys,
) -> BTreeMap<(&'a str, &'a str), &'a Value> {
    let mut written = BTreeMap::new();
    for image in images {
        keys.counted.imaged += 1;
        if let storage::push::Image::Value {
            table,
            row_id,
            value,
            ..
        } = image
            && readers.contains_key(table)
        {
            written.insert((table.as_str(), row_id.as_str()), value);
        }
    }
    written
}

/// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
fn queued(
    tables: Tables<'_>,
    store: &storage::Step<'_>,
    keys: &mut Keys,
) -> Result<(), storage::StorageError> {
    let (readers, _) = tables;
    let writes = store.writes();
    let mut images: BTreeMap<(String, String), Value> = BTreeMap::new();
    let mut named: BTreeSet<(bool, String, String, u64)> = BTreeSet::new();
    let mut previous = None;
    let hosting = |table: &str, row: &str| self::named(store, table, row);
    let mut owing = |keys: &mut Keys,
                     table: &str,
                     member: &str,
                     doc: &Value,
                     owed: (bool, u64)|
     -> Result<(), StorageError> {
        let Some(readers) = readers.get(table) else {
            return Ok(());
        };
        let Some(user) = doc.get(&readers.field).and_then(Value::as_str) else {
            return Ok(());
        };
        let (removed, push) = owed;
        named.insert((removed, member.to_owned(), user.to_owned(), push));
        if keys.settles(removed, member, user, push) {
            return Ok(());
        }
        owe(keys, &hosting, readers, (table, member), doc, owed)
    };
    while let Some((seq, queued)) = writes.after(previous)? {
        let push = queued.push;
        previous = Some(seq);
        let inserted: BTreeSet<(&str, &str)> = push
            .inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect();
        keys.sealed_under(store.keyrings().pushed_handles(&push, &queued.sealed)?);
        let written = written(&push.after_images, readers, keys);
        for insert in &push.inserts {
            if let Some(doc) = written.get(&(insert.table.as_str(), insert.local_id.as_str())) {
                owing(keys, &insert.table, &insert.local_id, doc, (false, seq))?;
            }
        }
        for image in push.after_images {
            match image {
                storage::push::Image::Deleted { table, row_id } => {
                    if !readers.contains_key(&table) && !audienced(tables, &table) {
                        continue;
                    }
                    let before = match images.remove(&(table.clone(), row_id.clone())) {
                        Some(doc) => Some(doc),
                        None => writes.base(&table, &row_id)?.map(Value::Object),
                    };
                    if let Some(doc) = before {
                        need(tables, store, keys, (&table, &row_id), &doc)?;
                        owing(keys, &table, &row_id, &doc, (true, seq))?;
                    }
                }
                storage::push::Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                } if readers.contains_key(&table) || audienced(tables, &table) => {
                    need(tables, store, keys, (&table, &row_id), &value)?;
                    if !inserted.contains(&(table.as_str(), row_id.as_str())) {
                        let before = match images.get(&(table.clone(), row_id.clone())) {
                            Some(doc) => Some(doc.clone()),
                            None => writes.base(&table, &row_id)?.map(Value::Object),
                        };
                        if let Some(before) = before {
                            if named_by(tables, (&table, &row_id), &before)
                                != named_by(tables, (&table, &row_id), &value)
                            {
                                need(tables, store, keys, (&table, &row_id), &before)?;
                            }
                            if let Some(readers) = readers.get(&table)
                                && readers.moves(&before, &value)
                            {
                                owing(keys, &table, &row_id, &before, (true, seq))?;
                                owing(keys, &table, &row_id, &value, (false, seq))?;
                            }
                        }
                    }
                    images.insert((table, row_id), value);
                }
                storage::push::Image::Value { .. } => {}
            }
        }
    }
    keys.sweep(&named);
    Ok(())
}

/// docs/spec/sync/sealer.yaml, Needed
fn placed(
    (readers, audiences): Tables<'_>,
    store: &storage::Step<'_>,
    keys: &mut Keys,
) -> Result<(), storage::StorageError> {
    let tables: BTreeSet<&str> = (readers.values().map(|readers| readers.table.as_str()))
        .chain(audiences.values().map(|audience| audience.table.as_str()))
        .collect();
    for room in store.rooms().framed()? {
        for table in &tables {
            if keys.length(table, Some(room.clone())) > 0 {
                keys.seat(table, &room);
            }
        }
    }
    Ok(())
}

/// docs/spec/sync/sealer.yaml, Declared
type Tables<'a> = (
    &'a BTreeMap<String, Readers>,
    &'a BTreeMap<String, binding::AudienceDef>,
);

/// docs/spec/sync/peers.yaml, Keyrings; docs/spec/sync/keys.yaml, Gone
fn audience((readers, audiences): Tables<'_>, table: &str) -> bool {
    readers.values().any(|readers| readers.table == table)
        || audiences.values().any(|audience| audience.table == table)
}

/// docs/spec/sync/sealer.yaml, Needed
fn audienced(tables: Tables<'_>, table: &str) -> bool {
    tables.1.contains_key(table) || audience(tables, table)
}

/// docs/spec/sync/sealer.yaml, Needed
fn named_by<'a>(
    (readers, audiences): Tables<'a>,
    (table, row): (&'a str, &'a str),
    doc: &'a Value,
) -> Option<(&'a str, &'a str)> {
    match audiences.get(table) {
        Some(named) => doc
            .get(&named.field)
            .and_then(Value::as_str)
            .map(|row| (named.table.as_str(), row)),
        None => audience((readers, audiences), table).then_some((table, row)),
    }
}

/// docs/spec/sync/sealer.yaml, Needed
fn need(
    tables: Tables<'_>,
    store: &storage::Step<'_>,
    keys: &mut Keys,
    place: (&str, &str),
    doc: &Value,
) -> Result<(), storage::StorageError> {
    if let Some((table, row)) = named_by(tables, place, doc)
        && let Some(held) = room(store, table, row)?
    {
        keys.seat(table, &held);
    }
    Ok(())
}

/// docs/spec/sync/keys.yaml, Owed; docs/spec/sync/sealer.yaml, Owes
fn owe<E>(
    keys: &mut Keys,
    hosted: &Resolver<'_, E>,
    readers: &Readers,
    member: (&str, &str),
    doc: &Value,
    (removed, push): (bool, u64),
) -> Result<(), E> {
    let audience = doc.get(&readers.audience).and_then(Value::as_str);
    let user = doc.get(&readers.field).and_then(Value::as_str);
    let (Some(audience), Some(user)) = (audience, user) else {
        return Ok(());
    };
    let at = keys.length(&readers.table, hosted(&readers.table, audience)?);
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
    Ok(())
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

/// docs/spec/sync/keys.yaml, Withheld
fn draw<T>(
    keys: &mut Keys,
    store: &storage::Step<'_>,
    seal: impl FnOnce(&mut Keys) -> T,
) -> Result<T, StorageError> {
    let sealed = seal(keys);
    keys.drawn(store)?;
    Ok(sealed)
}

/// docs/spec/fields/sealed.yaml, Attached
fn carried(
    store: &storage::Step<'_>,
    (table, field): (&str, &str),
    row: &Value,
    audience: &str,
) -> Result<bool, StorageError> {
    let Some(id) = row.get("_id").and_then(Value::as_str) else {
        return Ok(false);
    };
    Ok(
        crate::handlers::ids::at(store, table, id, |doc| store.documents().image(doc))?
            .is_some_and(|before| {
                before.get(field) == row.get(field) && before.get(audience) == row.get(audience)
            }),
    )
}

/// docs/spec/fields/sealed.yaml, Audience, Image
#[cold]
#[optimize(size)]
#[inline(never)]
fn immovable((table, field): (&str, &str), audience: &str, keyed: bool) -> Failure {
    let what = if keyed {
        format!(
            "{table}.{field} names a file sealed to the audience the row leaves: name one sealed to the audience it enters"
        )
    } else {
        format!("a move of {table}.{field} between a keyed and a keyless audience of {audience}")
    };
    refused("EMBEDDED_INVALID_ARGUMENT", &what)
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
            Unopened::Unheld(_) | Unopened::Forged | Unopened::Lacked(_) => Unsealed::from(refused(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "a move of {}.{} to audience {}.{}, which this device holds no generation of to seal it again under",
                    place.0, place.1, to.0, to.1
                ),
            )),
        })
}

/// docs/spec/storage/ids.md, First; docs/spec/sync/keys.yaml, Rooted
pub(crate) fn named(
    store: &storage::Step<'_>,
    table: &str,
    id: &str,
) -> Result<Option<String>, StorageError> {
    let Some(row) = RowId::decode(id) else {
        return Ok(None);
    };
    let filed = store.ids().resolve(table, row)?;
    if matches!(filed, storage::Locus::Minted { .. }) {
        return Ok(Some(filed.id().to_owned()));
    }
    hosted(store, table, id)
}

/// docs/spec/sync/peers.yaml, Room
fn room(store: &storage::Step<'_>, table: &str, id: &str) -> Result<Option<String>, StorageError> {
    Ok(named(store, table, id)?.or_else(|| {
        (RowId::decode(id).and_then(RowId::table) == Some(table)).then(|| id.to_owned())
    }))
}

/// docs/spec/fields/sealed.yaml, Call; docs/spec/storage/ids.md, Minted
fn inserted(
    store: &storage::Step<'_>,
    table: &str,
    id: &str,
) -> Result<Option<Value>, StorageError> {
    if value::Minted::decode(id).is_none_or(|minted| minted.table != table) {
        return Ok(None);
    }
    Ok(store
        .writes()
        .run()
        .read(table, id)?
        .and_then(|row| Value::decode(&row.row).ok()))
}

/// docs/spec/sync/sealer.yaml, Noted
pub(crate) fn hosted(
    store: &storage::Step<'_>,
    table: &str,
    id: &str,
) -> Result<Option<String>, StorageError> {
    hosted_in(
        &|table, row| Ok(store.ids().resolve(table, row)?.hosted()),
        table,
        id,
    )
}

/// docs/spec/storage/ids.md, Decoded
pub(crate) fn hosted_in(
    resolve: &Resolve<'_>,
    table: &str,
    id: &str,
) -> Result<Option<String>, StorageError> {
    let Some(row) = RowId::decode(id) else {
        return Ok(None);
    };
    let hosted_id = matches!(row, RowId::Hosted { .. });
    Ok(resolve(table, row)?.or_else(|| hosted_id.then(|| id.to_owned())))
}

/// docs/spec/sync/keys.yaml, Trusted
pub(crate) fn resolved(
    store: &storage::Step<'_>,
    keys: &Keys,
    rows: &[(&str, &str)],
) -> Result<BTreeMap<String, String>, StorageError> {
    let mut resolved = BTreeMap::new();
    for &(table, row) in rows {
        let names = [
            Some(row.to_owned()),
            named(store, table, row)?,
            hosted(store, table, row)?,
            keys.root_name(&(table.to_owned(), row.to_owned())),
        ];
        for name in names.into_iter().flatten() {
            for (table, row) in keys.owed_about(&(table.to_owned(), name)) {
                if let Some(hosted) = hosted(store, &table, &row)? {
                    resolved.insert(row, hosted);
                }
            }
        }
    }
    Ok(resolved)
}

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/keys.yaml, Borne
#[cfg(feature = "counters")]
pub struct Withholder(Sealer);

#[cfg(feature = "counters")]
impl Withholder {
    /// docs/spec/runtime/dispatch.yaml, Harness
    #[must_use]
    pub fn new(schema: &binding::Schema) -> Self {
        Self(Sealer::new(Some(schema)))
    }

    /// docs/spec/sync/keys.yaml, Removed, Borne
    pub fn withheld(&mut self, store: &EmbeddedStore) -> Result<Option<u64>, StorageError> {
        crate::broken::stepped(store, |step| self.0.withheld(step))
    }
}
