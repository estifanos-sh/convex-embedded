//! docs/spec/runtime/kernel.yaml, Validated, Recorded

use binding::{Failure, WatchChange, WatchedDoc};
use rustc_hash::FxHashMap;
use storage::surface::{Changed as _, ChangedRow as _, System};
use storage::{
    JobCompletion, MutationStatus, RunEffects, RunFinish, RunPushed, RunRoom, RunWrite,
    SealedImage, StorageError,
};
use value::{Digest, Large, Limits, Object, Value};

use super::effect::{After, Commit, Done, Ran, Wrote};
use super::meter::{Bounds, Meter};
use super::registry::path;
use super::session::{Fault, authored, fault};
use super::state::{Call, Decision, Ended, Log, Mutation, State};
use super::tracker::Tracker;
use super::{Context, Handlers, Reads, Unready};
use crate::sealer::{Kept, Unsealed};

/// docs/spec/runtime/kernel.yaml, Recorded
struct Closed {
    name: String,
    meter: Meter,
    tracker: Tracker,
    log: Log,
}

impl Ran {
    fn threw(failure: Fault, members: bool) -> Self {
        Self {
            after: After::Ended {
                members,
                unvouched: false,
            },
            ..Self::ended(Done::Threw(failure))
        }
    }

    fn unsealed(unsealed: Unsealed, members: bool) -> Self {
        Self {
            unready: unsealed.unready,
            ..Self::threw(unsealed.failure, members)
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
struct Ready {
    bytes: Vec<u8>,
    value: Value,
    pushed: Option<String>,
    effects: RunEffects,
    removed: Vec<(String, Value)>,
    moved: Vec<(String, String, Value)>,
}

/// docs/spec/fields/sealed.yaml, Call
type Argued = FxHashMap<u32, (Value, (String, String))>;

/// docs/spec/fields/sealed.yaml, Call, Image
type Written<'a> = (
    &'a String,
    &'a String,
    &'a String,
    Value,
    u32,
    Option<(String, String)>,
);

/// docs/spec/fields/sealed.yaml, Image
enum Laid {
    Plain(Value),
    Sealed {
        envelope: Vec<u8>,
        reads: Vec<Digest>,
    },
}

/// docs/spec/runtime/kernel.yaml, Recorded
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn exceeded(message: &str) -> Fault {
    authored(StorageError::Exceeded(message.to_owned()))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unread() -> Fault {
    fault(
        "EMBEDDED_INVARIANT",
        "the handler returned bytes that are not a value",
    )
}

/// docs/spec/runtime/kernel.yaml, Bounded
pub(super) fn bounded(name: &str, returned: &[u8]) -> Result<(), Fault> {
    if let Some(crossed) = Value::crossed(returned).map_err(|_| unread())? {
        return Err(unbounded(name, &format!("invalid: {crossed}")));
    }
    let size = Value::measure(returned).map_err(|_| unread())?;
    if size > Limits::FUNCTION_RESULT_BYTES {
        return Err(unbounded(
            name,
            &format!(
                "is too large (actual: {}, limit: {})",
                Large::format(size),
                Large::format(Limits::FUNCTION_RESULT_BYTES)
            ),
        ));
    }
    Ok(())
}

/// docs/spec/runtime/kernel.yaml, Bounded
#[cold]
#[optimize(size)]
#[inline(never)]
fn unbounded(name: &str, crossed: &str) -> Fault {
    exceeded(&unbounded_text(name, crossed))
}

/// docs/spec/runtime/kernel.yaml, Bounded
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unbounded_text(name: &str, crossed: &str) -> String {
    format!("Function {} return value {crossed}", path(name).concat())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn stored(error: StorageError) -> Unsealed {
    Unsealed::from(*authored(error))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn misplaced(message: &str) -> Unsealed {
    crate::sealer::refused("EMBEDDED_INVALID_ARGUMENT", message).into()
}

fn reads_of(tracker: Tracker, meter: &mut Meter, unreached: bool) -> Reads {
    let waiting = tracker.waiting;
    let (unreturned, unmatched) = (tracker.unreturned, tracker.unmatched);
    let unfiled = tracker.unfiled;
    let (set, misses) = tracker.wire();
    let (walked, proved) = meter.walked();
    Reads {
        set,
        walked,
        proved,
        waiting,
        unreached,
        unreturned,
        unmatched,
        unfiled,
        misses,
    }
}

#[expect(
    clippy::result_large_err,
    reason = "docs/spec/runtime/kernel.yaml, Recorded"
)]
impl Handlers {
    /// docs/spec/runtime/kernel.yaml, Recorded
    pub(super) fn finish(&mut self, cx: &mut Context<'_>, state: State, met: u64) -> Ran {
        let State {
            call,
            frames,
            meter,
            reads,
            kept,
            needs,
            ended,
            job,
            log,
            ..
        } = state;
        let ending = Closed {
            name: frames.into_iter().next().map_or_default(|root| root.name),
            meter,
            tracker: reads.tracker,
            log,
        };
        let ended = ended.unwrap_or_else(|| {
            Err(Done::Failed(fault(
                "EMBEDDED_INVARIANT",
                "the handler ended without an outcome",
            )))
        });
        match call {
            Call::Mutation(mutation) => {
                self.finish_mutation(cx, ending, *mutation, (kept, needs, ended, job))
            }
            Call::Query(_) | Call::Action => self.finish_query(cx.store, ending, ended, met),
        }
    }

    #[inline(never)]
    fn finish_query(
        &mut self,
        store: &storage::Step<'_>,
        mut ending: Closed,
        ended: Ended,
        met: u64,
    ) -> Ran {
        let unreached = store.held().met() != met && ended.is_ok();
        #[cfg(feature = "counters")]
        let wired = storage::Phase::enter("query reads");
        let reads = Box::new(reads_of(ending.tracker, &mut ending.meter, unreached));
        #[cfg(feature = "counters")]
        drop(wired);
        #[cfg(feature = "counters")]
        let _result = storage::Phase::enter("result check");
        let (done, value) = self.returned(store, &ending.name, ended, ending.meter.bounds());
        Ran {
            done,
            unready: None,
            opened: false,
            after: After::Query { reads, value },
        }
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    pub(super) fn returned(
        &self,
        store: &storage::Step<'_>,
        name: &str,
        ended: Ended,
        bounds: &Bounds,
    ) -> (Done, Option<Value>) {
        match self.checked(store, name, ended, false, bounds) {
            Ok((bytes, value)) => (Done::Returned(bytes), value),
            Err(done) => (done, None),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    fn checked(
        &self,
        store: &storage::Step<'_>,
        name: &str,
        ended: Ended,
        allow_pending: bool,
        bounds: &Bounds,
    ) -> Result<(Vec<u8>, Option<Value>), Done> {
        let bytes = ended?;
        let invariant = || Done::Failed(unread());
        (bounds.returned)(name, &bytes).map_err(Done::Failed)?;
        // docs/spec/mutations/commit/timestamps.yaml, Refused
        if !allow_pending && Value::pending(&bytes).map_err(|_| invariant())? {
            return Err(Done::Failed(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "function return value contains a pending commit timestamp",
            )));
        }
        let Some(function) = self.registry.get(name) else {
            return Ok((bytes, None));
        };
        let declared = self.registry.declared(function).map_err(|_| invariant())?;
        let Some(validator) = &declared.returns else {
            return Ok((bytes, None));
        };
        let value = Value::decode(&bytes).map_err(|_| invariant())?;
        match store
            .ids()
            .refusal(validator, &value)
            .map_err(|error| Done::Failed(authored(error)))?
        {
            Some(refusal) => Err(Done::Failed(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &refusal.returned(),
            ))),
            None => Ok((bytes, Some(value))),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Recorded
    #[expect(
        clippy::unused_result_ok,
        reason = "docs/spec/runtime/kernel.yaml, Recorded"
    )]
    #[inline(never)]
    fn finish_mutation(
        &mut self,
        cx: &mut Context<'_>,
        mut ending: Closed,
        mutation: Mutation,
        (kept, needs, ended, job): (Kept, Option<Unready>, Ended, Option<String>),
    ) -> Ran {
        let opened = kept.exposed;
        let recorded = mutation.sent.call.is_some();
        let ready = self.ready(cx, &mut ending, mutation, (kept, needs, ended, job));
        let mut ran = match ready {
            Ok(ready) => Self::commit(cx, ready, recorded),
            Err(stopped) => {
                cx.store.writes().run().finish(RunFinish::Threw).ok();
                stopped
            }
        };
        ran.opened = opened;
        ran
    }

    /// docs/spec/runtime/kernel.yaml, Recorded
    fn ready(
        &self,
        cx: &mut Context<'_>,
        ending: &mut Closed,
        mutation: Mutation,
        (kept, needs, ended, job): (Kept, Option<Unready>, Ended, Option<String>),
    ) -> Result<Ready, Ran> {
        let bytes = Self::gated(cx, ending, &mutation, needs, ended)?;
        let bounds = ending.meter.bounds();
        let checked = self.checked(cx.store, &ending.name, Ok(bytes), true, bounds);
        let (bytes, value) = checked.map_err(Ran::ended)?;
        let value = value.unwrap_or_else(|| Value::decode(&bytes).unwrap_or(Value::Null));
        Self::staged(cx, ending, kept, mutation, (bytes, value, job))
    }

    /// docs/spec/mutations/online.yaml, Woken
    fn dormant(cx: &Context<'_>, tracker: &Tracker) -> Result<Option<Unready>, StorageError> {
        let Some(live) = cx.live else {
            return Ok(None);
        };
        let rows = tracker.seen();
        if rows.is_empty() {
            return Ok(None);
        }
        let docs = super::ids::docs(rows.iter().copied(), &|table, id| {
            cx.store.ids().within(table, id)
        })?;
        let dormant = cx
            .store
            .pages()
            .dormant(&docs, &|query| live.covers(query))?;
        Ok((!dormant.listed.is_empty()).then(|| Unready::Dormant {
            rows: rows
                .iter()
                .map(|&(table, id)| (table.to_owned(), id.to_owned()))
                .collect(),
            pages: dormant
                .pages
                .into_iter()
                .map(|(query, request)| (query, std::sync::Arc::new(request)))
                .collect(),
        }))
    }

    /// docs/spec/mutations/online.yaml, Woken; docs/spec/fields/disclosure.yaml, Withheld
    fn gated(
        cx: &Context<'_>,
        ending: &Closed,
        mutation: &Mutation,
        needs: Option<Unready>,
        ended: Ended,
    ) -> Result<Vec<u8>, Ran> {
        if let (Some(_), Decision::Local, Ok(_) | Err(Done::Threw(_))) =
            (&mutation.replay, &mutation.standing, &ended)
            && let Some(dormant) =
                Self::dormant(cx, &ending.tracker).map_err(|error| Ran::failed(authored(error)))?
        {
            return Err(Ran {
                unready: Some(dormant),
                ..Ran::failed(authored(StorageError::Unheld(
                    "a row this call read waits on a page".to_owned(),
                )))
            });
        }
        let members = mutation.members;
        match (&mutation.standing, ended) {
            (_, Err(stopped @ Done::Failed(_))) => Err(Ran::ended(stopped)),
            (Decision::Forwarded, _) => Err(Ran::threw(
                authored(StorageError::Unheld(ending.name.clone())),
                members,
            )),
            (Decision::Local, Ok(bytes)) => Ok(bytes),
            (Decision::Local, Err(threw)) => Err(match (needs, &threw) {
                (Some(unready), Done::Threw(failed))
                    if failed.code.as_deref() == Some("EMBEDDED_UNHELD") =>
                {
                    Ran {
                        unready: Some(unready),
                        ..Ran::ended(threw)
                    }
                }
                _ => Ran {
                    after: After::Ended {
                        members,
                        unvouched: ending.tracker.unvouched,
                    },
                    ..Ran::ended(threw)
                },
            }),
        }
    }

    /// docs/spec/fields/sealed.yaml, Image; docs/spec/sync/keys.yaml, Trusted, Owed, Borne
    #[inline(never)]
    fn staged(
        cx: &mut Context<'_>,
        ending: &mut Closed,
        mut kept: Kept,
        mutation: Mutation,
        (bytes, value, job): (Vec<u8>, Value, Option<String>),
    ) -> Result<Ready, Ran> {
        let Mutation {
            replay, members, ..
        } = mutation;
        let mut log = std::mem::take(&mut ending.log);
        let audienced = std::mem::take(&mut log.audienced);
        let replay = match replay {
            Some(replay) => {
                let (sealed, args) = Self::sealed(cx, &mut kept, audienced)
                    .map_err(|unsealed| Ran::unsealed(unsealed, members))?;
                Some((replay, sealed, args))
            }
            None => None,
        };
        let unseated = cx
            .sealer
            .unseated(cx.store)
            .map_err(|error| Ran::failed(authored(error)))?;
        (unseated.removed.iter())
            .map(|(table, before)| (table, before))
            .chain((unseated.moved.iter()).map(|(table, _, before)| (table, before)))
            .try_for_each(|(table, before)| {
                cx.sealer
                    .signable(cx.store, (table, before), &unseated.unhoused)
            })
            .map_err(|unsealed| Ran::unsealed(unsealed, members))?;
        let borne = ending.meter.born().map_or(Ok(0), |(born, seats)| {
            let rows: Vec<_> = born.keys().collect();
            cx.sealer
                .borne_by(cx.store, (&rows, seats), &|row| born.contains_key(row))
        });
        borne
            .and_then(|roots| ending.meter.rooted(roots))
            .map_err(|error| Ran::threw(authored(error), members))?;
        let now_ms = cx.now.now_ms();
        // docs/spec/runtime/dispatch.yaml, Run, Fetched
        let (pushed, carried): (Option<String>, Option<Box<RunPushed>>) = replay
            .map(|(replay, sealed, args)| replay.pushed(&mut log, sealed, args))
            .unzip();
        let (files, file_deletes) = log.files_kept();
        Ok(Ready {
            bytes,
            value,
            pushed,
            effects: RunEffects {
                schedules: log.schedules.take(),
                cancels: log.cancels.take(),
                file_deletes,
                files,
                completes: job.map(|job_id| JobCompletion { job_id, now_ms }),
                uploads: log.uploads,
                pushed: carried,
                read: ending.tracker.rows(),
            },
            removed: unseated.removed,
            moved: unseated.moved,
        })
    }

    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/sync/peers.yaml, Effects, Projected
    #[inline(never)]
    fn commit(cx: &mut Context<'_>, ready: Ready, recorded: bool) -> Ran {
        let Ready {
            bytes,
            value,
            pushed,
            effects,
            removed,
            moved,
        } = ready;
        let scheduled = !effects.schedules.is_empty() || !effects.cancels.is_empty();
        let dropped = !effects.cancels.is_empty() || !effects.file_deletes.is_empty();
        let systems = system_rows(&effects);
        let commit_ts = Value::pending(&bytes).unwrap_or(false);
        let (store, rooms) = (cx.store, &mut *cx.rooms);
        let mut projected = None;
        let framing = rooms.framing();
        let project: &mut storage::room::Projector<'_> = &mut |event, mutation, written| {
            projected = Some(rooms.committed(event, (mutation, written), dropped)?);
            Ok(())
        };
        let declared = &*cx.sealer;
        let audience = |table: &str, field: &str| declared.audienced(table) == Some(field);
        let finished = store.writes().run().projected(
            RunFinish::Returned {
                result: recorded.then(|| value.clone()),
                commit_ts,
                effects,
                changes: true,
            },
            framing.then_some((project, &audience)),
        );
        let finished = match finished {
            Ok(finished) => finished,
            // docs/spec/storage/end.md, Sync
            Err(StorageError::CommitIndeterminate(_)) if !commit_ts && store.embedded().ended() => {
                return Ran::ended(Done::Unsettled(bytes, pushed));
            }
            Err(error) => return Ran::failed(authored(error)),
        };
        // docs/spec/sync/peers.yaml, Projected
        let rendered = projected.map_or_default(|(rendered, landing)| {
            rooms.publish(landing);
            rendered
        });
        let (bytes, value) = match (commit_ts, finished.commit_ts) {
            (false, _) => (bytes, Some(value)),
            (true, Some(at)) => (Value::resolve(&bytes, at).unwrap_or(bytes), None),
            (true, None) => {
                return Ran::failed(fault(
                    "EMBEDDED_INVARIANT",
                    "storage committed db.vars.commitTs without returning its allocated timestamp",
                ));
            }
        };
        let commit = Box::new(Commit {
            change: watch_change(&finished.changed, systems),
            scheduled,
            wrote: Wrote::Run {
                pushed,
                queued: finished.queued,
                removed,
                moved,
                rendered,
            },
        });
        Ran {
            after: After::Committed { commit, value },
            ..Ran::ended(Done::Returned(bytes))
        }
    }

    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/fields/sealed.yaml, Image; docs/spec/sync/peers.yaml, Departed
    #[inline(never)]
    fn sealed(
        cx: &mut Context<'_>,
        kept: &mut Kept,
        audienced: Vec<(String, String, Value, bool)>,
    ) -> Result<(Vec<SealedImage>, Option<Value>), Unsealed> {
        let mut images = Vec::new();
        let mut args = kept.args();
        let written = Self::written(cx, kept)?;
        let argued = Self::argued(cx, kept, &written, &mut args)?;
        for (table, id, field, after, n, audience) in written {
            let at = (table.as_str(), field.as_str());
            match Self::laid(cx, kept, &argued, at, (&after, n, audience))? {
                Some(Laid::Plain(value)) => Self::patched(cx, (table, id, true), field, value)?,
                Some(Laid::Sealed { envelope, reads }) => images.push(Self::imaged(
                    cx,
                    (table, id, true),
                    field.clone(),
                    envelope,
                    reads,
                )?),
                None => {}
            }
        }
        Self::resealed(cx, audienced, &mut images)?;
        Ok((images, args))
    }

    /// docs/spec/fields/sealed.yaml, Audience, Bound, Image, Opened, Call
    fn laid(
        cx: &mut Context<'_>,
        kept: &Kept,
        argued: &Argued,
        (table, field): (&str, &str),
        (after, n, audience): (&Value, u32, Option<(String, String)>),
    ) -> Result<Option<Laid>, Unsealed> {
        if let Some((value, at)) = argued.get(&n) {
            // docs/spec/fields/sealed.yaml, Bound
            let bound = kept
                .argument(n)
                .is_none_or(|argument| argument.placed.0 == table && argument.placed.1 == field);
            if audience.as_ref() == Some(at) && (bound || !matches!(value, Value::Bytes(_))) {
                return Ok(Some(Laid::Plain(value.clone())));
            }
            let Value::Bytes(envelope) = value else {
                return Err(misplaced(&format!(
                    "{table}.{field} is written a keyless audience's argument in another audience"
                )));
            };
            let Some((plain, _)) = kept.plain(n) else {
                return Ok(None);
            };
            let Some(sealed) =
                cx.sealer
                    .seal_written(cx.store, cx.sealing, (table, field), after, plain)?
            else {
                return Err(misplaced(&format!(
                    "{table}.{field} is written a keyed audience's argument in a keyless one"
                )));
            };
            return Ok(Some(Laid::Sealed {
                envelope: sealed,
                reads: vec![value::Domain::VALUE.hash(envelope)],
            }));
        }
        let Some((plain, inputs)) = kept.computed(n) else {
            return Ok(None);
        };
        // docs/spec/fields/sealed.yaml, Opened, Call
        if !inputs.enveloped
            && !inputs.argued.is_empty()
            && inputs.argued.iter().all(|at| {
                argued
                    .get(at)
                    .is_some_and(|(value, _)| !matches!(value, Value::Bytes(_)))
            })
        {
            cx.sealer
                .plain_written(cx.store, cx.sealing, (table, field), after, plain)?;
            return Ok(Some(Laid::Plain(plain.clone())));
        }
        // docs/spec/fields/sealed.yaml, Audience, Image, Opened
        let Some(envelope) =
            cx.sealer
                .seal_written(cx.store, cx.sealing, (table, field), after, plain)?
        else {
            return Err(misplaced(&format!(
                "{table}.{field} is written plain to a keyless audience from a ctx.open over sealed inputs"
            )));
        };
        Ok(Some(Laid::Sealed {
            envelope,
            reads: inputs.reads.clone(),
        }))
    }

    /// docs/spec/fields/sealed.yaml, Image
    fn imaged(
        cx: &mut Context<'_>,
        (table, id, root): (&str, &str, bool),
        field: String,
        envelope: Vec<u8>,
        reads: Vec<Digest>,
    ) -> Result<SealedImage, Unsealed> {
        Self::patched(
            cx,
            (table, id, root),
            &field,
            Value::Bytes(envelope.clone()),
        )?;
        Ok(SealedImage {
            table: table.to_owned(),
            row: id.to_owned(),
            field,
            reads,
            envelope,
        })
    }

    /// docs/spec/fields/sealed.yaml, Image
    fn patched(
        cx: &mut Context<'_>,
        (table, id, root): (&str, &str, bool),
        field: &str,
        value: Value,
    ) -> Result<(), Unsealed> {
        let mut fields = Object::with_capacity(1);
        fields.insert(field, value);
        cx.store
            .writes()
            .run()
            .write(
                &RunWrite::Patch {
                    table: table.to_owned(),
                    id: id.to_owned(),
                    unset: Vec::new(),
                    root,
                },
                RunRoom {
                    read: usize::MAX,
                    written: usize::MAX,
                    audience: cx.sealer.audienced(table),
                },
                &Value::Object(fields).encode(),
            )
            .map(drop)
            .map_err(stored)
    }

    /// docs/spec/fields/sealed.yaml, Call
    fn argued(
        cx: &mut Context<'_>,
        kept: &Kept,
        written: &[Written<'_>],
        args: &mut Option<Value>,
    ) -> Result<Argued, Unsealed> {
        let mut argued = Argued::default();
        for (n, argument, plain) in kept.arguments() {
            let named = match &argument.audience {
                Some(row) => crate::sealer::named(cx.store, &argument.table, row)
                    .map_err(stored)?
                    .map(|row| (argument.table.clone(), row)),
                None => written
                    .iter()
                    .find(|each| each.4 == n)
                    .or_else(|| written.first())
                    .and_then(|each| each.5.clone()),
            };
            let Some(audience) = named else {
                return Err(misplaced(&format!(
                    "sealed argument {} names no audience, and its run wrote no sealed value to a row of one",
                    argument.name
                )));
            };
            let value = cx
                .sealer
                .seal_argument(cx.store, cx.sealing, argument, &audience.1, plain)?
                .map_or_else(|| plain.clone(), Value::Bytes);
            if let Some(Value::Object(object)) = args {
                object.insert(argument.name.as_str(), value.clone());
            }
            argued.insert(n, (value, audience));
        }
        Ok(argued)
    }

    /// docs/spec/fields/sealed.yaml, Audience; docs/spec/sync/peers.yaml, Departed
    fn resealed(
        cx: &mut Context<'_>,
        audienced: Vec<(String, String, Value, bool)>,
        images: &mut Vec<SealedImage>,
    ) -> Result<(), Unsealed> {
        for (table, id, before, root) in audienced {
            let Some(row) = cx.store.writes().run().read(&table, &id).map_err(stored)? else {
                continue;
            };
            let Ok(after) = Value::decode(&row.row) else {
                continue;
            };
            for (field, met, envelope) in cx
                .sealer
                .reseal(cx.store, cx.sealing, &table, &before, &after)?
            {
                images.push(Self::imaged(
                    cx,
                    (&table, &id, root),
                    field,
                    envelope,
                    vec![value::Domain::VALUE.hash(&met)],
                )?);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Image, Audience
    fn written<'k>(cx: &mut Context<'_>, kept: &'k Kept) -> Result<Vec<Written<'k>>, Unsealed> {
        let mut written: Vec<Written<'k>> = Vec::with_capacity(kept.written.len());
        for (table, id, field) in &kept.written {
            let Some(row) = cx.store.writes().run().read(table, id).map_err(stored)? else {
                continue;
            };
            let Ok(after) = Value::decode(&row.row) else {
                continue;
            };
            let n = match after.get(field) {
                Some(Value::Bytes(held)) => crate::sealer::marked(held),
                // docs/spec/fields/sealed.yaml, Audience, Image
                Some(plain) => {
                    cx.sealer
                        .plain_written(cx.store, cx.sealing, (table, field), &after, plain)?;
                    None
                }
                None => None,
            };
            let Some(n) = n else {
                continue;
            };
            let audience = cx.sealer.audience_at(cx.store, (table, field), &after)?;
            written.push((table, id, field, after, n, audience));
        }
        Ok(written)
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) fn system_row(table: &str, id: String) -> WatchedDoc {
    WatchedDoc {
        table: table.to_owned(),
        id,
        doc: None,
        fields: None,
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
fn system_rows(effects: &RunEffects) -> Vec<WatchedDoc> {
    let jobs = effects
        .schedules
        .iter()
        .map(|job| job.job_id.as_str())
        .chain(effects.cancels.iter().map(|job| job.job_id.as_str()))
        .chain(effects.completes.iter().map(|job| job.job_id.as_str()))
        .map(|job| system_row("_scheduled_jobs", job.to_owned()));
    let files = effects
        .file_deletes
        .iter()
        .map(String::as_str)
        .chain(
            effects
                .files
                .iter()
                .map(|(file, _)| file.storage_id.as_str()),
        )
        .map(|file| system_row("_storage", file.to_owned()));
    jobs.chain(files).collect()
}

fn watch_change(changed: &storage::Changed, mut rows: Vec<WatchedDoc>) -> WatchChange {
    rows.extend(changed.rows().map(|row| {
        let (table, id) = row.name();
        WatchedDoc {
            table: table.to_owned(),
            id: id.to_owned(),
            doc: row.image().cloned(),
            fields: row.fields().map(<[String]>::to_vec),
        }
    }));
    let tables = changed
        .system()
        .filter_map(|write| match write {
            System::Uploads => Some("_pending_uploads".to_owned()),
            System::Mappings => Some("_id_mappings".to_owned()),
            System::File(_) | System::Job(_) => None,
        })
        .collect();
    WatchChange { tables, rows }
}

/// docs/spec/runtime/tabs.yaml, Receipt; docs/spec/sync/hosted.yaml, Handoff
pub(crate) fn answered(receipt: storage::MutationRecord) -> Done {
    match receipt.status {
        MutationStatus::Committed => Done::Returned(receipt.result.unwrap_or(Value::Null).encode()),
        MutationStatus::Failed => Done::Kept(Box::new(receipt.error.map_or_else(
            || Failure::plain(format!("mutation failed: {}", receipt.mutation_id)),
            |recorded| unrecorded(&recorded),
        ))),
        MutationStatus::Sent => Done::Failed(Box::new(crate::hosted::lost())),
    }
}

pub(crate) fn keep(
    store: &storage::Step<'_>,
    client: &str,
    mutation: &str,
    answer: &binding::CoreAnswer,
) -> Result<(), StorageError> {
    let receipt = store.writes().receipt();
    match answer {
        binding::CoreAnswer::Returned { value } => {
            let value = Value::decode(value).unwrap_or(Value::Null);
            receipt.answer(client, mutation, Ok(&value))
        }
        binding::CoreAnswer::Threw { failure } => {
            receipt.answer(client, mutation, Err(&record(failure)))
        }
        _ => Ok(()),
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) fn record(failure: &Failure) -> String {
    let mut out = String::new();
    out.push('{');
    if let Some(code) = &failure.code {
        out.push_str("\"code\":");
        storage::json::write_text(code, &mut out);
        out.push(',');
    }
    if let Some(data) = &failure.data {
        out.push_str("\"data\":");
        storage::json::write(data, &mut out);
        out.push(',');
        if failure.code.is_none() {
            out.push_str("\"kind\":\"convex\"}");
            return out;
        }
    }
    out.push_str("\"kind\":\"error\",\"message\":");
    storage::json::write_text(&failure.message, &mut out);
    out.push_str(",\"name\":");
    let name = match (&failure.name, &failure.code) {
        (Some(name), _) => name,
        (None, Some(_)) => "ConvexEmbeddedError",
        (None, None) => "Error",
    };
    storage::json::write_text(name, &mut out);
    if let Some(refusal) = &failure.refusal {
        out.push_str(",\"refusal\":");
        storage::json::write_text(refusal, &mut out);
    }
    out.push('}');
    out
}

/// docs/spec/runtime/kernel.yaml, Recorded
fn unrecorded(recorded: &str) -> Failure {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(recorded) else {
        return Failure::plain(recorded);
    };
    let text = |name: &str| parsed.get(name)?.as_str().map(str::to_owned);
    let data = parsed
        .get("data")
        .and_then(|data| storage::json::value(&data.to_string()).ok());
    let code = text("code");
    if code.is_none() && data.is_some() {
        return Failure {
            data,
            ..Failure::plain("")
        };
    }
    Failure {
        data,
        refusal: text("refusal"),
        name: text("name").filter(|_| code.is_none()),
        code,
        ..Failure::plain(text("message").unwrap_or_else(|| recorded.to_owned()))
    }
}
