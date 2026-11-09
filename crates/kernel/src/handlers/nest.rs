//! A function called from another inside one run: a query or mutation a handler runs through
//! `ctx.runQuery` and `ctx.runMutation` runs here, in the caller's transaction, between the
//! port's `nest` and `unnest`, which check its arguments and its result as the core checks a
//! run's; a mutation that throws rolls back what it wrote, and with it the record edits, effects
//! and revision checkpoints it staged, so a replicated caller's record holds exactly what its
//! nested calls left, as the deployment's replay joins them
//! (docs/spec/mutations/nested.yaml, Staged).

use runtime::Kind;
use value::{Object, Value};

use super::meter::{Mark, Meter, COUNT, METRICS};
use super::registry::{canonical, component, scope_of, Placement};
use super::revision::{CREATE, RESTORE, RETAIN};
use super::session::{fault, invalid, text, typed, unsupported, Fault, Session};
use super::state::{EffectsMark, Frame};

/// The component function that pages a row's revisions.
const LIST: &str = "_component/embedded/rev:list";

fn describe(kind: Kind) -> &'static str {
    match kind {
        Kind::Query => "query",
        Kind::Mutation => "mutation",
        Kind::Action => "action",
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

    pub(super) fn nest(&mut self, argument: &Value) -> Result<Value, Fault> {
        let name = if let Some(named) = text(argument, "name") {
            canonical(named).to_owned()
        } else if let Some(name) = text(argument, "reference").and_then(component) {
            name
        } else {
            return Err(unsupported(
                "Unsupported component function reference: a nested call names a function by its path or the embedded component's.",
            ));
        };
        let kind = match text(argument, "kind") {
            Some("mutation") => Kind::Mutation,
            _ => Kind::Query,
        };
        let Some(function) = self.env.registry.get(&name) else {
            return Err(super::missing(&name));
        };
        self.admit(&name, function.kind, function.placement, kind)?;
        let stale = argument.get("useStaleSnapshot").and_then(Value::as_bool) == Some(true);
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
        if let Some(validator) = &self.env.registry.declared(function).map_err(typed)?.args {
            if let Some(refusal) = validator.refusal(&args, "args", &|table| {
                self.env.store.id().hosted().number(table).ok().flatten()
            }) {
                return Err(fault("EMBEDDED_INVALID_ARGUMENT", &refusal));
            }
        }
        self.metered(&name, kind == Kind::Mutation, &args)?;
        let checkpoints = self.checkpoints();
        self.revision_args(&name, &mut args)?;
        let limits = match self.budget(argument) {
            Ok(limits) => limits,
            Err(error) => {
                self.forget(checkpoints);
                return Err(error);
            }
        };
        let mark = if kind == Kind::Mutation {
            let mark = match self.env.store.run().mark() {
                Ok(mark) => mark,
                Err(error) => {
                    if let Some(limits) = limits {
                        self.state.meter.restore(limits);
                    }
                    self.forget(checkpoints);
                    return Err(typed(error));
                }
            };
            Some((
                mark,
                self.state.meter.mark(),
                self.state.effects.mark(),
                self.checkpoints(),
            ))
        } else {
            None
        };
        let placement = function.placement;
        let stale = if stale {
            let narrowed = self.state.meter.stale();
            let meter = std::mem::replace(&mut self.state.meter, narrowed);
            let mutation = std::mem::replace(&mut self.state.mutation, false);
            Some((mutation, meter))
        } else {
            None
        };
        self.state.frames.push(Frame {
            scope: scope_of(&name),
            name: name.clone(),
            placement,
            mark,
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
        self.state.meter.addressed(table, row).map_err(typed)?;
        let lineage = match value::RowId::decode(row) {
            Some(id) => self.env.store.id().lineage(table, id).map_err(typed)?,
            None => row.to_owned(),
        };
        let mut place = place.clone();
        place.insert("lineage", Value::String(lineage));
        fields.insert("where", Value::Object(place));
        Ok(())
    }

    fn metered(&mut self, name: &str, mutation: bool, args: &Value) -> Result<(), Fault> {
        self.counted()?;
        let nested = self.state.frames.len() > 1;
        let restoring = self.state.top().is_some_and(|frame| frame.name == RESTORE);
        let takes = match name {
            CREATE => 1,
            RETAIN => usize::from(!restoring),
            RESTORE => 2,
            _ => 0,
        };
        self.state
            .meter
            .called(name, mutation, nested, 2 + args.size(), takes)
            .map_err(typed)
    }

    fn counted(&mut self) -> Result<(), Fault> {
        let state = &mut *self.state;
        let Some(replay) = &state.replay else {
            return Ok(());
        };
        state.meter.checkpoints(&replay.checkpoints).map_err(typed)
    }

    fn checkpoints(&self) -> usize {
        self.state
            .replay
            .as_ref()
            .map_or(0, |replay| replay.checkpoints.len())
    }

    /// Drops the checkpoints a call named after `kept`, when the call failed before it began.
    fn forget(&mut self, kept: usize) {
        if let Some(replay) = &mut self.state.replay {
            replay.checkpoints.truncate(kept);
        }
    }

    /// The limits in force before the call's `transactionLimits` narrowed them, when it names any.
    fn budget(&mut self, argument: &Value) -> Result<Option<[u64; COUNT]>, Fault> {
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
        Ok(Some(self.state.meter.within(&named)))
    }

    /// Hands back what a call on a stale snapshot set aside.
    fn leave(&mut self, stale: Option<(bool, Meter)>) {
        if let Some((mutation, meter)) = stale {
            self.state.mutation = mutation;
            self.state.meter = meter;
        }
    }

    pub(super) fn unnest(&mut self, argument: &Value) -> Result<Value, Fault> {
        let result = argument.get("result").cloned().unwrap_or(Value::Null);
        let Some(frame) = self.state.frames.pop() else {
            return Ok(result);
        };
        if let Some(limits) = frame.limits {
            self.state.meter.restore(limits);
        }
        self.leave(frame.stale);
        self.state.meter.returned(&frame.name);
        if let Some(mark) = frame.mark {
            let answered = self
                .counted()
                .and_then(|()| self.state.meter.answered(&frame.name).map_err(typed));
            if let Err(error) = answered {
                self.rolled(mark)?;
                return Err(error);
            }
            if self.state.frames.iter().all(|held| held.mark.is_none()) {
                self.env.store.run().release(mark.0).map_err(typed)?;
            }
        }
        if let Some(function) = self.env.registry.get(&frame.name) {
            if let Some(validator) = &self.env.registry.declared(function).map_err(typed)?.returns {
                if let Some(refusal) = validator.refusal(&result, "return value", &|table| {
                    self.env.store.id().hosted().number(table).ok().flatten()
                }) {
                    return Err(fault("EMBEDDED_INVALID_ARGUMENT", &refusal));
                }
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
        Ok(result)
    }

    pub(super) fn rewind(&mut self) -> Result<Value, Fault> {
        let Some(frame) = self.state.frames.pop() else {
            return Ok(Value::Null);
        };
        if let Some(limits) = frame.limits {
            self.state.meter.restore(limits);
        }
        self.leave(frame.stale);
        self.state.meter.returned(&frame.name);
        if let Some(mark) = frame.mark {
            self.rolled(mark)?;
        }
        Ok(Value::Null)
    }

    /// docs/spec/mutations/nested.yaml, Rollback
    fn rolled(
        &mut self,
        (store, meter, effects, checkpoints): (u32, Mark, EffectsMark, usize),
    ) -> Result<(), Fault> {
        self.env.store.run().rewind(store).map_err(typed)?;
        self.state.meter.rewind(meter);
        self.state.effects.rewind(effects);
        if let Some(replay) = &mut self.state.replay {
            replay.checkpoints.truncate(checkpoints);
        }
        Ok(())
    }
}
