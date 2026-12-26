//! docs/spec/runtime/dispatch.yaml, Nested; docs/spec/mutations/nested.yaml, Staged

use runtime::Kind;
use storage::StorageError;
use storage::push::Call;
use value::{Object, Value};

use super::meter::{COUNT, METRICS, Mark, Meter, Metric, carried, filed};
use super::registry::{Placement, canonical, component, scope_of};
use super::revision::RESTORE;
use super::session::{Fault, Session, authored, count, fault, invalid, text, unsupported};
use super::state::{EffectsMark, Frame, Staged};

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
    if let Some(named) = text(argument, "name") {
        Ok(canonical(named).to_owned())
    } else if let Some(name) = text(argument, "reference").and_then(component) {
        Ok(name)
    } else {
        Err(unsupported(
            "Unsupported component function reference: a nested call names a function by its path or the embedded component's.",
        ))
    }
}

impl Session<'_, '_> {
    /// docs/spec/runtime/schema.yaml, Checked
    fn validated(
        &self,
        validator: Option<&value::Validator>,
        checked: &Value,
        words: fn(&value::Mismatch) -> String,
    ) -> Result<(), Fault> {
        let hosted = self.env.store.id().hosted();
        match validator.map(|validator| hosted.refusal(validator, checked)) {
            Some(Ok(Some(refusal))) => Err(invalid(&words(&refusal))),
            Some(Err(error)) => Err(authored(error)),
            Some(Ok(None)) | None => Ok(()),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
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
        let Some(caller) = self.state.top().map(|frame| frame.placement) else {
            return Ok(());
        };
        if caller != placement {
            let word = if placement == Placement::Local {
                "local"
            } else {
                "replicated"
            };
            let function = format!("{word} function {name}");
            let refused = if caller == Placement::Local {
                format!("Embedded local functions cannot call {function}.")
            } else {
                value::Reach::called(&function)
            };
            return Err(fault("EMBEDDED_INVALID_ARGUMENT", &refused));
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn nest(&mut self, argument: &Value) -> Result<Value, Fault> {
        let stale = argument.get("useStaleSnapshot").and_then(Value::as_bool) == Some(true);
        let call = self.count(argument)?;
        if text(argument, "reference") == Some(SESSION) {
            return self.session(argument);
        }
        // docs/spec/mutations/replay.yaml, Deployment
        if let Some(function) = text(argument, "reference")
            .filter(|reference| component(reference).is_none())
            .and_then(|reference| reference.strip_prefix(CHILD))
        {
            return Err(self.deployment(&format!("component function {function}")));
        }
        let name = named(argument)?;
        let kind = match text(argument, "kind") {
            Some("mutation") => Kind::Mutation,
            _ => Kind::Query,
        };
        let Some(function) = self.env.registry.get(&name) else {
            return Err(super::missing(&name));
        };
        self.admit(&name, function.kind, function.placement, kind)?;
        if stale && !self.state.mutation {
            return Err(invalid(
                "`useStaleSnapshot` is only supported in mutations, not queries.",
            ));
        }
        let mut args = argument
            .get("args")
            .filter(|args| matches!(args, Value::Object(_)))
            .cloned()
            .unwrap_or_else(|| Value::Object(Object::new()));
        if name == LIST {
            self.lineage(&mut args)?;
        } else if name == PLACED {
            self.placed(&mut args)?;
        }
        // docs/spec/runtime/shim.yaml, Spelled
        let arguments = count(argument.get("size")).unwrap_or_else(|| 2 + args.size());
        self.state.meter.sent(&name, arguments).map_err(authored)?;
        let declared = self.env.registry.declared(function).map_err(authored)?;
        self.validated(declared.args.as_ref(), &args, value::Mismatch::argument)?;
        let budget = Self::budget(argument)?;
        let turned = self.turned(&name, stale)?;
        // docs/spec/runtime/meta.yaml, Uncharged
        let stale = stale.then(|| self.enter());
        let limits = match self.metered(
            &name,
            kind == Kind::Mutation,
            function.context,
            turned,
            budget.as_deref(),
            stale.is_some().then_some(function.load),
        ) {
            Ok(limits) => limits,
            Err(error) => {
                self.leave(stale);
                return Err(error);
            }
        };
        let staged = self.staged();
        if let Err(error) = self.revision_args(&name, &mut args) {
            self.unstart(&name, staged);
            self.unbudget(limits, stale);
            return Err(error);
        }
        let mark = if kind == Kind::Mutation {
            let mark = match self.env.store.run().mark() {
                Ok(mark) => mark,
                Err(error) => {
                    self.unstart(&name, staged);
                    self.unbudget(limits, stale);
                    return Err(authored(error));
                }
            };
            Some((
                mark,
                self.state.meter.mark(),
                self.state.effects.mark(),
                self.staged(),
            ))
        } else {
            None
        };
        let placement = function.placement;
        self.state.frames.push(Frame {
            scope: scope_of(&name),
            name: name.clone(),
            placement,
            mark,
            call: call.map(|call| (call, arguments)),
            calls: rustc_hash::FxHashMap::default(),
            limits,
            stale,
            paged: (kind == Kind::Query).then_some(false),
        });
        let mut out = Object::new();
        if name == RESTORE {
            out.insert("restore", Value::Boolean(true));
        }
        out.insert("name", Value::String(name));
        out.insert("args", args);
        Ok(Value::Object(out))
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
        let lineage = match value::RowId::decode(row) {
            Some(id) => self.env.store.id().lineage(table, id).map_err(authored)?,
            None => row.to_owned(),
        };
        let kept = self.env.store.embedded().named(table).map_err(authored)?;
        self.state
            .meter
            .addressed(row, kept, lineage != row, false, &[])
            .map_err(authored)?;
        let hosted = self.env.store.fields().hosted(table, &lineage);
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
        let ids = self.env.store.id();
        let Some(table) = ids.owner(id).map_err(authored)? else {
            return Ok(());
        };
        let hosted = self.env.store.fields().hosted(&table, place);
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
    fn count(&mut self, argument: &Value) -> Result<Option<Call>, Fault> {
        if text(argument, "kind") == Some("mutation") {
            self.state.meter.attempted();
        }
        let call = self.counted(argument);
        if self.state.meter.limited() && self.state.frames.len() >= DEPTH {
            return Err(deep());
        }
        Ok(call)
    }

    fn counted(&mut self, argument: &Value) -> Option<Call> {
        if text(argument, "kind") != Some("mutation") {
            return None;
        }
        let function = canonical(text(argument, "name")?);
        let calls = &mut self.state.frames.last_mut()?.calls;
        let index = match calls.get_mut(function) {
            Some(count) => count,
            None => calls.entry(function.to_owned()).or_default(),
        };
        let call = Call {
            function: function.to_owned(),
            index: *index,
        };
        *index = index.saturating_add(1);
        Some(call)
    }

    fn staged(&self) -> Staged {
        let replay = self.state.replay.as_ref();
        Staged {
            checkpoints: replay.map_or_default(|replay| replay.checkpoints.len()),
            files: replay.map_or_default(|replay| replay.files.len()),
            audienced: self.state.audienced.len(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn unstart(&mut self, name: &str, kept: Staged) {
        self.state.meter.unstarted(name);
        self.forget(kept);
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn forget(&mut self, kept: Staged) {
        self.state.audienced.truncate(kept.audienced);
        if let Some(replay) = &mut self.state.replay {
            replay.checkpoints.truncate(kept.checkpoints);
            replay.files.truncate(kept.files);
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Carried
    fn carried(
        &mut self,
        name: &str,
        call: Option<&(Call, usize)>,
        staged: Staged,
    ) -> Result<(), Fault> {
        let (Some((_, arguments)), Some(replay)) = (call, &self.state.replay) else {
            return Ok(());
        };
        let depth = 1 + self
            .state
            .frames
            .iter()
            .filter(|held| held.call.is_some())
            .count();
        let checkpoints = replay
            .checkpoints
            .get(staged.checkpoints..)
            .unwrap_or_default();
        let files = replay.files.get(staged.files..).unwrap_or_default();
        let bytes = arguments
            + checkpoints
                .iter()
                .map(|checkpoint| carried(checkpoint, depth))
                .sum::<usize>()
            + files.iter().map(|file| filed(file, depth)).sum::<usize>();
        let Some(refusal) = self.state.meter.carries(name, bytes) else {
            return Ok(());
        };
        self.state.late.get_or_insert_with(|| refusal.clone());
        Err(authored(StorageError::Exceeded(refusal)))
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn budget(argument: &Value) -> Result<Option<Vec<(Metric, u64)>>, Fault> {
        let Some(budget) = argument.get("transactionLimits") else {
            return Ok(None);
        };
        if !matches!(budget, Value::Object(_)) {
            return Err(invalid("transactionLimits must be an object"));
        }
        let mut named = Vec::new();
        for metric in METRICS {
            match budget.get(metric.name()) {
                None => {}
                Some(Value::Float64(amount)) if amount.fract() == 0.0 && *amount >= 0.0 => {
                    named.push((metric, *amount as u64));
                }
                Some(_) => {
                    return Err(invalid(&format!(
                        "transactionLimits.{} must be a non-negative integer",
                        metric.name()
                    )));
                }
            }
        }
        Ok(Some(named))
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn unbudget(&mut self, limits: Option<[u64; COUNT]>, stale: Option<(bool, Meter)>) {
        if let Some(limits) = limits {
            self.state.meter.restore(limits);
        }
        self.leave(stale);
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn enter(&mut self) -> (bool, Meter) {
        let narrowed = self.state.meter.stale();
        let meter = std::mem::replace(&mut self.state.meter, narrowed);
        let mutation = std::mem::replace(&mut self.state.mutation, false);
        (mutation, meter)
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn leave(&mut self, stale: Option<(bool, Meter)>) {
        if let Some((mutation, meter)) = stale {
            self.state.mutation = mutation;
            self.state.meter = meter;
        }
    }

    #[inline(never)]
    pub(super) fn unnest(&mut self, result: &[u8]) -> Result<(), Fault> {
        let Some(frame) = self.state.frames.pop() else {
            return Ok(());
        };
        if let Some(limits) = frame.limits {
            self.state.meter.restore(limits);
        }
        self.state.meter.returned(&frame.name);
        self.leave(frame.stale);
        let bounded = if self.state.meter.limited() {
            super::bounded(&frame.name, result)
        } else {
            Ok(())
        };
        match frame.mark {
            None => bounded?,
            Some(mark) => {
                let answered = bounded
                    .and_then(|()| self.state.meter.answered(&frame.name).map_err(authored))
                    .and_then(|()| self.carried(&frame.name, frame.call.as_ref(), mark.3))
                    .and_then(|()| self.state.meter.adopted(&frame.name).map_err(authored));
                if let Err(error) = answered {
                    self.rolled(mark)?;
                    return Err(error);
                }
                if self.state.frames.iter().all(|held| held.mark.is_none()) {
                    self.env.store.run().release(mark.0).map_err(authored)?;
                }
            }
        }
        // docs/spec/mutations/nested.yaml, Rollback
        if let Some(function) = self.env.registry.get(&frame.name) {
            let declared = self.env.registry.declared(function).map_err(authored)?;
            if declared.returns.is_some() {
                let result = Value::decode(result).map_err(|_| super::unread())?;
                self.validated(
                    declared.returns.as_ref(),
                    &result,
                    value::Mismatch::returned,
                )?;
            }
        }
        if frame.paged == Some(true) {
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
        let Some(frame) = self.state.frames.pop() else {
            return Ok(Value::Null);
        };
        if let Some(limits) = frame.limits {
            self.state.meter.restore(limits);
        }
        self.state.meter.returned(&frame.name);
        self.leave(frame.stale);
        if let Some(mark) = frame.mark {
            self.rolled(mark)?;
        }
        Ok(Value::Null)
    }

    /// docs/spec/mutations/nested.yaml, Rollback
    fn rolled(
        &mut self,
        (store, meter, effects, staged): (u32, Mark, EffectsMark, Staged),
    ) -> Result<(), Fault> {
        self.env.store.run().rewind(store).map_err(authored)?;
        if self.state.frames.iter().all(|held| held.mark.is_none()) {
            self.env.store.run().release(store).map_err(authored)?;
        }
        self.state.meter.rewind(meter);
        self.state.effects.rewind(effects);
        self.forget(staged);
        Ok(())
    }
}
