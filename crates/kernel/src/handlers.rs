//! docs/spec/runtime/kernel.yaml, Opened; docs/spec/runtime/handlers.yaml, Owned, Action

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a Convex number is an f64: counts, sizes and times cross to it and back at the port"
)]

mod carry;
pub(crate) mod convert;
pub(crate) mod cursor;
mod effect;
mod finish;
pub(crate) mod ids;
mod keys;
mod load;
pub(crate) mod meter;

pub(crate) use meter::Appended;

mod nest;
mod open;
mod page;
mod query;
pub(crate) mod registry;
mod revision;
mod search;
mod session;
mod sleepers;
mod staged;
mod state;
mod system;
pub(crate) mod tracker;
mod vector;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use binding::{Failure, RemoteOptions, WatchChange, WatchedDoc};
use runtime::{Kind, Now, Run, RunId};
use rustc_hash::{FxHashMap, FxHashSet};
use storage::{EmbeddedStore, RunFinish, RunPush, RunStart, ScheduledFunctionKind, StorageError};
use value::{Entropy, Hex, Object, Time, Value, Wall};

use crate::calls::CallId;
use crate::files::Urls;
use crate::sealer::Unsealed;

pub(crate) use self::finish::{answered, keep, record, system_row};
use self::finish::{exceeded, unbounded_text, unread};
use self::ids::Ids;
use self::load::{Script, definition, installed, skewed};
use self::registry::{Declared, Function, Placement, Registry, canonical, scope_of};
pub(crate) use self::registry::{SealedArg, Veil};
use self::session::{Env, Fault, Requested, Session, authored, fault, text, thrown_name};
pub(crate) use self::session::{device_url, gone};
use self::sleepers::Sleepers;
use self::state::{
    Body, Decision, Entry, Finished, Frame, Mode, Mutation, Outcome, ReadState, Replay, Route,
    Staged, State,
};
pub(crate) use self::tracker::ReadSet;

pub(crate) use self::effect::{
    Advanced, After, Commit, Done, Input, Parked, Ran, Rejected, Rerun, Runner, Settled, Wait,
    Wrote,
};
#[cfg(unix)]
pub(crate) use self::load::refused;
#[cfg(unix)]
pub use self::load::{Placed, mapped, place};
pub(crate) use self::load::{Root, pack_schema, trial};
pub(crate) use self::state::{Caller, Ends, Origin, Pins, Split};

/// docs/spec/runtime/kernel.yaml, Validated
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn missing(name: &str) -> Fault {
    fault(
        "EMBEDDED_INVALID_ARGUMENT",
        &value::Reach::absent(canonical(name)),
    )
}

/// docs/spec/runtime/dispatch.yaml, Nested
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn wanted(name: &str, held: Kind, wanted: Kind) -> Fault {
    let word = |kind| match kind {
        Kind::Query => "Query",
        Kind::Mutation => "Mutation",
        Kind::Action => "Action",
    };
    session::invalid(&format!(
        "Trying to execute {} as {}, but it is defined as {}.",
        registry::path(name).concat(),
        word(wanted),
        word(held)
    ))
}

/// docs/spec/runtime/kernel.yaml, Pushed
pub(crate) struct Push {
    pub(crate) function: String,
    pub(crate) schema_hash: String,
    pub(crate) module_graph_hash: String,
}

/// docs/spec/runtime/kernel.yaml, Pushed; docs/spec/storage/outbox.md, Parked
pub(crate) enum Pushed {
    Minted(String),
    Parked(String),
}

impl Pushed {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Minted(id) | Self::Parked(id) => id,
        }
    }
}

pub(crate) struct Call<'a> {
    pub(crate) name: &'a str,
    pub(crate) kind: Kind,
    pub(crate) args: &'a [u8],
    pub(crate) origin: Origin,
    pub(crate) caller: Caller,
}

impl Origin {
    /// docs/spec/runtime/meta.yaml, Internal
    const fn internal(&self) -> bool {
        match self {
            Self::Client { internal, .. } => *internal,
            Self::Job { .. } | Self::Nested { .. } => true,
            Self::Watch { .. } => false,
        }
    }

    const fn sends(&self) -> Option<&(Pushed, Push)> {
        match self {
            Self::Client { push, .. } | Self::Nested { push } => push.as_ref(),
            Self::Job { .. } | Self::Watch { .. } => None,
        }
    }

    /// docs/spec/runtime/value.yaml, Names
    const fn original(&self) -> bool {
        match self {
            Self::Job { .. } => false,
            Self::Client { .. } | Self::Nested { .. } | Self::Watch { .. } => {
                !self.internal() || self.sends().is_some()
            }
        }
    }

    const fn replay(&self) -> Option<&storage::RunCall> {
        match self {
            Self::Client { replay, .. } => replay.as_ref(),
            Self::Job { .. } | Self::Nested { .. } | Self::Watch { .. } => None,
        }
    }

    fn job(&self) -> Option<String> {
        match self {
            Self::Job { id } => Some(id.clone()),
            Self::Client { .. } | Self::Nested { .. } | Self::Watch { .. } => None,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Owned
pub(crate) struct Context<'a, S = storage::Step<'a>> {
    pub(crate) store: &'a S,
    pub(crate) urls: &'a mut Urls,
    pub(crate) now: Time,
    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) standing: &'a str,
    /// docs/spec/fields/sealed.yaml, Call
    pub(crate) sealer: &'a mut crate::sealer::Sealer,
    pub(crate) sealing: &'a mut seal::Entropy,
    /// docs/spec/sync/peers.yaml, Effects
    pub(crate) rooms: &'a mut crate::rooms::Rooms,
    /// docs/spec/mutations/online.yaml, Woken
    pub(crate) live: Option<&'a dyn storage::room::Covers>,
}

impl<S> Context<'_, S> {
    /// docs/spec/storage/lifecycle.yaml, Stepped
    fn lend<'b>(&'b mut self, step: &'b storage::Step<'b>) -> Context<'b> {
        Context {
            store: step,
            urls: self.urls,
            now: self.now,
            standing: self.standing,
            sealer: self.sealer,
            sealing: self.sealing,
            rooms: self.rooms,
            live: self.live,
        }
    }
}

impl Context<'_, EmbeddedStore> {
    /// docs/spec/storage/lifecycle.yaml, Stepped; docs/spec/runtime/kernel.yaml, Broken
    fn step<T>(
        &mut self,
        work: impl FnOnce(&mut Context<'_>) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let store = self.store;
        crate::broken::stepped(store, |step| Ok(work(&mut self.lend(step)))).map_err(authored)?
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
#[derive(Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent fact one run reports, not a state"
)]
pub(crate) struct Reads {
    pub(crate) set: ReadSet,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) walked: meter::Walked,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) proved: meter::Walked,
    pub(crate) waiting: bool,
    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/fields/disclosure.yaml, Manifest
    pub(crate) unreached: bool,
    /// docs/spec/queries/watches.yaml, Unreturned
    pub(crate) unreturned: bool,
    /// docs/spec/queries/watches.yaml, Unreturned
    pub(crate) unmatched: bool,
    /// docs/spec/files/reads.yaml, Uninstalled
    pub(crate) unfiled: bool,
    pub(crate) misses: Vec<String>,
}

impl Reads {
    pub(crate) fn empty() -> Self {
        Self {
            set: ReadSet::empty(),
            walked: meter::Walked::default(),
            proved: meter::Walked::default(),
            waiting: false,
            unreached: false,
            unreturned: false,
            unmatched: false,
            unfiled: false,
            misses: Vec::new(),
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/fields/disclosure.yaml, Unlanded; docs/spec/fields/sealed.yaml, Unkeyed
pub(crate) enum Unready {
    Unlanded,
    /// docs/spec/mutations/online.yaml, Unheld
    Unheld,
    /// docs/spec/mutations/online.yaml, Unheld; docs/spec/fields/sealed.yaml, Looked
    Unmapped(BTreeSet<(String, String)>),
    /// docs/spec/mutations/online.yaml, Woken, Roused
    Dormant {
        rows: Vec<(String, String)>,
        pages: Vec<(value::QueryKey, Arc<storage::page::Request>)>,
    },
}

impl From<Fault> for Unsealed {
    fn from(failure: Fault) -> Self {
        Self {
            failure,
            unready: None,
        }
    }
}

impl Commit {
    /// docs/spec/runtime/kernel.yaml, Recorded
    fn effect(tables: &[&str], rows: Vec<WatchedDoc>, scheduled: bool) -> Self {
        Self {
            change: WatchChange {
                tables: tables.iter().copied().map(str::to_owned).collect(),
                rows,
            },
            scheduled,
            wrote: Wrote::Effect,
        }
    }
}

pub(crate) struct Parts {
    pub(crate) done: Done,
    pub(crate) commit: Option<Box<Commit>>,
    pub(crate) value: Option<Value>,
    pub(crate) unready: Option<Unready>,
    pub(crate) reads: Option<Box<Reads>>,
    pub(crate) opened: bool,
}

impl Ran {
    const fn ended(done: Done) -> Self {
        Self {
            done,
            unready: None,
            opened: false,
            after: After::Ended {
                members: false,
                unvouched: false,
            },
        }
    }

    const fn failed(failure: Fault) -> Self {
        Self::ended(Done::Failed(failure))
    }

    /// docs/spec/runtime/kernel.yaml, Opened
    pub(crate) fn unready() -> Self {
        Self::failed(fault(
            "EMBEDDED_INVARIANT",
            "the application's pack is not installed",
        ))
    }

    pub(crate) fn ends(&mut self, next: Done) {
        self.done = next;
        self.unready = None;
    }

    /// docs/spec/runtime/kernel.yaml, Decided
    pub(crate) const fn members(&self) -> bool {
        matches!(self.after, After::Ended { members: true, .. })
    }

    /// docs/spec/mutations/online.yaml, Crossed
    pub(crate) const fn unvouched(&self) -> bool {
        matches!(
            self.after,
            After::Ended {
                unvouched: true,
                ..
            }
        )
    }

    /// docs/spec/mutations/online.yaml, Unheld
    pub(crate) const fn unheld(&self) -> bool {
        matches!(self.unready, Some(Unready::Unheld | Unready::Unmapped(_)))
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn exceeded(&mut self) {
        self.ends(Done::Threw(exceeded(UNREAD)));
    }

    /// docs/spec/mutations/online.yaml, Crossed
    pub(crate) fn crossed(&mut self) {
        if self.unvouched() && matches!(self.done, Done::Threw(_)) {
            self.done = Done::Threw(authored(StorageError::Unheld(
                "what this call read, made before its store was emptied,".to_owned(),
            )));
        }
    }

    pub(crate) fn into_parts(self) -> Parts {
        let (commit, value, reads) = match self.after {
            After::Query { reads, value } => (None, value, Some(reads)),
            After::Committed { commit, value } => (Some(commit), value, None),
            After::Ended { .. } => (None, None, None),
        };
        Parts {
            done: self.done,
            commit,
            value,
            unready: self.unready,
            reads,
            opened: self.opened,
        }
    }
}

impl Runner {
    pub(crate) const fn call(self) -> Option<CallId> {
        match self {
            Self::Call(call) => Some(call),
            Self::Job | Self::Watch => None,
        }
    }
}

impl From<Fault> for Rejected {
    fn from(failure: Fault) -> Self {
        Self(failure)
    }
}

/// docs/spec/fields/sealed.yaml, Looked
const UNREAD: &str = "a lookup of a hosted id this call names crossed a read limit";

impl Parked {
    /// docs/spec/runtime/kernel.yaml, Awaited, Reopened
    pub(crate) fn ended(self, failure: Failure) -> Self {
        Self {
            failure: Box::new(failure),
            ..self
        }
    }

    /// docs/spec/storage/outbox.md, Parked
    pub(crate) fn refused(&self) -> binding::CoreAnswer {
        binding::CoreAnswer::Threw {
            failure: (*self.failure).clone(),
        }
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn exceeded(self) -> Self {
        Self {
            failure: exceeded(UNREAD),
            ..self
        }
    }
}

/// docs/spec/fields/sealed.yaml, Looked
pub(crate) fn crossed(error: &remote::RemoteError) -> bool {
    meter::Metric::named(&error.to_string()).is_some()
}

/// docs/spec/runtime/kernel.yaml, Awaited
struct Active {
    runner: Runner,
    state: State,
}

pub(crate) struct Handlers {
    script: Script,
    registry: Registry,
    ids: Ids,
    entropy: Entropy,
    next: u64,
    runs: FxHashMap<u64, Active>,
    schema_hash: String,
    module_graph_hash: String,
    /// docs/spec/runtime/kernel.yaml, Awaited
    sleeping: Sleepers,
    /// docs/spec/runtime/kernel.yaml, Opened
    names: value::Names,
}

/// docs/spec/runtime/kernel.yaml, Pushed
fn seed_of(seed: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    let state = seed.encode_utf16().fold(2_166_136_261_u32, |state, unit| {
        (state ^ u32::from(unit)).wrapping_mul(16_777_619)
    });
    out[..4].copy_from_slice(&state.to_le_bytes());
    out
}

/// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/runtime/limits/transactions.yaml, Replay
#[inline(never)]
fn replays(
    store: &storage::Step<'_>,
    meter: &mut meter::Meter,
    args: &Value,
    contexts: [usize; 5],
) -> Result<(), StorageError> {
    let held = meter::Held {
        epoch: matches!(store.identity().epoch()?, Some(storage::Epoch::Named(_))),
        answered: store.writes().run().acked()?.is_some(),
    };
    meter.replays(args, held, contexts)
}

/// docs/spec/runtime/value.yaml, Names
fn reserved(value: &Value) -> Option<&str> {
    match value {
        Value::Object(object) => object.iter().find_map(|(name, value)| {
            if name.starts_with('$') {
                Some(name)
            } else {
                reserved(value)
            }
        }),
        Value::Array(items) => items.iter().find_map(reserved),
        _ => None,
    }
}

/// docs/spec/runtime/kernel.yaml, Validated
struct Admitted {
    name: String,
    placement: Placement,
    args: Value,
    bytes: Vec<u8>,
    marked: crate::sealer::Marked,
    /// docs/spec/fields/sealed.yaml, Attached
    argued: Vec<(Vec<u8>, crate::sealer::Place)>,
    paths: Vec<String>,
    merged: Vec<(String, String)>,
    contexts: [usize; 5],
}

/// docs/spec/runtime/kernel.yaml, Recorded
enum Started {
    Run(f64),
    Answered(Done),
}

impl Handlers {
    /// docs/spec/runtime/kernel.yaml, Opened
    pub(crate) fn open(
        root: &Root,
        entropy: &mut Entropy,
        options: Option<&RemoteOptions>,
    ) -> Result<Self, Failure> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("install registry");
        let mut pack = installed(root).map_err(|error| definition(&error.to_string()))?;
        let registry = runtime::functions(&mut pack)
            .map_err(|error| definition(&error.to_string()))
            .and_then(|described| Registry::decode(&described).map_err(Failure::from))?;
        let manifest = pack.manifest();
        let (schema_hash, module_graph_hash) = (manifest.schema.hex(), manifest.graph.hex());
        options.map_or(Ok(()), |options| {
            skewed(&schema_hash, &module_graph_hash, options)
        })?;
        runtime::Engine::verify(&mut pack).map_err(|error| definition(&error.to_string()))?;
        let draw = entropy.read();
        let mut seed = [0u8; 16];
        seed.copy_from_slice(&draw[..16]);
        let ids = Ids::drawn(entropy);
        let own = Entropy::new(entropy.read());
        Ok(Self {
            script: Script::Placed {
                root: root.clone(),
                seed,
            },
            registry,
            ids,
            entropy: own,
            next: 0,
            runs: FxHashMap::default(),
            schema_hash,
            module_graph_hash,
            sleeping: Sleepers::default(),
            names: value::Names::default(),
        })
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn step(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        input: Input<'_>,
    ) -> Advanced {
        let mut out = Advanced::default();
        match input {
            Input::Call {
                runner,
                call,
                given,
            } => match call.kind {
                Kind::Action => self.start_action(cx, runner, &call, &mut out),
                Kind::Query | Kind::Mutation => {
                    let ran = self.sync(cx, &call, given);
                    out.settled.push(Settled { runner, ran });
                }
            },
            Input::Completed {
                run,
                effect,
                answer,
            } => self.advance(cx, run, effect, &answer, &mut out),
            Input::Refused(parked) => {
                let Parked {
                    run,
                    request,
                    failure,
                    ..
                } = *parked;
                let answer = Err(Rejected(failure));
                self.advance(cx, run, request.effect.0, &answer, &mut out);
            }
            Input::Woke => {
                for (run, effect) in self.sleeping.take_due(cx.now.wall_ms()) {
                    self.advance(cx, run, effect, &Ok(Value::Null), &mut out);
                }
            }
        }
        out
    }

    /// docs/spec/runtime/kernel.yaml, Pushed
    pub(crate) fn hashes(&self) -> (&str, &str) {
        (&self.schema_hash, &self.module_graph_hash)
    }

    /// docs/spec/runtime/handlers.yaml, Skew
    pub(crate) fn skew(&self, options: &RemoteOptions) -> Result<(), Failure> {
        skewed(&self.schema_hash, &self.module_graph_hash, options)
    }

    /// docs/spec/runtime/kernel.yaml, Pushed
    pub(crate) fn push(&mut self, name: &str) -> Option<(String, Push)> {
        self.replicated(name)
            .then(|| (Hex::encode(&self.draw::<16>()), self.pushing(name)))
    }

    fn pushing(&self, name: &str) -> Push {
        Push {
            function: name.to_owned(),
            schema_hash: self.schema_hash.clone(),
            module_graph_hash: self.module_graph_hash.clone(),
        }
    }

    pub(crate) fn functions(&self) -> Value {
        self.registry.placed()
    }

    /// docs/spec/runtime/kernel.yaml, Pushed
    pub(crate) fn hosted(&self, name: &str) -> bool {
        self.registry.hosted(canonical(name)).is_some()
    }

    /// docs/spec/sync/hosted.yaml, Unnamed
    pub(crate) fn absent(&self, name: &str) -> bool {
        let name = canonical(name);
        self.registry.get(name).is_none() && self.registry.hosted(name).is_none()
    }

    fn function(&self, name: &str) -> Option<&Function> {
        self.registry.get(canonical(name))
    }

    /// docs/spec/runtime/kernel.yaml, Pushed
    pub(crate) fn replicated(&self, name: &str) -> bool {
        self.function(name).is_some_and(|function| {
            function.kind == Kind::Mutation && function.placement == Placement::Replicated
        })
    }

    fn readable(&self, name: &str) -> Option<&Declared> {
        self.function(name)
            .and_then(|function| self.registry.declared(function).ok())
    }

    /// docs/spec/runtime/kernel.yaml, Validated; docs/spec/fields/sealed.yaml, Unkeyed
    pub(crate) fn seals(&self, name: &str, args: &[u8]) -> bool {
        self.readable(name)
            .filter(|declared| !declared.sealed.is_empty())
            .is_some_and(|declared| match Value::decode(args) {
                Ok(Value::Object(object)) => declared
                    .sealed
                    .iter()
                    .any(|arg| object.get(&arg.name).is_some()),
                _ => true,
            })
    }

    /// docs/spec/fields/sealed.yaml, Quoted
    pub(crate) fn declares(&self, name: &str) -> bool {
        self.readable(name)
            .is_none_or(|declared| !declared.sealed.is_empty())
    }

    /// docs/spec/mutations/online.yaml, Barrier; docs/spec/fields/sealed.yaml, Unkeyed
    pub(crate) fn keyless(
        &self,
        (step, sealer): (&storage::Step<'_>, &mut crate::sealer::Sealer),
        name: &str,
        args: &Value,
    ) -> Result<bool, Unsealed> {
        let Some(function) = self.function(name) else {
            return Ok(false);
        };
        let declared = self.registry.declared(function).map_err(Failure::from)?;
        sealer.keyless_arguments(step, &declared.sealed, args)
    }

    /// docs/spec/fields/sealed.yaml, Relaid
    pub(crate) fn covers(
        &self,
        sealer: &crate::sealer::Sealer,
        name: &str,
        laid: &value::Object,
    ) -> bool {
        self.registry
            .get(canonical(name))
            .and_then(|function| self.registry.declared(function).ok())
            .is_some_and(|declared| sealer.covers(&declared.sealed, laid))
    }

    /// docs/spec/fields/sealed.yaml, Laid; docs/spec/storage/outbox.md, Parked
    pub(crate) fn seal_laid(
        &self,
        (step, sealer, entropy): (
            &storage::Step<'_>,
            &mut crate::sealer::Sealer,
            &mut seal::Entropy,
        ),
        (name, author): (&str, &crate::calls::Author),
        args: &mut Value,
    ) -> Result<(), Failure> {
        let Some(function) = self.function(name) else {
            return Ok(());
        };
        let declared = self.registry.declared(function)?;
        sealer.seal_laid(step, entropy, (&declared.sealed, author), args)
    }

    /// docs/spec/sync/keys.yaml, Resealed; docs/spec/fields/sealed.yaml, Bound, Call
    pub(crate) fn placed(
        &self,
        sealer: &crate::sealer::Sealer,
        push: &storage::push::Push,
    ) -> Vec<(Vec<u8>, crate::sealer::Place)> {
        let mut placed: Vec<_> = push
            .after_images
            .iter()
            .filter_map(|image| match image {
                storage::push::Image::Value { table, value, .. } => {
                    sealer.places(table, &value.encode(), &mut Vec::new()).ok()
                }
                storage::push::Image::Deleted { .. } => None,
            })
            .flatten()
            .collect();
        placed.extend(
            self.readable(&push.function_name)
                .into_iter()
                .flat_map(|declared| sealer.argued(&declared.sealed, &push.args)),
        );
        placed
    }

    /// docs/spec/runtime/dispatch.yaml, Harness
    #[cfg(feature = "counters")]
    pub(crate) fn forge(&mut self, prefix: [u8; 8]) {
        self.ids.forged = Some(prefix);
    }

    pub(crate) fn local(&self, name: &str) -> bool {
        self.function(name)
            .is_some_and(|function| function.placement == Placement::Local)
    }

    /// docs/spec/runtime/kernel.yaml, Woken
    pub(crate) fn wake(&self) -> Option<Wall> {
        self.sleeping.wake().map(Wall::new)
    }

    /// docs/spec/runtime/kernel.yaml, Trimmed
    pub(crate) fn release(&self) {
        if let Some(engine) = self.script.engine() {
            engine.release();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn running(&self) -> bool {
        !self.runs.is_empty()
    }

    fn draw<const N: usize>(&mut self) -> [u8; N] {
        let drawn = self.entropy.read();
        std::array::from_fn(|at| drawn[at])
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    fn callable(name: &str, function: &Function, call: &Call<'_>) -> Result<(), Fault> {
        let local = function.placement == Placement::Local;
        if function.kind != call.kind {
            return Err(wanted(name, function.kind, call.kind));
        }
        if function.internal && !call.origin.internal() {
            // docs/spec/runtime/meta.yaml, Internal
            return Err(if local {
                fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "Internal local functions are only callable from other local functions.",
                )
            } else {
                missing(name)
            });
        }
        if call.kind == Kind::Action && !local {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("{name} runs on the deployment; the device runs local actions."),
            ));
        }
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    fn validated(
        store: &storage::Step<'_>,
        validator: &value::Validator,
        args: &Value,
    ) -> Result<(), Fault> {
        let refusal = store.ids().refusal(validator, args);
        match refusal.map_err(authored)? {
            Some(refusal) => Err(fault("EMBEDDED_INVALID_ARGUMENT", &refusal.argument())),
            None => Ok(()),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    fn admit(
        &self,
        cx: &mut Context<'_>,
        call: &Call<'_>,
        given: Option<Value>,
    ) -> Result<Admitted, Unsealed> {
        let name = canonical(call.name);
        let function = self.registry.get(name).ok_or_else(|| missing(name))?;
        Self::callable(name, function, call)?;
        let placement = function.placement;
        let declared = self.registry.declared(function).map_err(authored)?;
        let (args, marked) = Self::arguments(cx, declared, placement, call, given)?;
        let (mut paths, mut argued) = (Vec::new(), Vec::new());
        if call.kind == Kind::Mutation {
            if let Some(walk) = &declared.walk {
                walk.references(&args, "", &mut paths);
            }
            paths.sort();
            paths.dedup();
            if cx.sealer.sealing() {
                argued = cx.sealer.argued(&declared.sealed, &args);
            }
        }
        Ok(Admitted {
            name: name.to_owned(),
            placement,
            bytes: args.encode(),
            args,
            marked,
            argued,
            paths,
            merged: declared.merged.clone(),
            contexts: self.registry.replayed(function.context),
        })
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    fn arguments(
        cx: &mut Context<'_>,
        declared: &Declared,
        placement: Placement,
        call: &Call<'_>,
        given: Option<Value>,
    ) -> Result<(Value, crate::sealer::Marked), Unsealed> {
        let store = cx.store;
        let mut args = given
            .or_else(|| Value::decode(call.args).ok())
            .filter(|args| matches!(args, Value::Object(_)))
            .ok_or_else(|| {
                fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "The arguments to a Convex function must be an object.",
                )
            })?;
        // docs/spec/fields/sealed.yaml, Laid
        if matches!(call.origin, Origin::Client { laid: true, .. }) {
            cx.sealer.unlay(store, &declared.sealed, &mut args)?;
        }
        // docs/spec/runtime/kernel.yaml, Validated; docs/spec/runtime/value.yaml, Names
        let original = call.origin.original();
        if original && let Some(name) = reserved(&args) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("Field name {name} starts with a '$', which is reserved."),
            )
            .into());
        }
        ids::filed(store, &mut args).map_err(authored)?;
        let mut forwarded = None;
        if let Some(walk) = &declared.walk {
            let mut unmapped = None;
            let mut rows = Vec::new();
            let mut bind = |tables: &[String], id: &str| -> Result<Option<String>, StorageError> {
                if value::Hosted::decode(id).is_none() {
                    return Ok(None);
                }
                if let Some(local) = ids::reached(store, tables, id)? {
                    return Ok(Some(local).filter(|local| local != id));
                }
                if call.kind != Kind::Query {
                    unmapped.get_or_insert_with(|| tables.join(" or "));
                    rows.extend(tables.iter().map(|table| (table.clone(), id.to_owned())));
                }
                Ok(None)
            };
            walk.rewrite(&mut args, &mut bind).map_err(authored)?;
            if let Some(tables) = unmapped {
                // docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/mutations/online.yaml, Unheld
                let sealed = declared
                    .sealed
                    .iter()
                    .any(|arg| args.get(&arg.name).is_some())
                    && !match cx.sealer.keyless_arguments(store, &declared.sealed, &args) {
                        Err(Unsealed {
                            unready: Some(Unready::Unmapped(_)),
                            ..
                        }) => false,
                        keyless => keyless?,
                    };
                let fault = authored(StorageError::Unheld(format!(
                    "mutation argument references a hosted {tables} id that is not disclosed locally"
                )));
                if sealed {
                    return Err(Unsealed {
                        failure: fault,
                        unready: Some(Unready::Unmapped(rows.into_iter().collect())),
                    });
                }
                forwarded = Some(Unsealed {
                    failure: fault,
                    unready: Some(Unready::Unheld),
                });
            }
        }
        // docs/spec/fields/sealed.yaml, Call
        let sealing = call.kind != Kind::Action && original;
        let (mut attaching, mut marked) = (Vec::new(), Vec::new());
        if sealing && !declared.sealed.is_empty() {
            (attaching, marked) = cx.sealer.seal(store, &declared.sealed, &mut args)?;
        }
        let mut naming = Vec::new();
        if sealing
            && placement != Placement::Local
            && call.kind == Kind::Mutation
            && cx.sealer.filing()
        {
            let sealed: Vec<&str> = declared
                .sealed
                .iter()
                .map(|arg| arg.name.as_str())
                .collect();
            naming = crate::sealer::Sealer::name(store, &sealed, &args)?;
        }
        declared
            .args
            .as_ref()
            .map_or(Ok(()), |validator| Self::validated(store, validator, &args))?;
        // docs/spec/fields/sealed.yaml, Attached
        cx.sealer.attach_all(store, cx.sealing, &attaching)?;
        crate::sealer::Sealer::name_all(store, &naming)?;
        // docs/spec/mutations/online.yaml, Unheld; docs/spec/fields/sealed.yaml, Attached
        forwarded.map_or(Ok(()), Err)?;
        Ok((args, marked))
    }

    /// docs/spec/runtime/dispatch.yaml, Run
    fn begin(&mut self, call: &Call<'_>, admitted: &Admitted, body: Body, mode: Mode) -> State {
        self.next += 1;
        let placement = admitted.placement;
        State {
            run: RunId(self.next),
            caller: Caller {
                identity: call.caller.identity.clone(),
                token: call.caller.token.clone(),
                partition: call.caller.partition.clone(),
            },
            request_id: Hex::encode(&self.draw::<8>()),
            body,
            frames: vec![Frame {
                name: admitted.name.clone(),
                scope: scope_of(&admitted.name),
                placement,
                calls: FxHashMap::default(),
                mode,
                limits: None,
            }],
            meter: meter::Meter::new(placement == Placement::Replicated),
            reads: ReadState::default(),
            kept: crate::sealer::Kept::default(),
            needs: None,
            outcome: Outcome::Unfinished,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Recorded, Broken; docs/spec/storage/end.md, Failed
    fn sync(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        call: &Call<'_>,
        mut given: Option<Value>,
    ) -> Ran {
        enum Work {
            Unadmitted,
            Entered,
            Ran(Box<Ran>),
        }
        let store = cx.store;
        let mut work = Work::Unadmitted;
        let exit = store.step(&mut |step| {
            work = Work::Entered;
            work = Work::Ran(Box::new(self.run(&mut cx.lend(step), call, given.take())));
            Ok(())
        });
        match (exit, work) {
            (exit, Work::Unadmitted) => Ran::ended(Done::Refused(crate::broken::refused(&exit))),
            (Ok(()), Work::Ran(ran)) => *ran,
            // docs/spec/storage/end.md, Sync
            (Err(_), Work::Ran(ran)) if matches!(ran.done, Done::Unsettled(..)) => *ran,
            (Err(error), _) if error.rereads() => Ran::ended(Done::Unread(error)),
            (Err(error), _) => Ran::failed(authored(error)),
            (Ok(()), Work::Entered) => Ran::failed(authored(StorageError::Ended)),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Recorded
    #[expect(
        clippy::unused_result_ok,
        reason = "the run failed with its own error, which the call is answered with"
    )]
    fn run(&mut self, cx: &mut Context<'_>, call: &Call<'_>, given: Option<Value>) -> Ran {
        let mut admitted = match self.admit(cx, call, given) {
            Ok(admitted) => admitted,
            Err(refused) => {
                return Ran {
                    unready: refused.unready,
                    ..Ran::failed(refused.failure)
                };
            }
        };
        let (body, mode) = match call.kind {
            Kind::Mutation => (
                Body::Mutation(Box::new(Mutation {
                    route: match admitted.placement {
                        Placement::Local => Route::Local,
                        Placement::Replicated => Route::Unpushed,
                    },
                    standing: Decision::Local,
                    members: false,
                    removable: FxHashSet::default(),
                    staged: Staged::default(),
                    job: call.origin.job(),
                })),
                Mode::Mutation(Entry::Root),
            ),
            Kind::Query | Kind::Action => (
                Body::Query {
                    pins: match &call.origin {
                        Origin::Watch { pins } => pins.clone(),
                        Origin::Client { .. } | Origin::Job { .. } | Origin::Nested { .. } => {
                            Pins::default()
                        }
                    },
                },
                Mode::Query {
                    paged: false,
                    stale: None,
                },
            ),
        };
        let mut state = self.begin(call, &admitted, body, mode);
        if call.kind == Kind::Query && admitted.placement == Placement::Replicated {
            state.meter.pages();
        }
        for (envelope, place) in std::mem::take(&mut admitted.argued) {
            state.kept.place(&envelope, place);
            state.kept.argued(&envelope);
        }
        state
            .kept
            .argue(&admitted.args, std::mem::take(&mut admitted.marked));
        let mut time = cx.now.wall_ms();
        let mut seeded = None;
        if let Body::Mutation(mutation) = &mut state.body {
            match Self::start(cx.store, &mut state.meter, mutation, call, &admitted) {
                Ok(Started::Run(started)) => time = started,
                Ok(Started::Answered(done)) => return Ran::ended(done),
                Err(failure) => return Ran::failed(failure),
            }
            seeded = match &mutation.route {
                Route::Pushed(replay) => Some(seed_of(&replay.mutation_id)),
                Route::Local | Route::Unpushed => None,
            };
        }
        let seed = seeded.unwrap_or_else(|| self.draw());
        let met = cx.store.held().met();
        let executed = self.execute(
            cx,
            &mut state,
            &admitted.name,
            call.kind,
            &admitted.bytes,
            (seed, time),
        );
        match executed {
            Ok(_) => self.finish(cx, state, met, call.origin.replay().is_some()),
            Err(failure) => {
                if call.kind == Kind::Mutation {
                    cx.store.writes().run().finish(RunFinish::Threw).ok();
                }
                Ran {
                    opened: state.kept.exposed,
                    ..Ran::failed(failure)
                }
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Recorded
    #[inline(never)]
    #[expect(
        clippy::unused_result_ok,
        reason = "the run failed with its own error, which the call is answered with"
    )]
    fn start(
        store: &storage::Step<'_>,
        meter: &mut meter::Meter,
        mutation: &mut Mutation,
        call: &Call<'_>,
        admitted: &Admitted,
    ) -> Result<Started, Fault> {
        let device = matches!(mutation.route, Route::Local);
        let push = call.origin.sends().filter(|_| !device);
        let handed = match call.origin {
            Origin::Client { handed, .. } => handed,
            Origin::Job { .. } | Origin::Nested { .. } | Origin::Watch { .. } => {
                storage::Handed::Unnamed
            }
        };
        let started = store
            .writes()
            .run()
            .start(RunStart {
                device,
                args: push.is_some().then(|| admitted.args.clone()),
                call: call.origin.replay().cloned(),
                push: push.map(|(mutation_id, push)| RunPush {
                    mutation_id: mutation_id.id().to_owned(),
                    function: push.function.clone(),
                    id_paths: admitted.paths.clone(),
                    schema_hash: push.schema_hash.clone(),
                    module_graph_hash: push.module_graph_hash.clone(),
                    handed,
                    declared: admitted.merged.clone(),
                    parked: matches!(mutation_id, Pushed::Parked(_)),
                }),
            })
            .map_err(authored)?;
        if let Some(mut receipt) = started.receipt {
            if let Some(result) = &mut receipt.result {
                ids::filed(store, result).map_err(authored)?;
            }
            return Ok(Started::Answered(answered(receipt)));
        }
        if let Some((mutation_id, _)) = push {
            // docs/spec/storage/maintenance.md, Gate
            if let Err(error) = replays(store, meter, &admitted.args, admitted.contexts) {
                store.writes().run().finish(RunFinish::Threw).ok();
                return Err(authored(error));
            }
            mutation.route = Route::Pushed(Box::new(Replay {
                created_at: started.time,
                mutation_id: mutation_id.id().to_owned(),
                checkpoints: Vec::new(),
                files: Vec::new(),
            }));
        }
        Ok(Started::Run(started.time))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn opened<'a>(
        &'a mut self,
        cx: &'a mut Context<'_>,
    ) -> Result<(&'a mut runtime::Engine, Env<'a>), Fault> {
        let Self {
            script,
            registry,
            ids,
            entropy,
            names,
            ..
        } = self;
        names.keep();
        let engine = script.open(Now::from(cx.now))?;
        let env = Env {
            store: cx.store,
            registry,
            ids,
            urls: cx.urls,
            entropy,
            now: cx.now,
            sealer: cx.sealer,
            served: BTreeMap::new(),
            sealing: cx.sealing,
            names,
        };
        Ok((engine, env))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        state: &mut State,
        name: &str,
        kind: Kind,
        args: &[u8],
        (seed, time): ([u8; 16], f64),
    ) -> Result<Vec<Requested>, Fault> {
        let mono_ms = cx.now.mono_ms();
        let (engine, mut env) = self.opened(cx)?;
        let run = Run {
            id: state.run,
            function: name,
            kind,
            args,
            seed,
            now: Now {
                wall_ms: time,
                mono_ms,
            },
            bounded: state.meter.limited(),
        };
        let mut session = Session::new(&mut env, state);
        #[cfg(feature = "counters")]
        let _run = storage::Phase::enter("handler run");
        engine
            .run(&mut session, run)
            .map_err(|error| fault("EMBEDDED_INVARIANT", &error.to_string()))?;
        session.close_streams()?;
        Ok(std::mem::take(&mut session.requests))
    }
}

/// docs/spec/runtime/kernel.yaml, Awaited, Loaded
enum Nested {
    Answered(Result<Value, Rejected>),
    Parked(Box<Parked>),
}

/// docs/spec/runtime/kernel.yaml, Awaited
enum Performed {
    Now(Result<Value, Rejected>),
    Wait(Wait),
    /// docs/spec/runtime/kernel.yaml, Awaited
    Asleep,
    /// docs/spec/runtime/kernel.yaml, Loaded
    Parked(Box<Parked>),
}

impl Handlers {
    /// docs/spec/runtime/kernel.yaml, Awaited
    fn start_action(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        runner: Runner,
        call: &Call<'_>,
        out: &mut Advanced,
    ) {
        match cx.step(|cx| self.open_action(cx, call)) {
            Err(failure) => out.settled.push(Settled {
                runner,
                ran: Ran::failed(failure),
            }),
            Ok((state, requests)) => {
                let run = state.run.0;
                self.runs.insert(run, Active { runner, state });
                self.drive(cx, run, requests, out);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn open_action(
        &mut self,
        cx: &mut Context<'_>,
        call: &Call<'_>,
    ) -> Result<(State, Vec<Requested>), Fault> {
        let admitted = self
            .admit(cx, call, None)
            .map_err(|refused| refused.failure)?;
        let body = Body::Action {
            job: call.origin.job(),
        };
        let mode = Mode::Query {
            paged: false,
            stale: None,
        };
        let mut state = self.begin(call, &admitted, body, mode);
        let seed = self.draw();
        let time = cx.now.wall_ms();
        let requests = self.execute(
            cx,
            &mut state,
            &admitted.name,
            Kind::Action,
            &admitted.bytes,
            (seed, time),
        )?;
        Ok((state, requests))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn drive(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        requests: Vec<Requested>,
        out: &mut Advanced,
    ) {
        let mut queue: VecDeque<Requested> = requests.into();
        loop {
            if self
                .runs
                .get(&run)
                .is_some_and(|active| !matches!(active.state.outcome, Outcome::Unfinished))
            {
                return self.settle(cx, run, out);
            }
            let Some(request) = queue.pop_front() else {
                return;
            };
            match self.perform(cx, run, &request, out) {
                Performed::Wait(wait) => out.waits.push(wait),
                Performed::Parked(parked) => out.parked.push(*parked),
                Performed::Asleep => {}
                Performed::Now(answer) => match self.resume(cx, run, request.effect, &answer) {
                    Ok(more) => queue.extend(more),
                    Err(failure) => return self.fail(run, failure, out),
                },
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn advance(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        effect: u64,
        answer: &Result<Value, Rejected>,
        out: &mut Advanced,
    ) {
        self.sleeping.remove(run, effect);
        match self.resume(cx, run, runtime::Effect(effect), answer) {
            Ok(requests) => self.drive(cx, run, requests, out),
            Err(failure) => self.fail(run, failure, out),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn fail(&mut self, run: u64, failure: Fault, out: &mut Advanced) {
        if let Some(active) = self.runs.remove(&run) {
            out.settled.push(Settled {
                runner: active.runner,
                ran: Ran {
                    opened: active.state.kept.exposed,
                    ..Ran::failed(failure)
                },
            });
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn settle(&mut self, cx: &mut Context<'_, EmbeddedStore>, run: u64, out: &mut Advanced) {
        let Some(Active { runner, state }) = self.runs.remove(&run) else {
            return;
        };
        let name = state
            .frames
            .first()
            .map_or_default(|frame| frame.name.as_str());
        let limited = state.meter.limited();
        let done = match state.outcome {
            // docs/spec/storage/lifecycle.yaml, Stepped
            Outcome::Finished(Finished::Returned(bytes)) => cx
                .step(|cx| Ok(self.returned(cx.store, name, bytes, false, limited).0))
                .unwrap_or_else(Done::Failed),
            outcome => outcome.unreturned("the action ended without an outcome"),
        };
        out.settled.push(Settled {
            runner,
            ran: Ran {
                opened: state.kept.exposed,
                ..Ran::ended(done)
            },
        });
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn resume(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        effect: runtime::Effect,
        answer: &Result<Value, Rejected>,
    ) -> Result<Vec<Requested>, Fault> {
        let Some(mut active) = self.runs.remove(&run) else {
            return Ok(Vec::new());
        };
        let requests = cx.step(|cx| self.completed(cx, &mut active.state, effect, answer));
        self.runs.insert(run, active);
        requests
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn completed(
        &mut self,
        cx: &mut Context<'_>,
        state: &mut State,
        effect: runtime::Effect,
        answer: &Result<Value, Rejected>,
    ) -> Result<Vec<Requested>, Fault> {
        let now = Now::from(cx.now);
        let (engine, mut env) = self.opened(cx)?;
        let mut session = Session::new(&mut env, state);
        let completed = match answer {
            Ok(value) => {
                let bytes = value.encode();
                engine.complete(&mut session, now, effect, Ok(&bytes))
            }
            Err(Rejected(failure)) => {
                let data = failure.data.as_ref().map(Value::encode);
                engine.complete(
                    &mut session,
                    now,
                    effect,
                    Err(runtime::Rejected {
                        name: thrown_name(failure),
                        code: failure.code.as_deref(),
                        refusal: failure.refusal.as_deref(),
                        message: if data.is_some() && failure.code.is_none() {
                            "ConvexError"
                        } else {
                            &failure.message
                        },
                        data: data.as_deref(),
                    }),
                )
            }
        };
        completed.map_err(|error| fault("EMBEDDED_INVARIANT", &error.to_string()))?;
        session.close_streams()?;
        Ok(std::mem::take(&mut session.requests))
    }

    fn perform(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        request: &Requested,
        out: &mut Advanced,
    ) -> Performed {
        let argument = &request.argument;
        let effect = request.effect.0;
        match request.op {
            0 => Performed::Wait(Wait {
                run,
                effect,
                request: argument.clone(),
            }),
            1 => {
                let until = match argument.get("until") {
                    Some(Value::Float64(until)) => *until,
                    _ => 0.0,
                };
                if until <= cx.now.wall_ms() {
                    return Performed::Now(Ok(Value::Null));
                }
                self.sleeping.insert(run, effect, until);
                Performed::Asleep
            }
            2 => match self.call_effect(cx, run, request, None, out) {
                Nested::Answered(answer) => Performed::Now(answer),
                Nested::Parked(parked) => Performed::Parked(parked),
            },
            op @ 3..=8 => Performed::Now(
                cx.step(|cx| match op {
                    3 => self.schedule_effect(cx, argument, out),
                    4 => Self::cancel_effect(cx, argument, out),
                    5 => self.store_effect(cx, argument, out),
                    6 => Self::get_effect(cx, argument),
                    7 => Self::chunk_effect(cx, argument),
                    _ => vector::search(cx.store, argument),
                })
                .map_err(Rejected::from),
            ),
            op => Performed::Now(Err(
                fault("EMBEDDED_INVARIANT", &format!("no effect {op}")).into()
            )),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn call_effect(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        request: &Requested,
        waited: Option<String>,
        out: &mut Advanced,
    ) -> Nested {
        let rejected =
            |code: &str, message: &str| Nested::Answered(Err(fault(code, message).into()));
        let argument = &request.argument;
        let Some(active) = self.runs.get(&run) else {
            return Nested::Answered(Ok(Value::Null));
        };
        let held = &active.state.caller;
        if cx.standing != held.partition {
            return rejected(
                "EMBEDDED_RUNTIME",
                "The store moved to another identity partition while this work ran; it was not applied.",
            );
        }
        let kind = match text(argument, "kind") {
            Some("mutation") => Kind::Mutation,
            Some("action") => Kind::Action,
            _ => Kind::Query,
        };
        let Some(named) = text(argument, "name") else {
            return rejected(
                "EMBEDDED_UNSUPPORTED",
                "Unsupported component function reference: a call names a function by its path.",
            );
        };
        let name = canonical(named).to_owned();
        let args = argument
            .get("args")
            .cloned()
            .unwrap_or_else(|| Value::Object(Object::new()))
            .encode();
        let caller = Caller {
            identity: held.identity.clone(),
            token: held.token.clone(),
            partition: held.partition.clone(),
        };
        if kind == Kind::Action {
            return rejected(
                "EMBEDDED_UNSUPPORTED",
                "A device action does not run another action yet.",
            );
        }
        let push = self.nested_push(kind, &name, waited);
        let mutation = push.as_ref().map(|(id, _)| id.id().to_owned());
        let call = Call {
            name: &name,
            kind,
            args: &args,
            origin: Origin::Nested { push },
            caller,
        };
        let Parts {
            done,
            commit,
            value,
            unready,
            opened,
            ..
        } = self.sync(cx, &call, None).into_parts();
        if let Some(active) = self.runs.get_mut(&run) {
            active.state.kept.exposed |= opened;
        }
        out.commits.extend(commit.map(|commit| *commit));
        let value = match done {
            Done::Returned(bytes) => match value {
                Some(value) => Ok(value),
                None => Value::decode(&bytes)
                    .map_err(|_| fault("EMBEDDED_INVARIANT", "a call answered no value").into()),
            },
            Done::Threw(failure) | Done::Failed(failure) | Done::Kept(failure) => {
                match (unready, mutation) {
                    // docs/spec/runtime/kernel.yaml, Loaded
                    (
                        Some(
                            loading @ (Unready::Unlanded
                            | Unready::Unmapped(_)
                            | Unready::Dormant { .. }),
                        ),
                        Some(mutation),
                    ) => {
                        return Nested::Parked(Box::new(Parked {
                            run,
                            request: request.clone(),
                            loading,
                            failure,
                            mutation,
                            name,
                            args,
                        }));
                    }
                    _ => Err(failure.into()),
                }
            }
            Done::Unread(error) => Err(authored(error).into()),
            Done::Refused(reason) => Err(authored(reason.error()).into()),
            Done::Unsettled(..) => Err(authored(crate::indeterminate()).into()),
        };
        Nested::Answered(value.and_then(|value| self.delivered(cx, run, value)))
    }

    /// docs/spec/fields/sealed.yaml, Delivered, Quoted
    fn delivered(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        mut value: Value,
    ) -> Result<Value, Rejected> {
        if cx.sealer.sealing() {
            let opened = cx
                .step(|cx| Ok(cx.sealer.open(cx.store, &mut value)))?
                .map_err(|failure| Rejected::from(Box::new(failure)))?;
            if let Some(active) = self.runs.get_mut(&run) {
                active.state.kept.exposed |= opened;
            }
        }
        Ok(value)
    }

    /// docs/spec/runtime/kernel.yaml, Awaited; docs/spec/storage/outbox.md, Parked
    fn nested_push(
        &mut self,
        kind: Kind,
        name: &str,
        waited: Option<String>,
    ) -> Option<(Pushed, Push)> {
        if kind != Kind::Mutation || !self.replicated(name) {
            return None;
        }
        let id = match waited {
            Some(waited) => Pushed::Parked(waited),
            None => Pushed::Minted(format!("action_{}", Hex::encode(&self.draw::<12>()))),
        };
        Some((id, self.pushing(name)))
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    pub(crate) fn rerun(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        parked: Parked,
    ) -> (Advanced, Rerun) {
        let mut out = Advanced::default();
        let Parked {
            run,
            request,
            mutation,
            ..
        } = parked;
        if !self.runs.contains_key(&run) {
            return (out, Rerun::Ended);
        }
        let rerun = match self.call_effect(cx, run, &request, Some(mutation), &mut out) {
            Nested::Parked(parked) => Rerun::Parked(parked),
            Nested::Answered(answer) => {
                let answered = match &answer {
                    Ok(value) => binding::CoreAnswer::Returned {
                        value: value.encode(),
                    },
                    Err(Rejected(failure)) => binding::CoreAnswer::Threw {
                        failure: (**failure).clone(),
                    },
                };
                self.advance(cx, run, request.effect.0, &answer, &mut out);
                Rerun::Answered(answered)
            }
        };
        (out, rerun)
    }

    fn schedule_effect(
        &mut self,
        cx: &mut Context<'_>,
        argument: &Value,
        out: &mut Advanced,
    ) -> Result<Value, Fault> {
        let name = text(argument, "name").ok_or_else(|| {
            fault(
                "EMBEDDED_UNSUPPORTED",
                "A scheduled function is named by its path.",
            )
        })?;
        let function = self.function(name);
        if function.is_none() && !self.hosted(name) {
            return Err(missing(name));
        }
        // docs/spec/mutations/nested.yaml, Staged
        let Some(function) = function.filter(|function| function.placement == Placement::Local)
        else {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "{name} is not a local function: a local function schedules local functions."
                ),
            ));
        };
        let kind = match function.kind {
            Kind::Mutation => ScheduledFunctionKind::Mutation,
            Kind::Action => ScheduledFunctionKind::Action,
            Kind::Query => {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("{name} cannot be scheduled locally."),
                ));
            }
        };
        let Some(Value::Float64(ts)) = argument.get("ts") else {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "The invoke time must be a Date or a finite timestamp",
            ));
        };
        let now = cx.now.now_ms();
        #[expect(clippy::cast_possible_truncation, reason = "a time in milliseconds")]
        let due = (ts * 1000.0).trunc() as i64;
        let job = storage::ScheduledJob::pending(
            (self.ids)
                .fresh(cx.store, "_scheduled_functions")
                .map_err(authored)?,
            (kind, name),
            argument
                .get("args")
                .cloned()
                .unwrap_or_else(|| Value::Object(Object::new())),
            (due, now),
        );
        cx.store.schedules().write(&job).map_err(authored)?;
        let rows = vec![system_row("_scheduled_jobs", job.job_id.clone())];
        out.commits.push(Commit::effect(&[], rows, true));
        Ok(Value::String(job.job_id))
    }

    fn cancel_effect(
        cx: &mut Context<'_>,
        argument: &Value,
        out: &mut Advanced,
    ) -> Result<Value, Fault> {
        let id = text(argument, "id").unwrap_or("");
        let canceled = cx
            .store
            .schedules()
            .cancel(id, cx.now.now_ms(), true)
            .map_err(authored)?;
        let rows = canceled
            .into_iter()
            .map(|job| system_row("_scheduled_jobs", job.job_id));
        out.commits.push(Commit::effect(&[], rows.collect(), true));
        Ok(Value::Null)
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn store_effect(
        &mut self,
        cx: &mut Context<'_>,
        argument: &Value,
        out: &mut Advanced,
    ) -> Result<Value, Fault> {
        let Some(Value::Bytes(bytes)) = argument.get("bytes") else {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "store() expects a Blob.",
            ));
        };
        let storage_id = value::Minted {
            table: "_storage",
            bits: self.draw(),
        }
        .text();
        let stage = cx.store.lifecycle().stage().map_err(authored)?;
        let now = cx.now.now_ms();
        let content_type = text(argument, "contentType")
            .filter(|held| !held.is_empty())
            .map(str::to_owned);
        let written = bytes
            .chunks(stage.chunk.max(1))
            .try_for_each(|piece| cx.store.lifecycle().append(stage.stage, piece))
            .and_then(|()| {
                cx.store.files().write(
                    stage.stage,
                    storage::FileStoreInput {
                        storage_id,
                        content_type,
                        sha256: text(argument, "sha256").map(str::to_owned),
                        created_time: now,
                        updated_time: now,
                    },
                )
            });
        let written = written.map_err(|error| {
            cx.store.lifecycle().discard(stage.stage);
            authored(error)
        })?;
        out.commits.push(Commit::effect(
            &["_pending_uploads", "_id_mappings"],
            vec![system_row("_storage", written.storage_id.clone())],
            false,
        ));
        Ok(Value::String(written.storage_id))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn get_effect(cx: &mut Context<'_>, argument: &Value) -> Result<Value, Fault> {
        match Self::stored_file(cx, argument)? {
            Some(metadata) => session::file_blob(cx.store, &metadata),
            None => Ok(Value::Null),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Fetched
    fn chunk_effect(cx: &mut Context<'_>, argument: &Value) -> Result<Value, Fault> {
        let index = session::chunk_index(argument)?;
        match Self::stored_file(cx, argument)? {
            Some(metadata) => session::file_chunk(cx.store, &metadata, index),
            None => Ok(Value::Null),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn stored_file(
        cx: &mut Context<'_>,
        argument: &Value,
    ) -> Result<Option<storage::FileMetadata>, Fault> {
        let named = text(argument, "storageId").unwrap_or("");
        let local = match value::RowId::decode(named) {
            Some(id) => cx
                .store
                .ids()
                .resolve("_storage", id)
                .map_err(authored)?
                .into_id(),
            None => named.to_owned(),
        };
        let metadata = cx.store.files().read(&local).map_err(authored)?;
        if metadata.as_ref().is_some_and(storage::FileMetadata::held) {
            return Ok(metadata);
        }
        // docs/spec/files/reads.yaml, Uninstalled
        if gone(cx.store, value::RowId::decode(&local))? {
            return Ok(None);
        }
        Err(session::pending_file(named))
    }
}
