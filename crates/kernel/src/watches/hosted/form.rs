//! Forming a hosted call's arguments and evaluating its answer.

use super::super::heard::Inbox;
use super::super::retained::Hold;
use super::super::scope::Watch;
use super::super::{Watches, unrange};
use crate::handlers::cursor::Cursor;
use crate::handlers::{Done, Reads};
use remote::RemoteCursor;
use std::collections::BTreeSet;
use std::sync::Arc;
use storage::{ColValue, StorageError};
use value::{Object, Value};

use super::{
    Boundary, Formed, Kept, Landed, Lens, Served, Shown, answer_of, boundary, failed, kept, ranged,
    sealed_boundary,
};

impl Watches {
    /// Files `watch` under each of the rows `touched` names that it is not filed under yet.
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

    /// The hosted subscription's arguments for `watch`: each local id its validator types and
    /// the pagination cursor's boundary row mapped to their hosted ids, and the end its
    /// arguments' `endCursor` or its journal pinned its paginated read at. `None` while an id or
    /// cursor row they name has no hosted twin yet; a pinned end whose row has none is left out
    /// until it does. `touched` gains every row,
    /// by table and local id, whose mapping it read, since only a change to that row moves it.
    pub(super) fn form(
        &self,
        watch: Watch,
        walk: Option<&storage::walk::Walk>,
        touched: &mut BTreeSet<(String, String)>,
    ) -> Result<Option<Formed>, StorageError> {
        let Some(entry) = self.watched.get(&watch) else {
            return Ok(None);
        };
        let view = &entry.view;
        let mut args = Value::decode(&entry.request.args).unwrap_or(Value::Null);
        if !self.hosted_args(&mut args, walk, touched)? {
            return Ok(None);
        }
        let Ok(cursor) = &view.cursor else {
            return Ok(None);
        };
        let mut ends = view.ends.values();
        let (pinned, others) = (ends.next(), ends.next());
        if others.is_some() {
            return Ok(None);
        }
        // docs/spec/queries/pagination.yaml, Halves
        if let Some(end) = &view.end {
            let apart = cursor
                .as_ref()
                .is_some_and(|cursor| cursor.0.strip_suffix("/cursor") != Some(end.0.as_str()));
            if pinned.is_some() || apart {
                return Ok(None);
            }
        }
        let asked = view.end.as_ref().map(|end| {
            let end = &end.1;
            end.pin
                .as_ref()
                .and_then(|_| self.hosts.pinned(view.half.as_ref().map(|(seam, _)| seam)))
                .and_then(|start| Cursor::decode(start))
                .unwrap_or_else(|| end.clone())
        });
        let end = match self.boundary(
            asked
                .or_else(|| pinned.and_then(|end| Cursor::decode(end)))
                .as_ref(),
            touched,
        )? {
            Boundary::None | Boundary::Unmapped => None,
            Boundary::End => Some(boundary(Value::Null)),
            Boundary::Row(row) => Some(boundary(row)),
            Boundary::Sealed(sealed) => Some(boundary(sealed_boundary(sealed))),
        };
        let Some((path, cursor)) = cursor.as_deref() else {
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
            .and_then(|_| self.hosts.pinned(view.seam.as_ref()))
            .and_then(|start| Cursor::decode(start));
        let start = anchored.as_ref().unwrap_or(cursor);
        let row = match self.boundary(Some(start), touched)? {
            Boundary::Row(row) => row,
            // docs/spec/sync/pages.yaml, Stand
            Boundary::Sealed(sealed) => {
                if let Some(slot) = args.pointer_mut(path) {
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
        if let Some(slot) = args.pointer_mut(path) {
            *slot = Value::Null;
        }
        Ok(Some(Formed {
            args,
            start: row.clone(),
            cursor: Some(RemoteCursor {
                path: path.clone(),
                boundary: row,
            }),
            end,
        }))
    }

    /// Swaps each id `args` names for its hosted twin, `false` while one has none yet.
    pub(super) fn hosted_args(
        &self,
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
            let Some(hosted) = self.hosted_id(table, id)? else {
                return Ok(false);
            };
            if let Some(slot) = args.pointer_mut(&pointer) {
                *slot = Value::String(hosted);
            }
        }
        Ok(true)
    }

    /// The hosted id of the row this device minted `id` for, its deleted row's included: `None`
    /// until its insert settles. A settled row is filed under its hosted id with `id` kept as its
    /// lineage, so no mapping is keyed by `id` any more.
    pub(super) fn hosted_id(
        &self,
        table: &str,
        id: value::RowId<'_>,
    ) -> Result<Option<String>, StorageError> {
        Ok(self.store.id().resolve(table, id)?.hosted())
    }

    /// Whether a write still pending may give the row this device minted `id` for a hosted twin.
    pub(super) fn pending(&self, table: &str, id: value::RowId<'_>) -> Result<bool, StorageError> {
        let filing = self.store.id().resolve(table, id)?;
        self.store.id().pending(table, &filing)
    }

    /// The hosted boundary a device cursor stands after: its row and the index values it read
    /// there, mapped to hosted ids, or the end of the range.
    pub(super) fn boundary(
        &self,
        cursor: Option<&Cursor>,
        touched: &mut BTreeSet<(String, String)>,
    ) -> Result<Boundary, StorageError> {
        let Some(cursor) = cursor else {
            return Ok(Boundary::None);
        };
        if let Some(sealed) = &cursor.sealed {
            return Ok(Boundary::Sealed(sealed.clone()));
        }
        let Some(position) = &cursor.position else {
            return Ok(Boundary::End);
        };
        let Some((_, ColValue::Text(row))) = position.last() else {
            return Err(StorageError::InvalidArgument(
                "pagination cursor has no document boundary".to_owned(),
            ));
        };
        let named = value::RowId::decode(row);
        let convex_id = if let Some((table, id)) = named.and_then(|id| Some((id.table()?, id))) {
            touched.insert((table.to_owned(), row.clone()));
            match self.hosted_id(table, id)? {
                Some(convex_id) => convex_id,
                // docs/spec/queries/pagination.yaml, Refused
                None if !self.pending(table, id)? => row.clone(),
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
        for (field, col) in position {
            if field == "_creationTime" {
                continue;
            }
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
                                self.hosted_id(table, id)?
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

    /// The run `run` of `watch` ended with `outcome` (`None`: the identity it reads as is not
    /// admitted): what it answers, from its value and the deployment's copy of what it read,
    /// leaves through the outbox behind the commits it must not overtake.
    pub(in super::super) fn evaluated(
        &mut self,
        watch: Watch,
        outcome: Option<(Done, Option<Value>, &Reads)>,
        lens: &Lens<'_>,
    ) -> Shown {
        let Some((done, value, reads)) = outcome else {
            return Shown::Loading;
        };
        let scoped = self.rescope(watch, false);
        // Replication ended with a failure no restart outlives: that is the copy a watch that
        // reads one answers, as Convex's client answers a query the deployment failed.
        if let Some(failure) = self.hosts.terminal.as_ref().filter(|_| scoped) {
            let shown = Shown::Error(binding::CoreAnswer::Failed {
                failure: failure.clone(),
            });
            return shown;
        }

        match done {
            Done::Returned(bytes) => {
                let store = Arc::clone(&self.store);
                let mut outcome = Err(StorageError::Ended);
                let job = store.job(&mut |_| {
                    outcome = self.hosted(watch, (&bytes, value.as_ref()), reads, scoped, lens);
                    self.prune(watch);
                });
                match job.and(outcome) {
                    Ok(Ok(served)) => self.shown(watch, bytes, reads, served),
                    Ok(Err(refused)) => self.failed(watch, reads, refused, true),
                    Err(error) => self.failed(watch, reads, failed(error), true),
                }
            }
            done => {
                let store = Arc::clone(&self.store);
                let mut outcome = Err(StorageError::Ended);
                let job = store.job(&mut |_| {
                    outcome = self.landed(watch, reads, scoped, lens);
                });
                match job.and(outcome) {
                    Ok(Ok(Landed::Copy(value))) => self.shown(
                        watch,
                        Vec::new(),
                        reads,
                        Served {
                            cache: Some(value),
                            complete: true,
                            local: false,
                            pins: true,
                        },
                    ),
                    Ok(Ok(Landed::Run(landed))) => {
                        self.failed(watch, reads, answer_of(done), landed)
                    }
                    Ok(Err(refused)) => self.failed(watch, reads, refused, true),
                    Err(error) => self.failed(watch, reads, failed(error), true),
                }
            }
        }
    }

    /// What a run that returned `bytes` answers once the subscription it reads is current: the
    /// deployment's refusal of it, or the answer served from the run and the retained result.
    pub(super) fn hosted(
        &mut self,
        watch: Watch,
        (bytes, value): (&[u8], Option<&Value>),
        reads: &Reads,
        scoped: bool,
        lens: &Lens<'_>,
    ) -> Result<Result<Served, binding::CoreAnswer>, StorageError> {
        if reads.unreturned && !self.online() {
            let name = self
                .watched
                .get(&watch)
                .map(|entry| entry.request.name.clone());
            return Err(StorageError::Pending(name.unwrap_or_default()));
        }
        if scoped {
            let key = self.scoping(watch, lens);
            let (own, archived) = if reads.waiting {
                (false, false)
            } else {
                self.own(watch, reads, (key.as_deref(), lens))?
            };
            let mut withheld = false;
            if let Some(key) = key.as_deref().filter(|_| !reads.waiting) {
                withheld = self.unreturned(watch, (key, lens), own)?;
            }
            if (own || archived && !withheld) && !reads.unpinned() {
                return Ok(Ok(Served {
                    cache: None,
                    complete: true,
                    local: true,
                    pins: true,
                }));
            }
            if let Some(refused) = self.refusal(watch) {
                return Ok(Err(refused));
            }
        }
        self.serve(watch, (bytes, value), reads, scoped, lens)
            .map(Ok)
    }

    /// Whether the device's own commit answers the run (docs/spec/queries/watches.yaml, Overlay,
    /// `OwnWrites`, Refused), and whether it read an archived row
    /// (docs/spec/mutations/revisions.yaml, Listed). Each row is asked of the store once, then
    /// again only once a write of this device reaches it, or while it is an edit.
    pub(super) fn own(
        &mut self,
        watch: Watch,
        reads: &Reads,
        (key, lens): (Option<&str>, &Lens<'_>),
    ) -> Result<(bool, bool), StorageError> {
        let store = Arc::clone(&self.store);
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
        let Inbox { moved, withheld } = std::mem::take(&mut view.inbox);
        let moved: Vec<_> = moved.into_iter().collect();
        let withheld: Vec<_> = withheld.into_iter().collect();
        view.edits.refresh(lens.partition, &moved);
        if let Some(Kept {
            entry,
            reading: Some(reading),
            ..
        }) = view.retained.as_mut()
        {
            reading.touch(entry, &store, (&moved, &withheld))?;
        }
        let (held, archived) = view.edits.read(&store, &reads.set.docs)?;
        // docs/spec/queries/watches.yaml, OwnWrites: a formed subscription the store holds no copy of
        let bare = match key {
            Some(key)
                if current.is_none() && refused.is_none() && (held == Hold::Edit || archived) =>
            {
                !kept(&store, view, key, spans)?
            }
            _ => false,
        };
        let mut own = match held {
            Hold::Edit => !bare,
            Hold::Applied(commit) => match (refused, current) {
                (Some(at), _) => at.is_some_and(|at| at < commit),
                (None, Some(key)) => kept(&store, view, key, spans)?,
                (None, None) => false,
            },
            Hold::Archived | Hold::Free => false,
        };
        let ranging: Vec<String> = match refused {
            Some(Some(at)) => {
                let tables = ranged(&reads.set);
                if !own && store.remote().settled().written(&tables, at)? {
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
