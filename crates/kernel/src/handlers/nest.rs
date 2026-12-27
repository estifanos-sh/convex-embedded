//! docs/spec/runtime/dispatch.yaml, Nested; docs/spec/mutations/nested.yaml, Staged

use runtime::Kind;
use rustc_hash::FxHashMap;
use storage::StorageError;
use storage::push::Call;
use value::{Object, Value};

use super::finish::{bounded, unread};
use super::meter::{COUNT, METRICS, Meter, Metric, carried, filed};
use super::registry::{Placement, canonical, component, scope_of};
use super::revision::RESTORE;
use super::session::{Fault, Session, authored, count, fault, invalid, text, unsupported};
use super::state::{Entry, Frame, Lengths, Mode, Route, Undo};

/// docs/spec/runtime/dispatch.yaml, Nested
const LIST: &str = "_component/embedded/rev:list";

/// docs/spec/mutations/revisions.yaml, Bound
const PLACED: &str = "_component/embedded/rev:placed";

/// docs/spec/runtime/dispatch.yaml, Nested
const SESSION: &str = "_reference/childComponent/auth/public/getSession";
const SESSION_NAME: &str = "_component/auth/public:getSession";
/// docs/spec/sync/auth/partitions.yaml, Principal
const SESSION_ARGS: &str =
    r#"{"type":"object","value":{"sessionId":{"fieldType":{"type":"string"},"optional":false}}}"#;

/// docs/spec/mutations/replay.yaml, Deployment
const CHILD: &str = "_reference/childComponent/";

/// docs/spec/mutations/nested.yaml, Depth
const DEPTH: usize = 8;

/// docs/spec/runtime/dispatch.yaml, Nested
#[cold]
#[optimize(size)]
#[inline(never)]
fn deep() -> Fault {
    authored(StorageError::Exceeded(
        "Cross component call depth limit exceeded. Do you have an infinite loop in your app?"
            .to_owned(),
    ))
}

/// docs/spec/runtime/dispatch.yaml, Nested
fn named(argument: &Value) -> Result<String, Fault> {
    text(argument, "name")
        .map(|name| canonical(name).to_owned())
        .or_else(|| text(argument, "reference").and_then(component))
        .ok_or_else(|| {
            unsupported(
                "Unsupported component function reference: a nested call names a function by its path or the embedded component's.",
            )
        })
}

/// docs/spec/runtime/dispatch.yaml, Nested
fn budget(argument: &Value) -> Result<Option<Vec<(Metric, u64)>>, Fault> {
    let Some(budget) = argument.get("transactionLimits") else {
        return Ok(None);
    };
    let Value::Object(_) = budget else {
        return Err(invalid("transactionLimits must be an object"));
    };
    METRICS
        .into_iter()
        .filter_map(|metric| budget.get(metric.name()).map(|amount| (metric, amount)))
        .map(|(metric, amount)| match amount {
            Value::Float64(amount) if amount.fract() == 0.0 && *amount >= 0.0 => {
                Ok((metric, *amount as u64))
            }
            _ => Err(invalid(&format!(
                "transactionLimits.{} must be a non-negative integer",
                metric.name()
            ))),
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

impl Session<'_, '_> {
    /// docs/spec/runtime/schema.yaml, Checked
    fn validated(
        &self,
        validator: Option<&value::Validator>,
        checked: &Value,
        words: fn(&value::Mismatch) -> String,
    ) -> Result<(), Fault> {
        let ids = self.env.store.ids();
        match validator.map(|validator| ids.refusal(validator, checked)) {
            Some(Ok(Some(refusal))) => Err(invalid(&words(&refusal))),
            Some(Err(error)) => Err(authored(error)),
            Some(Ok(None)) | None => Ok(()),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Nested; docs/spec/mutations/nested.yaml, Staged
    fn admit(
        &self,
        name: &str,
        kind: Kind,
        placement: Placement,
        wanted: Kind,
    ) -> Result<(), Fault> {
        if kind != wanted {
            return Err(super::wanted(name, kind, wanted));
        }
        let Some(caller) = self
            .state
            .top()
            .map(|frame| frame.placement)
            .filter(|caller| *caller != placement)
        else {
            return Ok(());
        };
        let word = match placement {
            Placement::Local => "local",
            Placement::Replicated => "replicated",
        };
        let function = format!("{word} function {name}");
        let refused = match caller {
            Placement::Local => format!("Embedded local functions cannot call {function}."),
            Placement::Replicated => value::Reach::called(&function),
        };
        Err(fault("EMBEDDED_INVALID_ARGUMENT", &refused))
    }

    #[inline(never)]
    pub(super) fn nest(&mut self, argument: &Value) -> Result<Value, Fault> {
        let snapshot = argument.get("useStaleSnapshot").and_then(Value::as_bool) == Some(true);
        let kind = match text(argument, "kind") {
            Some("mutation") => Kind::Mutation,
            _ => Kind::Query,
        };
        let call = self.count(argument, kind)?;
        let reference = text(argument, "reference");
        if reference == Some(SESSION) {
            return self.session(argument);
        }
        // docs/spec/mutations/replay.yaml, Deployment
        if let Some(function) = reference
            .filter(|reference| component(reference).is_none())
            .and_then(|reference| reference.strip_prefix(CHILD))
        {
            return Err(self.deployment(&format!("component function {function}")));
        }
        let name = named(argument)?;
        let Some(function) = self.env.registry.get(&name) else {
            return Err(super::missing(&name));
        };
        self.admit(&name, function.kind, function.placement, kind)?;
        if snapshot && !self.writing() {
            return Err(invalid(
                "`useStaleSnapshot` is only supported in mutations, not queries.",
            ));
        }
        let mut args = argument
            .get("args")
            .filter(|args| matches!(args, Value::Object(_)))
            .cloned()
            .unwrap_or_else(|| Value::Object(Object::new()));
        match name.as_str() {
            LIST => self.lineage(&mut args)?,
            PLACED => self.placed(&mut args)?,
            _ => {}
        }
        // docs/spec/runtime/shim.yaml, Spelled
        let arguments = count(argument.get("size")).unwrap_or_else(|| 2 + args.size());
        self.state.meter.sent(&name, arguments).map_err(authored)?;
        let declared = self.env.registry.declared(function).map_err(authored)?;
        self.validated(declared.args.as_ref(), &args, value::Mismatch::argument)?;
        let budget = budget(argument)?;
        let turned = self.turned(&name, snapshot)?;
        // docs/spec/runtime/meta.yaml, Uncharged
        let stale = snapshot && kind == Kind::Query;
        let outer = stale.then(|| self.enter());
        let limits = match self.metered(
            &name,
            kind == Kind::Mutation,
            function.context,
            turned,
            budget.as_deref(),
            stale.then_some(function.load),
        ) {
            Ok(limits) => limits,
            Err(error) => {
                self.leave(outer);
                return Err(error);
            }
        };
        let before = self.lengths();
        let undo = match self.entered(&name, kind, &mut args) {
            Ok(undo) => undo,
            Err(error) => {
                // docs/spec/runtime/dispatch.yaml, Nested
                self.state.meter.ended(&name);
                self.forget(&before);
                if let Some(limits) = limits {
                    self.state.meter.restore(limits);
                }
                self.leave(outer);
                return Err(error);
            }
        };
        let mode = match undo {
            Some(undo) => Mode::Mutation(Entry::Nested {
                undo,
                call: call.map(|call| (call, arguments)),
            }),
            None => Mode::Query {
                paged: false,
                stale: outer,
            },
        };
        self.state.frames.push(Frame {
            name: name.clone(),
            scope: scope_of(&name),
            placement: function.placement,
            calls: FxHashMap::default(),
            mode,
            limits,
        });
        let mut out = Object::new();
        if name == RESTORE {
            out.insert("restore", Value::Boolean(true));
        }
        out.insert("name", Value::String(name));
        out.insert("args", args);
        Ok(Value::Object(out))
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Revised
    fn entered(&mut self, name: &str, kind: Kind, args: &mut Value) -> Result<Option<Undo>, Fault> {
        self.revision_args(name, args)?;
        let (Kind::Mutation, Some(mutation)) = (kind, self.state.mutation()) else {
            return Ok(None);
        };
        let effects = mutation.staged.effects.mark();
        let lengths = self.lengths();
        Ok(Some(Undo {
            writes: self.env.store.writes().run().mark().map_err(authored)?,
            meter: self.state.meter.mark(),
            effects,
            lengths,
        }))
    }

    /// docs/spec/sync/auth/partitions.yaml, Principal
    fn session(&mut self, argument: &Value) -> Result<Value, Fault> {
        let empty = Value::Object(Object::new());
        let args = argument.get("args").unwrap_or(&empty);
        // docs/spec/runtime/dispatch.yaml, Foreseen
        self.metered(SESSION_NAME, false, 0, false, None, None)?;
        // docs/spec/sync/auth/partitions.yaml, Principal
        let shape = Value::parse(SESSION_ARGS)
            .map_err(|_| fault("EMBEDDED_INVARIANT", "Convex Auth's getSession validator"))?;
        self.validated(
            Some(&value::Validator::compile(&shape, &[])),
            args,
            value::Mismatch::argument,
        )?;
        let asked = args.get("sessionId").and_then(Value::as_str);
        let own = self
            .state
            .caller
            .identity
            .as_ref()
            .and_then(|identity| identity.get("subject"))
            .and_then(Value::as_str);
        let user = self.env.store.identity().user().map_err(authored)?;
        match (asked, user) {
            (Some(asked), Some(user)) if own == Some(asked) => {
                let mut session = Object::with_capacity(1);
                session.insert("userId", Value::String(user));
                let mut out = Object::with_capacity(1);
                out.insert("answered", Value::Object(session));
                Ok(Value::Object(out))
            }
            _ => Err(unsupported(
                "A device answers Convex Auth's getSession for the session it is signed in with alone.",
            )),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Revised
    fn lineage(&mut self, args: &mut Value) -> Result<(), Fault> {
        let Value::Object(fields) = args else {
            return Ok(());
        };
        let Some(Value::Object(place)) = fields.get("where") else {
            return Ok(());
        };
        let (Some(table), Some(row)) = (
            place.get("table").and_then(Value::as_str),
            place.get("rowId").and_then(Value::as_str),
        ) else {
            return Ok(());
        };
        let lineage = super::ids::lineage(self.env.store, table, row).map_err(authored)?;
        let kept = self.env.store.embedded().named(table).map_err(authored)?;
        self.state
            .meter
            .addressed(row, kept, lineage != row, false, &[])
            .map_err(authored)?;
        let hosted = self.env.store.held().hosted(table, &lineage);
        let mut place = place.clone();
        place.insert("hosted", Value::String(hosted.map_err(authored)?));
        place.insert("lineage", Value::String(lineage));
        fields.insert("where", Value::Object(place));
        Ok(())
    }

    /// docs/spec/mutations/revisions.yaml, Bound
    fn placed(&mut self, args: &mut Value) -> Result<(), Fault> {
        let Value::Object(fields) = args else {
            return Ok(());
        };
        let Some(place) = fields.get("place").and_then(Value::as_str) else {
            return Ok(());
        };
        let Some(id) = value::RowId::decode(place) else {
            return Ok(());
        };
        let ids = self.env.store.ids();
        let Some(table) = ids.owner(id).map_err(authored)? else {
            return Ok(());
        };
        let hosted = self.env.store.held().hosted(&table, place);
        let hosted = hosted.map_err(authored)?;
        fields.insert("hosted", Value::String(hosted));
        Ok(())
    }

    /// docs/spec/runtime/meta.yaml, Nested, Uncharged
    fn turned(&mut self, name: &str, stale: bool) -> Result<bool, Fault> {
        let caller = self.state.frames.last().map_or(name, |frame| &frame.name);
        self.state
            .meter
            .turned(caller, name, stale)
            .map_err(authored)
    }

    /// docs/spec/runtime/dispatch.yaml, Nested; docs/spec/runtime/meta.yaml, Uncharged
    fn metered(
        &mut self,
        name: &str,
        mutation: bool,
        context: usize,
        turned: bool,
        budget: Option<&[(Metric, u64)]>,
        stale: Option<usize>,
    ) -> Result<Option<[u64; COUNT]>, Fault> {
        let meter = &mut self.state.meter;
        let limits = meter
            .called(name, mutation, context, turned, budget)
            .map_err(authored)?;
        if let Some(load) = stale {
            meter.apart(name, load).map_err(authored)?;
        }
        Ok(limits)
    }

    /// docs/spec/mutations/nested.yaml, Framed, Depth
    fn count(&mut self, argument: &Value, kind: Kind) -> Result<Option<Call>, Fault> {
        let call = match kind {
            Kind::Mutation => {
                self.state.meter.attempted();
                self.counted(argument)
            }
            Kind::Query | Kind::Action => None,
        };
        if self.state.meter.limited() && self.state.frames.len() >= DEPTH {
            return Err(deep());
        }
        Ok(call)
    }

    /// docs/spec/mutations/nested.yaml, Framed
    fn counted(&mut self, argument: &Value) -> Option<Call> {
        let function = canonical(text(argument, "name")?).to_owned();
        let index = self
            .state
            .frames
            .last_mut()?
            .calls
            .entry(function.clone())
            .or_default();
        let call = Call {
            function,
            index: *index,
        };
        *index = index.saturating_add(1);
        Some(call)
    }

    fn lengths(&self) -> Lengths {
        let replay = self.state.replay();
        Lengths {
            audienced: self
                .state
                .mutation()
                .map_or_default(|mutation| mutation.staged.audienced.len()),
            checkpoints: replay.map_or_default(|replay| replay.checkpoints.len()),
            files: replay.map_or_default(|replay| replay.files.len()),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn forget(&mut self, kept: &Lengths) {
        let Some(mutation) = self.state.mutation_mut() else {
            return;
        };
        mutation.staged.audienced.truncate(kept.audienced);
        if let Route::Pushed(replay) = &mut mutation.route {
            replay.checkpoints.truncate(kept.checkpoints);
            replay.files.truncate(kept.files);
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Carried
    fn carried(
        &mut self,
        name: &str,
        call: Option<&(Call, usize)>,
        undo: &Undo,
    ) -> Result<(), Fault> {
        let (Some((_, arguments)), Some(replay)) = (call, self.state.replay()) else {
            return Ok(());
        };
        let depth = 1 + self
            .state
            .frames
            .iter()
            .filter(|held| {
                matches!(
                    held.mode,
                    Mode::Mutation(Entry::Nested { call: Some(_), .. })
                )
            })
            .count();
        let checkpoints = replay.checkpoints.get(undo.lengths.checkpoints..);
        let files = replay.files.get(undo.lengths.files..);
        let bytes = arguments
            + checkpoints
                .into_iter()
                .flatten()
                .map(|checkpoint| carried(checkpoint, depth))
                .sum::<usize>()
            + files
                .into_iter()
                .flatten()
                .map(|file| filed(file, depth))
                .sum::<usize>();
        let Some(refusal) = self.state.meter.carries(name, bytes) else {
            return Ok(());
        };
        self.state.exceed(refusal.clone());
        Err(authored(StorageError::Exceeded(refusal)))
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn enter(&mut self) -> Box<Meter> {
        let narrowed = self.state.meter.stale();
        Box::new(std::mem::replace(&mut self.state.meter, narrowed))
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn leave(&mut self, outer: Option<Box<Meter>>) {
        if let Some(outer) = outer {
            self.state.meter = *outer;
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn left(&mut self) -> Option<Frame> {
        let mut frame = self.state.frames.pop()?;
        if let Some(limits) = frame.limits.take() {
            self.state.meter.restore(limits);
        }
        self.state.meter.ended(&frame.name);
        if let Mode::Query {
            stale: Some(outer), ..
        } = &mut frame.mode
        {
            std::mem::swap(&mut self.state.meter, outer);
        }
        Some(frame)
    }

    #[inline(never)]
    pub(super) fn unnest(&mut self, result: &[u8]) -> Result<(), Fault> {
        let Some(frame) = self.left() else {
            return Ok(());
        };
        let bounds = if self.state.meter.limited() {
            bounded(&frame.name, result)
        } else {
            Ok(())
        };
        match &frame.mode {
            Mode::Mutation(Entry::Nested { undo, call, .. }) => {
                let answered = bounds
                    .and_then(|()| self.state.meter.answered(&frame.name).map_err(authored))
                    .and_then(|()| self.carried(&frame.name, call.as_ref(), undo));
                if let Err(error) = answered {
                    self.rolled(undo)?;
                    return Err(error);
                }
                self.release(undo.writes)?;
            }
            Mode::Mutation(Entry::Root) | Mode::Query { .. } => bounds?,
        }
        // docs/spec/mutations/nested.yaml, Rollback
        if let Some(function) = self.env.registry.get(&frame.name) {
            let declared = self.env.registry.declared(function).map_err(authored)?;
            if let Some(returns) = &declared.returns {
                let result = Value::decode(result).map_err(|_| unread())?;
                self.validated(Some(returns), &result, value::Mismatch::returned)?;
            }
        }
        if let Mode::Query { paged: true, .. } = frame.mode {
            if self.state.spent() {
                return Err(invalid(
                    "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.",
                ));
            }
            self.state.spend();
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn rewind(&mut self) -> Result<Value, Fault> {
        if let Some(Frame {
            mode: Mode::Mutation(Entry::Nested { undo, .. }),
            ..
        }) = self.left()
        {
            self.rolled(&undo)?;
        }
        Ok(Value::Null)
    }

    /// docs/spec/mutations/nested.yaml, Rollback
    fn rolled(&mut self, undo: &Undo) -> Result<(), Fault> {
        self.env
            .store
            .writes()
            .run()
            .rewind(undo.writes)
            .map_err(authored)?;
        self.release(undo.writes)?;
        self.state.meter.rewind(undo.meter);
        if let Some(mutation) = self.state.mutation_mut() {
            mutation.staged.effects.rewind(undo.effects);
        }
        self.forget(&undo.lengths);
        Ok(())
    }

    /// docs/spec/mutations/nested.yaml, Rollback
    fn release(&self, writes: u32) -> Result<(), Fault> {
        let held = self
            .state
            .frames
            .iter()
            .any(|held| matches!(held.mode, Mode::Mutation(Entry::Nested { .. })));
        if held {
            return Ok(());
        }
        self.env
            .store
            .writes()
            .run()
            .release(writes)
            .map_err(authored)
    }
}
