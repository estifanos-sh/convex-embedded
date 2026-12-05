//! A function called from another inside one run: a query or mutation a handler runs through
//! `ctx.runQuery` and `ctx.runMutation` runs here, in the caller's transaction, between the
//! port's `nest` and `unnest`, which check its arguments and its result as the core checks a
//! run's; a mutation that throws rolls back what it wrote, and with it the record edits, effects
//! and revision checkpoints it staged, so a replicated caller's record holds exactly what its
//! nested calls left, as the deployment's replay joins them
//! (docs/spec/mutations/nested.yaml, Staged).

use runtime::Kind;
use storage::StorageError;
use storage::push::Call;
use value::{Object, Value};

use super::meter::{COUNT, METRICS, Mark, Meter, Metric, carried, filed};
use super::registry::{Placement, canonical, component, scope_of};
use super::revision::RESTORE;
use super::session::{Fault, Session, fault, invalid, text, typed, unsupported};
use super::state::{EffectsMark, Frame, Staged};

/// The component function that pages a row's revisions.
const LIST: &str = "_component/embedded/rev:list";

/// Convex Auth 2.0's `getSession` at the core component's one mount, `auth`, as `getAuthUserId`
/// names it (`@convex-dev/auth` `server/userId.ts`, `lib/coreComponent.ts`), and the name the
/// meter counts its call under, a component query's.
const SESSION: &str = "_reference/childComponent/auth/public/getSession";
const SESSION_NAME: &str = "_component/auth/public:getSession";

/// convex-backend `common/src/knobs.rs`, `MAX_REACTOR_CALL_DEPTH`: the depth from which a function
/// calls no other, the deployment's run of a replicated function being one call deep
/// (docs/spec/mutations/nested.yaml, Depth).
const DEPTH: usize = 8;

/// convex-backend `isolate/src/environment/udf/async_syscall.rs`: a call past `DEPTH`.
#[cold]
#[optimize(size)]
#[inline(never)]
fn deep() -> Fault {
    typed(StorageError::Exceeded(
        "Cross component call depth limit exceeded. Do you have an infinite loop in your app?"
            .to_owned(),
    ))
}

fn describe(kind: Kind) -> &'static str {
    match kind {
        Kind::Query => "query",
        Kind::Mutation => "mutation",
        Kind::Action => "action",
    }
}

/// The registered name of the function a nested call names, by its path or the embedded
/// component's reference.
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
    /// Whether the running function may call `name`, a function of `kind` and `placement`, as
    /// `wanted`.
    fn admit(
        &self,
        name: &str,
        kind: Kind,
        placement: Placement,
        wanted: Kind,
    ) -> Result<(), Fault> {
        if kind != wanted {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &if placement == Placement::Local {
                    format!(
                        "{name} is a local {} and cannot be wanted as a {}.",
                        describe(kind),
                        describe(wanted)
                    )
                } else {
                    format!("{name} is not a {}", describe(wanted))
                },
            ));
        }
        let Some(caller) = self.state.top().map(|frame| frame.placement) else {
            return Ok(());
        };
        if caller != placement {
            let word = |placement| {
                if placement == Placement::Local {
                    "local"
                } else {
                    "replicated"
                }
            };
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "Embedded {} functions cannot call {} function {name}.",
                    word(caller),
                    word(placement),
                ),
            ));
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn nest(&mut self, argument: &Value) -> Result<Value, Fault> {
        let stale = argument.get("useStaleSnapshot").and_then(Value::as_bool) == Some(true);
        if text(argument, "name").is_some()
            && (text(argument, "kind") == Some("mutation") || !stale)
        {
            self.state.meter.joined().map_err(typed)?;
        }
        let call = self.count(argument)?;
        if text(argument, "reference") == Some(SESSION) {
            return self.session(argument);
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
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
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
        }
        if let Some(validator) = &self.env.registry.declared(function).map_err(typed)?.args
            && let Some(refusal) = validator.refusal(&args, "args", &|table| {
                self.env.store.id().hosted().number(table).ok().flatten()
            })
        {
            return Err(fault("EMBEDDED_INVALID_ARGUMENT", &refusal));
        }
        // docs/spec/runtime/meta.yaml, Uncharged: a stale query starts on its own meter, so its
        // start, its frame and its narrowed limits are that meter's, never its caller's.
        let stale = stale.then(|| self.enter());
        let (arguments, limits) = match Self::budget(argument).and_then(|budget| {
            self.metered(
                &name,
                kind == Kind::Mutation,
                function.context,
                &args,
                budget.as_deref(),
            )
        }) {
            Ok(metered) => metered,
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
                    return Err(typed(error));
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

    /// docs/spec/sync/auth/partitions.yaml, Principal: the run's own session is answered from the
    /// user its partition holds, which every session keyed into that partition belongs to; the
    /// device knows no other session, so it answers none.
    fn session(&mut self, argument: &Value) -> Result<Value, Fault> {
        let empty = Value::Object(Object::new());
        let args = argument.get("args").unwrap_or(&empty);
        // Convex Auth's modules keep no context (`experimental_reuseContext`), so a call's loads
        // read in the transaction itself, where a later call's dedupe with them.
        self.metered(SESSION_NAME, false, 0, args, None)?;
        let asked = args.get("sessionId").and_then(Value::as_str);
        let own = self
            .state
            .identity
            .as_ref()
            .and_then(|identity| identity.get("subject"))
            .and_then(Value::as_str);
        let user = self.env.store.identity().user().map_err(typed)?;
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

    /// A page of a row's revisions binds its cursors to the row as every replica names it, since a
    /// device's cursor is carried to the deployment's run of the same page: the call carries the
    /// row's lineage id.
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
            Some(id) => self.env.store.id().lineage(table, id).map_err(typed)?,
            None => row.to_owned(),
        };
        let kept = self.env.store.named(table).map_err(typed)?;
        self.state
            .meter
            .addressed(row, kept, lineage != row, false, &[])
            .map_err(typed)?;
        let mut place = place.clone();
        place.insert("lineage", Value::String(lineage));
        fields.insert("where", Value::Object(place));
        Ok(())
    }

    /// The bytes of a call's `args`, which the meter counts, and the limits in force before its
    /// `budget` narrowed them, when it names one.
    fn metered(
        &mut self,
        name: &str,
        mutation: bool,
        context: usize,
        args: &Value,
        budget: Option<&[(Metric, u64)]>,
    ) -> Result<(usize, Option<[u64; COUNT]>), Fault> {
        let arguments = 2 + args.size();
        let limits = self
            .state
            .meter
            .called(name, mutation, arguments, context, budget)
            .map_err(typed)?;
        Ok((arguments, limits))
    }

    /// docs/spec/mutations/nested.yaml, Framed: a call of an application mutation, counted before
    /// anything refuses it, as the n-th call its caller made of that function, and any mutation's
    /// attempt metered; then a call past Convex's depth is refused
    /// (docs/spec/mutations/nested.yaml, Depth).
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
        self.state.replay.as_ref().map_or(
            Staged {
                checkpoints: 0,
                files: 0,
            },
            |replay| Staged {
                checkpoints: replay.checkpoints.len(),
                files: replay.files.len(),
            },
        )
    }

    /// A call refused after its start: the frame its start pushed, and what it staged.
    fn unstart(&mut self, name: &str, kept: Staged) {
        self.state.meter.unstarted(name);
        self.forget(kept);
    }

    /// Drops the checkpoints and files a call named after `kept`, when the call failed before it
    /// began.
    fn forget(&mut self, kept: Staged) {
        if let Some(replay) = &mut self.state.replay {
            replay.checkpoints.truncate(kept.checkpoints);
            replay.files.truncate(kept.files);
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Carried: what the deployment's run carries into
    /// `call`, a call of `name` that returned: its arguments and what it and its own calls made
    /// since `staged`, which past Convex's bound fails the run whole.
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
        Err(typed(StorageError::Exceeded(refusal)))
    }

    /// What the call's `transactionLimits` let each metric it names grow by, when it names any.
    fn budget(argument: &Value) -> Result<Option<Vec<(Metric, u64)>>, Fault> {
        let Some(budget) = argument.get("transactionLimits") else {
            return Ok(None);
        };
        if !matches!(budget, Value::Object(_)) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "transactionLimits must be an object",
            ));
        }
        let mut named = Vec::new();
        for metric in METRICS {
            match budget.get(metric.name()) {
                None => {}
                Some(Value::Float64(amount)) if amount.fract() == 0.0 && *amount >= 0.0 => {
                    named.push((metric, *amount as u64));
                }
                Some(_) => {
                    return Err(fault(
                        "EMBEDDED_INVALID_ARGUMENT",
                        &format!(
                            "transactionLimits.{} must be a non-negative integer",
                            metric.name()
                        ),
                    ));
                }
            }
        }
        Ok(Some(named))
    }

    /// Undoes a call refused before its frame: the limits its `transactionLimits` narrowed, and the
    /// meter a call on a stale snapshot set aside.
    fn unbudget(&mut self, limits: Option<[u64; COUNT]>, stale: Option<(bool, Meter)>) {
        if let Some(limits) = limits {
            self.state.meter.restore(limits);
        }
        self.leave(stale);
    }

    /// Sets the caller's meter aside for a call on a stale snapshot's own.
    fn enter(&mut self) -> (bool, Meter) {
        let narrowed = self.state.meter.stale();
        let meter = std::mem::replace(&mut self.state.meter, narrowed);
        let mutation = std::mem::replace(&mut self.state.mutation, false);
        (mutation, meter)
    }

    /// Hands back what a call on a stale snapshot set aside.
    fn leave(&mut self, stale: Option<(bool, Meter)>) {
        if let Some((mutation, meter)) = stale {
            self.state.mutation = mutation;
            self.state.meter = meter;
        }
    }

    #[inline(never)]
    pub(super) fn unnest(&mut self, argument: &Value) -> Result<Value, Fault> {
        let result = argument.get("result").cloned().unwrap_or(Value::Null);
        let Some(frame) = self.state.frames.pop() else {
            return Ok(result);
        };
        if let Some(limits) = frame.limits {
            self.state.meter.restore(limits);
        }
        self.state.meter.returned(&frame.name);
        self.leave(frame.stale);
        if let Some(mark) = frame.mark {
            let answered = self
                .state
                .meter
                .answered(&frame.name)
                .map_err(typed)
                .and_then(|()| self.carried(&frame.name, frame.call.as_ref(), mark.3));
            if let Err(error) = answered {
                self.rolled(mark)?;
                return Err(error);
            }
            if self.state.frames.iter().all(|held| held.mark.is_none()) {
                self.env.store.run().release(mark.0).map_err(typed)?;
            }
        }
        if let Some(function) = self.env.registry.get(&frame.name)
            && let Some(validator) = &self.env.registry.declared(function).map_err(typed)?.returns
            && let Some(refusal) = validator.refusal(&result, "return value", &|table| {
                self.env.store.id().hosted().number(table).ok().flatten()
            })
        {
            return Err(fault("EMBEDDED_INVALID_ARGUMENT", &refusal));
        }
        if frame.paged == Some(true) {
            if self.state.spent() {
                return Err(invalid(
                    "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.",
                ));
            }
            self.state.spend();
        }
        Ok(result)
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
        self.env.store.run().rewind(store).map_err(typed)?;
        if self.state.frames.iter().all(|held| held.mark.is_none()) {
            self.env.store.run().release(store).map_err(typed)?;
        }
        self.state.meter.rewind(meter).map_err(typed)?;
        self.state.effects.rewind(effects);
        self.forget(staged);
        Ok(())
    }
}
