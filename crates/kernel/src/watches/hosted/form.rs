//! docs/spec/runtime/dispatch.yaml, Formed

use super::super::heard::Inbox;
use super::super::retained::Hold;
use super::super::scope::Watch;
use super::super::{Watches, unrange};
use crate::handlers::cursor::{Cursor, Place};
use crate::handlers::{Done, Ends, Reads, stood, stored_key};
use crate::outbox::Outbox;
use crate::sealer::Sealer;
use remote::RemoteCursor;
use std::collections::BTreeSet;
use storage::{ColValue, StorageError};
use value::{Object, Value};

use super::{
    Asked, Boundary, Cover, Formed, Kept, Landed, Lens, Returned, Rows, Run, Served, Shown, Writes,
    answer_of, boundary, failed, kept, ranged, sealed_boundary,
};

impl Watches {
    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn file(&mut self, watch: Watch, touched: BTreeSet<(String, String)>) {
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        for (table, id) in touched {
            if entry.view.filed.contains(&(table.clone(), id.clone())) {
                continue;
            }
            let moving = self.hosts.moving.entry(table.clone()).or_default();
            *moving.watches.entry(watch).or_default() += 1;
            moving.rows.entry(id.clone()).or_default().insert(watch);
            entry.view.filed.insert((table, id));
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn form(
        &self,
        step: &storage::Step<'_>,
        watch: Watch,
        walk: Option<&storage::walk::Walk>,
        touched: &mut BTreeSet<(String, String)>,
    ) -> Result<Option<Formed>, StorageError> {
        let Some(entry) = self.watched.get(&watch) else {
            return Ok(None);
        };
        let view = &entry.view;
        let mut args = Value::decode(&entry.request.args).unwrap_or(Value::Null);
        let Asked { cursor, end } = Asked::new(&args);
        let cursor = cursor.map(|cursor| cursor.map(|at| (at.path, at.cursor)));
        let end = end.map(|at| (at.path, at.cursor));
        if !Self::hosted_args(step, &mut args, walk, touched)? {
            return Ok(None);
        }
        let Ok(cursor) = cursor else {
            return Ok(None);
        };
        let pinned = match &view.ends {
            Ends::Unpinned => None,
            Ends::Copied(end) => Some(&**end),
            Ends::Named(ends) => {
                let mut ends = ends.iter();
                let (first, second) = (ends.next(), ends.next());
                if second.is_some() {
                    return Ok(None);
                }
                first.map(|end| &*end.text)
            }
        };
        // docs/spec/queries/pagination.yaml, Split
        if let Some((path, _)) = &end {
            let apart = cursor
                .as_ref()
                .is_some_and(|cursor| cursor.0.strip_suffix("/cursor") != Some(path.as_str()));
            if pinned.is_some() || apart {
                return Ok(None);
            }
        }
        let asked = end.as_ref().map(|(_, end)| {
            end.pin
                .as_ref()
                .and_then(|_| self.hosts.pinned(&view.half.as_ref()?.seam))
                .and_then(|start| Cursor::decode(start))
                .unwrap_or_else(|| end.clone())
        });
        let ended = Self::boundary(
            step,
            asked.or_else(|| pinned.and_then(Cursor::decode)).as_ref(),
            touched,
        )?;
        // docs/spec/queries/pagination.yaml, Split
        if let Some(slot) = end
            .as_ref()
            .and_then(|(path, _)| args.pointer_mut(&format!("{path}/endCursor")))
        {
            *slot = Self::end_cursor(&ended);
        }
        let end = match ended {
            // docs/spec/storage/ids.md, Behind
            Boundary::Unmapped => return Ok(None),
            Boundary::None => None,
            Boundary::End => Some(boundary(Value::Null)),
            Boundary::Row(row) => Some(boundary(row)),
            Boundary::Sealed(sealed) => Some(boundary(sealed_boundary(sealed))),
        };
        let Some((path, cursor)) = cursor else {
            return Ok(Some(Formed {
                args,
                start: Value::Null,
                cursor: None,
                end,
            }));
        };
        let anchored = cursor
            .pin
            .as_ref()
            .and_then(|_| self.hosts.pinned(view.start.seam()?))
            .and_then(|start| Cursor::decode(start));
        let start = anchored.as_ref().unwrap_or(&cursor);
        let row = match Self::boundary(step, Some(start), touched)? {
            Boundary::Row(row) => row,
            // docs/spec/sync/pages.yaml, Stand
            Boundary::Sealed(sealed) => {
                if let Some(slot) = args.pointer_mut(&path) {
                    *slot = Value::String(sealed.clone());
                }
                return Ok(Some(Formed {
                    args,
                    start: sealed_boundary(sealed),
                    cursor: None,
                    end,
                }));
            }
            Boundary::None | Boundary::Unmapped | Boundary::End => return Ok(None),
        };
        if let Some(slot) = args.pointer_mut(&path) {
            *slot = Value::Null;
        }
        Ok(Some(Formed {
            args,
            start: row.clone(),
            cursor: Some(RemoteCursor {
                path,
                boundary: row,
            }),
            end,
        }))
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    fn end_cursor(ended: &Boundary) -> Value {
        match ended {
            Boundary::Sealed(sealed) => Value::String(sealed.clone()),
            Boundary::None | Boundary::Unmapped | Boundary::End | Boundary::Row(_) => Value::Null,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn hosted_args(
        step: &storage::Step<'_>,
        args: &mut Value,
        walk: Option<&storage::walk::Walk>,
        touched: &mut BTreeSet<(String, String)>,
    ) -> Result<bool, StorageError> {
        let mut pointers = Vec::new();
        if let Some(walk) = walk {
            walk.references(args, "", &mut pointers);
        }
        for pointer in pointers {
            let Some(Value::String(local)) = args.pointer(&pointer) else {
                return Ok(false);
            };
            let Some(id) = value::RowId::decode(local) else {
                continue;
            };
            let Some(table) = id.table() else {
                continue;
            };
            touched.insert((table.to_owned(), local.clone()));
            // docs/spec/storage/ids.md, Behind
            let hosted = match Self::hosted_id(step, table, id)? {
                Some(hosted) => hosted,
                None if !Self::pending(step, table, id)? => continue,
                None => return Ok(false),
            };
            if let Some(slot) = args.pointer_mut(&pointer) {
                *slot = Value::String(hosted);
            }
        }
        Ok(true)
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn hosted_id(
        step: &storage::Step<'_>,
        table: &str,
        id: value::RowId<'_>,
    ) -> Result<Option<String>, StorageError> {
        Ok(step.id().resolve(table, id)?.hosted())
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn pending(
        step: &storage::Step<'_>,
        table: &str,
        id: value::RowId<'_>,
    ) -> Result<bool, StorageError> {
        let filing = step.id().resolve(table, id)?;
        step.id().pending(table, &filing)
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn boundary(
        step: &storage::Step<'_>,
        cursor: Option<&Cursor>,
        touched: &mut BTreeSet<(String, String)>,
    ) -> Result<Boundary, StorageError> {
        let Some(cursor) = cursor else {
            return Ok(Boundary::None);
        };
        if let Some(sealed) = &cursor.sealed {
            return Ok(Boundary::Sealed(sealed.clone()));
        }
        let Place::At(position) = &cursor.position else {
            return Ok(Boundary::End);
        };
        let Some((_, ColValue::Text(row))) = position.last() else {
            return Err(StorageError::InvalidArgument(
                "pagination cursor has no document boundary".to_owned(),
            ));
        };
        let named = value::RowId::decode(row);
        let fields: Vec<String> = position.iter().map(|(field, _)| field.clone()).collect();
        let key = position.iter().map(|(_, col)| col.clone()).collect();
        // docs/spec/runtime/dispatch.yaml, Formed
        let key = match named.and_then(value::RowId::table) {
            Some(table) => stood(key, &fields, &mut |id| {
                stored_key(step.doc().row(table, id)?, &fields)
            })?,
            None => key,
        };
        let convex_id = if let Some((table, id)) = named.and_then(|id| Some((id.table()?, id))) {
            touched.insert((table.to_owned(), row.clone()));
            match Self::hosted_id(step, table, id)? {
                Some(convex_id) => convex_id,
                // docs/spec/runtime/dispatch.yaml, Formed
                None if !Self::pending(step, table, id)? => row.clone(),
                None => return Ok(Boundary::Unmapped),
            }
        } else if named.is_some() {
            row.clone()
        } else {
            return Err(StorageError::InvalidArgument(
                "Local pagination cursor boundary is not an Embedded document ID.".to_owned(),
            ));
        };
        let mut values = Vec::with_capacity(position.len());
        for (field, col) in fields.iter().zip(key) {
            let mut entry = Object::new();
            entry.insert("field", Value::String(field.clone()));
            if field == "_id" {
                entry.insert("value", Value::String(convex_id.clone()));
            } else {
                match col.value() {
                    None => {
                        entry.insert("missing", Value::Boolean(true));
                    }
                    Some(Value::String(text)) => {
                        let named =
                            value::RowId::decode(&text).and_then(|id| Some((id.table()?, id)));
                        let mapped = match named {
                            Some((table, id)) => {
                                touched.insert((table.to_owned(), text.clone()));
                                Self::hosted_id(step, table, id)?
                            }
                            None => None,
                        };
                        let mapped = mapped.unwrap_or(text);
                        entry.insert("value", Value::String(mapped));
                    }
                    Some(value) => {
                        entry.insert("value", value);
                    }
                }
            }
            values.push(Value::Object(entry));
        }
        let mut row = Object::new();
        row.insert("rowId", Value::String(convex_id));
        row.insert("values", Value::Array(values));
        Ok(Boundary::Row(Value::Object(row)))
    }

    /// docs/spec/runtime/dispatch.yaml, Readback; docs/spec/queries/watches.yaml, Unreturned
    fn formed<T>(
        &mut self,
        broken: &mut crate::broken::Broken,
        watch: Watch,
        run: impl FnOnce(&mut Self, &storage::Step<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut outcome = Err(StorageError::Ended);
        let job = self.stepped(
            broken,
            crate::broken::Asked::Somebody,
            |budgets| &mut budgets.formed,
            |watches, step| {
                outcome = run(watches, step);
                watches.prune(watch);
                Ok(())
            },
        );
        job.map_err(|error| error.unwrap_or(StorageError::Ended))
            .and(outcome)
    }

    /// docs/spec/runtime/dispatch.yaml, Served
    pub(in super::super) fn evaluated(
        &mut self,
        watch: Watch,
        outcome: Option<(Done, Option<Value>, &Reads)>,
        lens: &Lens<'_>,
        outbox: &mut Outbox,
        broken: &mut crate::broken::Broken,
    ) -> Shown {
        let Some((done, value, reads)) = outcome else {
            return Shown::Unloaded;
        };
        let scoped = self.rescope(watch, outbox);
        // docs/spec/runtime/dispatch.yaml, Served
        if let Some(failure) = self.hosts.reach.refused().filter(|_| scoped) {
            let shown = Shown::Error(binding::CoreAnswer::Failed {
                failure: failure.clone(),
            });
            return shown;
        }

        match done {
            Done::Returned(bytes) => {
                let mut returned = Returned { bytes, value };
                let outcome = self.formed(broken, watch, |watches, step| {
                    watches.hosted(
                        step,
                        watch,
                        &mut returned,
                        reads,
                        scoped,
                        (lens, &mut outbox.sealer),
                    )
                });
                match outcome {
                    Ok(Ok(served)) => self.shown(watch, returned, reads, served, outbox),
                    Ok(Err(refused)) => self.failed(watch, reads, refused, true),
                    Err(error) => self.failed(watch, reads, failed(error), true),
                }
            }
            // docs/spec/runtime/kernel.yaml, Admitted
            done if !self
                .watched
                .get(&watch)
                .is_some_and(|entry| lens.calls.serves(&entry.request.stand)) =>
            {
                self.failed(watch, reads, answer_of(done), true)
            }
            done => {
                // docs/spec/fields/sealed.yaml, Served
                let escaped = matches!(&done, Done::Threw(thrown) if reads.escaped(thrown));
                let outcome = self.formed(broken, watch, |watches, step| {
                    watches.landed(
                        step,
                        watch,
                        reads,
                        scoped && !escaped,
                        (lens, &mut outbox.sealer),
                    )
                });
                match outcome {
                    Ok(Ok(Landed::Copy(cache))) => self.shown(
                        watch,
                        Returned {
                            bytes: Vec::new(),
                            value: None,
                        },
                        reads,
                        Served::Run(Run {
                            cache: Some(cache),
                            complete: true,
                            writes: Writes::Unread,
                            pins: true,
                        }),
                        outbox,
                    ),
                    Ok(Ok(Landed::Kept)) => Shown::Kept,
                    Ok(Ok(Landed::Based(rows))) => Shown::Based(rows, Box::new((done, None))),
                    Ok(Ok(Landed::Run(landed))) => {
                        self.failed(watch, reads, answer_of(done), landed)
                    }
                    Ok(Err(refused)) => self.failed(watch, reads, refused, true),
                    Err(error) => self.failed(watch, reads, failed(error), true),
                }
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Served
    pub(super) fn hosted(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        returned: &mut Returned,
        reads: &Reads,
        scoped: bool,
        (lens, sealer): (&Lens<'_>, &mut Sealer),
    ) -> Result<Result<Served, binding::CoreAnswer>, StorageError> {
        let mut withheld = false;
        let mut halved = false;
        let mut local = Own::Not;
        let mut owed = false;
        if scoped {
            let key = self.scoping(step, watch, lens);
            let (own, archived) = if reads.waiting {
                (false, false)
            } else {
                self.own(step, watch, reads, (key.as_deref(), lens))?
            };
            if let Some(key) = key.as_deref().filter(|_| !reads.waiting) {
                withheld =
                    match self.unreturned(step, (watch, reads), (key, lens), (own, archived))? {
                        Rows::Based(rows) => return Ok(Ok(Served::Based(rows))),
                        Rows::Kept => return Ok(Ok(Served::Kept)),
                        Rows::Whole => false,
                        Rows::Withheld => true,
                    };
            }
            // docs/spec/queries/pagination.yaml, Halved
            if let Some(key) = key.as_deref().filter(|key| self.current(key)) {
                self.recopy(step, watch, key)?;
            }
            halved = self
                .watched
                .get(&watch)
                .is_some_and(|entry| entry.split != self.split(watch));
            let stands = (own || archived) && !withheld && !self.hides(&reads.set);
            owed = stands && reads.unpinned();
            local = if !stands || owed {
                Own::Not
            } else if archived || !self.online() {
                Own::Local
            } else {
                Own::Read
            };
        }
        // docs/spec/queries/watches.yaml, Named
        if reads.unreturned && !withheld && !self.online() {
            let name = self
                .watched
                .get(&watch)
                .map(|entry| entry.request.name.clone());
            return Err(StorageError::Unheld(name.unwrap_or_default()));
        }
        match local {
            Own::Local if halved => return Ok(Ok(self.halved(watch))),
            Own::Local => return Ok(Ok(Served::Run(Run::LOCAL))),
            Own::Not if scoped && let Some(refused) = self.refusal(watch, reads) => {
                return Ok(Err(refused));
            }
            Own::Not | Own::Read => {}
        }
        let own = matches!(local, Own::Read);
        let mut served = self.serve(step, watch, returned, reads, (scoped, own), (lens, sealer))?;
        // docs/spec/queries/pagination.yaml, Halved
        if halved && !matches!(&served, Served::Run(Run { cache: Some(_), .. })) {
            return Ok(Ok(self.halved(watch)));
        }
        // docs/spec/runtime/dispatch.yaml, Pinned
        if owed
            && let Served::Run(run) = &mut served
            && run.cache.is_some()
        {
            run.writes = Writes::Owed;
        }
        Ok(Ok(served))
    }

    /// docs/spec/queries/pagination.yaml, Halved
    fn halved(&mut self, watch: Watch) -> Served {
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.cover = Cover::Uncovered;
        }
        self.again(watch);
        Served::Kept
    }

    /// docs/spec/runtime/dispatch.yaml, Served, Readback; docs/spec/queries/watches.yaml, Overlay, `OwnWrites`, Refused; docs/spec/mutations/revisions.yaml, Listed
    pub(super) fn own(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        reads: &Reads,
        (key, lens): (Option<&str>, &Lens<'_>),
    ) -> Result<(bool, bool), StorageError> {
        let online = self.online();
        let spans = (!online).then_some(self.hosts.turns);
        let current = key.filter(|key| !online || self.hosts.scope.landed(key));
        let refused = key
            .filter(|_| online)
            .and_then(|key| self.hosts.refusals.get(key))
            .map(|refusal| refusal.at);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok((false, false));
        };
        let view = &mut entry.view;
        let Inbox { moved } = std::mem::take(&mut view.inbox);
        let moved: Vec<_> = moved.into_iter().collect();
        view.edits
            .hearing(&mut self.readers.records, watch)
            .refresh(lens.partition(), &moved);
        if let Some(Kept {
            reading: Some(reading),
            ..
        }) = view.retained.as_mut()
            && !moved.is_empty()
        {
            #[cfg(feature = "counters")]
            let _touching = storage::Phase::enter("watch readback");
            reading.touch(step, &moved)?;
        }
        let (held, archived) = view.edits.hearing(&mut self.readers.records, watch).read(
            step,
            &reads.set.docs,
            online,
        )?;
        // docs/spec/runtime/dispatch.yaml, Served; docs/spec/queries/watches.yaml, OwnWrites
        let bare = match key {
            Some(key)
                if current.is_none() && refused.is_none() && (held == Hold::Edit || archived) =>
            {
                !kept(step, view, key, spans)?
            }
            _ => false,
        };
        let mut own = match held {
            Hold::Edit => !bare,
            Hold::Applied(commit) => match (refused, current) {
                (Some(at), _) => at.is_some_and(|at| at < commit),
                (None, Some(key)) => kept(step, view, key, spans)?,
                (None, None) => false,
            },
            Hold::Archived | Hold::Free | Hold::Rendered(_) => false,
        };
        let ranging: Vec<String> = match refused {
            Some(Some(at)) => {
                let tables = ranged(&reads.set);
                if !own && step.remote().settled().written(&tables, at)? {
                    own = true;
                }
                tables.into_iter().map(str::to_owned).collect()
            }
            _ => Vec::new(),
        };
        unrange(&mut self.ranged, watch, &view.ranging);
        for table in &ranging {
            self.ranged.entry(table.clone()).or_default().insert(watch);
        }
        view.ranging = ranging;
        Ok((own, archived && !bare))
    }
}

/// docs/spec/queries/watches.yaml, `OwnWrites`, Holds; docs/spec/mutations/revisions.yaml, Listed
#[derive(Clone, Copy)]
enum Own {
    Not,
    /// docs/spec/queries/watches.yaml, Holds
    Read,
    /// docs/spec/queries/watches.yaml, Online; docs/spec/mutations/revisions.yaml, Listed
    Local,
}
