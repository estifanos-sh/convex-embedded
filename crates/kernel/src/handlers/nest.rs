//! docs/spec/runtime/dispatch.yaml, Nested; docs/spec/mutations/nested.yaml, Staged

use runtime::Kind;
use rustc_hash::FxHashMap;
use storage::StorageError;
use storage::push;
use value::{Object, Value};

use super::finish::unread;
use super::meter::{COUNT, METRICS, Meter, Metric, carried, filed};
use super::registry::{Placement, canonical, component, scope_of};
use super::revision::RESTORE;
use super::session::{Fault, Session, authored, count, fault, invalid, text, unsupported};
use super::state::{Access, Call, Entry, Frame, Mode, Savepoint};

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
fn budget(argument: &Value) -> Result<Vec<(Metric, u64)>, Fault> {
    let Some(budget) = argument.get("transactionLimits") else {
        return Ok(Vec::new());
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
        .collect()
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
        // docs/spec/mutations/nested.yaml, Staged
        let rules = self.state.rules;
        if placement != rules.calls {
            return Err(fault("EMBEDDED_INVALID_ARGUMENT", &(rules.foreign)(name)));
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn nest(&mut self, argument: &Value) -> Result<Value, Fault> {
        let snapshot = argument.get("useStaleSnapshot").and_then(Value::as_bool) == Some(true);
        // docs/spec/mutations/nested.yaml, Framed
        let (kind, call) = match text(argument, "kind") {
            Some("mutation") => {
                self.state.meter.attempted();
                (Kind::Mutation, self.counted(argument))
            }
            _ => (Kind::Query, None),
        };
        // docs/spec/mutations/nested.yaml, Depth
        if self.state.frames.nested.len() + 1 >= self.state.meter.bounds().depth {
            return Err(deep());
        }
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
        let (limits, outer) = self.metered(
            &name,
            kind == Kind::Mutation,
            function.context,
            turned,
            &budget,
            stale.then_some(function.load),
        )?;
        let access = if stale {
            Access::Reader
        } else {
            self.state.frames.top().access
        };
        let mut frame = Frame {
            name: name.clone(),
            scope: scope_of(&name),
            mode: Mode::Query {
                paged: false,
                outer,
            },
            access,
            limits,
        };
        let before = self.state.log.mark();
        let call = call.map(|call| (call, arguments));
        if let Err(error) = self.entered(&mut frame, kind, call, &mut args) {
            // docs/spec/runtime/dispatch.yaml, Nested
            self.state.log.rewind(before);
            self.close(&mut frame);
            return Err(error);
        }
        self.state.frames.nested.push(frame);
        let mut out = Object::new();
        if name == RESTORE {
            out.insert("restore", Value::Boolean(true));
        }
        out.insert("name", Value::String(name));
        out.insert("args", args);
        Ok(Value::Object(out))
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Revised
    fn entered(
        &mut self,
        frame: &mut Frame,
        kind: Kind,
        call: Option<(push::Call, usize)>,
        args: &mut Value,
    ) -> Result<(), Fault> {
        self.revision_args(&frame.name, args)?;
        let (Kind::Mutation, Call::Mutation(_)) = (kind, &self.state.call) else {
            return Ok(());
        };
        let undo = Savepoint {
            writes: self.env.store.writes().run().mark().map_err(authored)?,
            meter: self.state.meter.mark(),
            log: self.state.log.mark(),
        };
        frame.mode = Mode::Mutation {
            entry: Entry::Nested { undo, call },
            calls: FxHashMap::default(),
        };
        Ok(())
    }

    /// docs/spec/sync/auth/partitions.yaml, Principal
    fn session(&mut self, argument: &Value) -> Result<Value, Fault> {
        let empty = Value::Object(Object::new());
        let args = argument.get("args").unwrap_or(&empty);
        // docs/spec/runtime/dispatch.yaml, Foreseen
        self.metered(SESSION_NAME, false, 0, false, &[], None)?;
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
        let caller = &self.state.frames.top().name;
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
        budget: &[(Metric, u64)],
        stale: Option<usize>,
    ) -> Result<([u64; COUNT], Option<Box<Meter>>), Fault> {
        let Some(load) = stale else {
            let meter = &mut self.state.meter;
            let limits = meter.called(name, mutation, context, turned, budget);
            return Ok((limits.map_err(authored)?, None));
        };
        let mut narrowed = Box::new(self.state.meter.stale());
        let limits = narrowed
            .called(name, mutation, context, turned, budget)
            .map_err(authored)?;
        narrowed.apart(name, load).map_err(authored)?;
        std::mem::swap(&mut self.state.meter, &mut narrowed);
        Ok((limits, Some(narrowed)))
    }

    /// docs/spec/mutations/nested.yaml, Framed
    fn counted(&mut self, argument: &Value) -> Option<push::Call> {
        let function = canonical(text(argument, "name")?).to_owned();
        let Mode::Mutation { calls, .. } = &mut self.state.frames.top_mut().mode else {
            return None;
        };
        let index = calls.entry(function.clone()).or_default();
        let call = push::Call {
            function,
            index: *index,
        };
        *index = index.saturating_add(1);
        Some(call)
    }

    /// docs/spec/runtime/limits/transactions.yaml, Carried
    fn carried(
        &mut self,
        name: &str,
        call: Option<&(push::Call, usize)>,
        undo: &Savepoint,
    ) -> Result<(), Fault> {
        let (Some((_, arguments)), Some(_)) = (call, self.state.replay()) else {
            return Ok(());
        };
        let depth = 1 + self
            .state
            .frames
            .nested
            .iter()
            .filter(|held| {
                matches!(
                    held.mode,
                    Mode::Mutation {
                        entry: Entry::Nested { call: Some(_), .. },
                        ..
                    }
                )
            })
            .count();
        let checkpoints = self.state.log.checkpoints.get(undo.log.checkpoints..);
        let files = self.state.log.stored.get(undo.log.stored..);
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
        self.state.exceed(&refusal);
        Err(authored(StorageError::Exceeded(refusal)))
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn close(&mut self, frame: &mut Frame) {
        self.state.meter.close(&frame.name, frame.limits);
        if let Mode::Query { outer, .. } = &mut frame.mode
            && let Some(outer) = outer.take()
        {
            self.state.meter = *outer;
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Nested
    fn left(&mut self) -> Option<Frame> {
        let mut frame = self.state.frames.nested.pop()?;
        self.close(&mut frame);
        Some(frame)
    }

    #[inline(never)]
    pub(super) fn unnest(&mut self, result: &[u8]) -> Result<(), Fault> {
        let Some(frame) = self.left() else {
            return Ok(());
        };
        let bounds = (self.state.meter.bounds().returned)(&frame.name, result);
        match &frame.mode {
            Mode::Mutation {
                entry: Entry::Nested { undo, call },
                ..
            } => {
                let answered = bounds
                    .and_then(|()| self.state.meter.answered(&frame.name).map_err(authored))
                    .and_then(|()| self.carried(&frame.name, call.as_ref(), undo));
                if let Err(error) = answered {
                    // docs/spec/runtime/limits/transactions.yaml, Predicted
                    self.state.foretold(&error);
                    self.rolled(undo)?;
                    return Err(error);
                }
                self.release(undo.writes)?;
            }
            Mode::Mutation {
                entry: Entry::Root, ..
            }
            | Mode::Query { .. }
            | Mode::Action => bounds?,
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
            self.state.paginate()?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn rewind(&mut self) -> Result<Value, Fault> {
        if let Some(Frame {
            mode:
                Mode::Mutation {
                    entry: Entry::Nested { undo, .. },
                    ..
                },
            ..
        }) = self.left()
        {
            self.rolled(&undo)?;
        }
        Ok(Value::Null)
    }

    /// docs/spec/mutations/nested.yaml, Rollback
    fn rolled(&mut self, undo: &Savepoint) -> Result<(), Fault> {
        self.env
            .store
            .writes()
            .run()
            .rewind(undo.writes)
            .map_err(authored)?;
        self.release(undo.writes)?;
        self.state.meter.rewind(undo.meter);
        self.state.log.rewind(undo.log);
        Ok(())
    }

    /// docs/spec/mutations/nested.yaml, Rollback
    fn release(&self, writes: u32) -> Result<(), Fault> {
        let held = self.state.frames.nested.iter().any(|held| {
            matches!(
                held.mode,
                Mode::Mutation {
                    entry: Entry::Nested { .. },
                    ..
                }
            )
        });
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
