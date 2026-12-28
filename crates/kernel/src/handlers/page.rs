//! docs/spec/runtime/dispatch.yaml, Cursored; docs/spec/queries/pagination.yaml, Paginated

use std::sync::Arc;

use storage::{Budget, ColValue, PageLimits, PlanAnswer, System, TableDef};
use value::{Tag, Value, Writer};

use super::cursor::{self, Answer, Cursor, Position};
use super::meter::Bounds;
use super::query::{Head, Source, key_in, order_fields};
use super::session::{Fault, Session, authored, given, invalid, page_fault};
use super::state::{Buffer, Call, Pins};
use super::tracker::ReadWindow;

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(super) struct Asked<'a> {
    cursor: Option<&'a str>,
    end_cursor: Option<&'a str>,
    pub(super) size: usize,
    rows: Option<usize>,
    bytes: Option<usize>,
}

impl Session<'_, '_> {
    /// docs/spec/runtime/dispatch.yaml, Cursored
    /// docs/spec/queries/pagination.yaml, Paginated
    #[inline(never)]
    pub(super) fn page(
        &mut self,
        argument: &Value,
    ) -> Result<(Vec<u8>, Option<runtime::Handed>), Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("page");
        let arguments =
            |reason: String| invalid(&format!("Invalid arguments for `queryPage`: {reason}"));
        for name in ["cursor", "endCursor"] {
            if let Some(held) = given(argument, name).filter(|held| held.as_str().is_none()) {
                return Err(arguments(format!(
                    "invalid type: {}, expected a string",
                    unexpected(held)
                )));
            }
        }
        let size = match argument.get("pageSize") {
            Some(Value::Float64(size)) if *size < 0.0 => {
                return Err(invalid(&format!(
                    "`options.numItems` must be a positive number. Received `{}`.",
                    storage::json::numeral(*size)
                )));
            }
            None => {
                return Err(invalid(
                    "`options.numItems` must be a positive number. Received `undefined`.",
                ));
            }
            held => sized(held)
                .map_err(arguments)?
                .ok_or_else(|| arguments("invalid type: null, expected usize".to_owned()))?,
        };
        let rows_read = sized(argument.get("maximumRowsRead")).map_err(arguments)?;
        let bytes_read = sized(argument.get("maximumBytesRead")).map_err(arguments)?;
        let query = argument
            .get("query")
            .ok_or_else(|| invalid("a page names its query"))?;
        let mut stream = self.source(query)?;
        if size == 0 {
            return Err(invalid("Must request at least 1 document while paginating"));
        }
        if size > self.state.meter.bounds().documents {
            return Err(invalid(&format!("Requested too many items: {size}")));
        }
        if rows_read == Some(0) || bytes_read == Some(0) {
            return Err(invalid(
                "maximumRowsRead and maximumBytesRead must be greater than 0",
            ));
        }
        self.state.paginate()?;
        let asked = Asked {
            cursor: given(argument, "cursor").and_then(Value::as_str),
            end_cursor: given(argument, "endCursor").and_then(Value::as_str),
            size,
            rows: rows_read,
            bytes: bytes_read,
        };
        match stream.source.ranked() {
            Some(search) => search.page(self, &mut stream.head, &asked),
            None => self.page_rows(&stream.head, &*stream.source, &asked),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored
    /// docs/spec/queries/pagination.yaml, Paginated
    #[expect(
        clippy::too_many_lines,
        reason = "docs/spec/queries/pagination.yaml, Paginated"
    )]
    pub(super) fn page_rows(
        &mut self,
        head: &Head,
        source: &dyn Source,
        asked: &Asked<'_>,
    ) -> Result<(Vec<u8>, Option<runtime::Handed>), Fault> {
        let &Asked {
            size,
            rows: rows_read,
            bytes: bytes_read,
            ..
        } = asked;
        // docs/spec/queries/pagination.yaml, Split
        let pins = self.pins();
        let mut answer = Self::opened_answer(head, source, asked, &pins)?;
        let selection = head.selection(source.index());
        let fields = order_fields(selection.fields());
        let equal = selection.equal();
        // docs/spec/runtime/dispatch.yaml, Copied
        answer.name(&fields, &equal);
        // docs/spec/sync/pages.yaml, Stand
        let empty = match (&answer.start, &answer.end) {
            _ if head.exhausted => Some(true),
            (Some(Cursor::End { .. }), _) => Some(true),
            (Some(Cursor::Unplaced { .. }), _)
            | (
                _,
                Some((
                    _,
                    Cursor::SealedStart { .. } | Cursor::Unplaced { .. } | Cursor::Copied { .. },
                )),
            ) => Some(false),
            _ => None,
        };
        if let Some(done) = empty {
            let stays = answer.continued(None);
            return Ok(page_answer(&Buffer::default(), done, &stays, None, None));
        }
        let after = self.stood(&head.def, answer.start.as_ref(), &fields)?;
        let ending = answer.end.as_ref().map(|(_, end)| end);
        let end_key = self.stood(&head.def, ending, &fields)?;
        // docs/spec/runtime/dispatch.yaml, Tracked
        let system = System::decode(&head.def.name);
        if let Some(system) = system {
            self.state.reads.tracker.table(system.key());
        }
        let pinned = answer.end.is_some();
        let limit = head.limit.unwrap_or(usize::MAX);
        let take = if pinned { limit } else { size.min(limit) };
        let proves = self.meet(&head.def, pinned && head.limit.is_none())?;
        let mut plan = self.plan_of(&head.def, &selection, after.clone(), take)?;
        let (rows, bytes) = self.state.meter.paged_residual();
        plan.budget = Budget { rows, bytes };
        plan.page = Some(PageLimits {
            rows: rows_read,
            bytes: bytes_read,
            pinned,
        });
        plan.end.clone_from(&end_key);
        let mut read = PlanAnswer {
            exhausted: true,
            ..PlanAnswer::default()
        };
        let mut rows = Buffer::default();
        let mut last_key = None;
        if head.limit != Some(0) {
            #[cfg(feature = "counters")]
            let _read = storage::Phase::enter("page plan read");
            let answered = self.planned(&plan, self.state.log.mark());
            read = answered.map_err(|error| self.unread(&head.def, error))?;
            self.state
                .meter
                .paged(&head.def.name, read.read, read.bytes)
                .map_err(authored)?;
            self.disclosed(&head.def, &read.disclosed, &mut read.unnamed);
            last_key = read
                .rows
                .iter()
                .last()
                .filter(|_| !read.cut)
                .map(|row| key_in(row.bytes, &fields))
                .transpose()
                .map_err(|refusal| page_fault(&refusal))?;
            rows = self.read_rows(&head.def, std::mem::take(&mut read.rows))?;
        }
        if read.exhausted {
            let interval = selection.between(after.as_ref(), None);
            self.state
                .meter
                .range(selection.table, selection.index_name(), &interval)
                .map_err(authored)?;
            self.walk(
                head,
                &selection,
                &interval,
                (!read.cut).then_some(&interval),
                proves,
            );
        }
        // docs/spec/queries/pagination.yaml, Reached
        let reached = end_key.or_else(|| read.last.clone().filter(|_| !read.exhausted));
        if system.is_none() {
            self.state.reads.tracker.range(ReadWindow {
                table: selection.table.to_owned(),
                index: selection.index_name().to_owned(),
                fields: fields.clone(),
                range: selection.between(after.as_ref(), reached),
                r#match: selection.matching(),
            });
        }
        let kept = if read.cut { read.last } else { last_key };
        let continue_cursor = answer.continued(
            kept.filter(|_| !read.exhausted)
                .map(|key| placed(&fields, key)),
        );
        let status = split_status(
            (rows_read, bytes_read),
            self.state.meter.bounds(),
            read.cut,
            (read.read, read.scanned),
            rows.len(),
        );
        // docs/spec/sync/pages.yaml, Sealed; docs/spec/queries/pagination.yaml, Split
        let (split, status) = if self.state.device() {
            let split = read.middle.map(|key| {
                Cursor::At {
                    scope: answer.scope.clone(),
                    key: placed(&fields, key),
                    sealed: None,
                }
                .encode()
            });
            (split, status)
        } else {
            let split = (pins.split.cursor.as_deref())
                .and_then(|split| split_at(split, &answer.scope, &fields, &equal));
            (
                split,
                if read.cut {
                    status
                } else {
                    pins.split.status.as_deref()
                },
            )
        };
        #[cfg(feature = "counters")]
        let _answer = storage::Phase::enter("page answer");
        Ok(page_answer(
            &rows,
            answer.is_done(read.exhausted),
            &continue_cursor,
            split.as_deref(),
            status,
        ))
    }

    /// docs/spec/runtime/dispatch.yaml, Pinned
    pub(super) fn pins(&self) -> Pins {
        match &self.state.call {
            Call::Query(pins) => pins.clone(),
            Call::Mutation(_) | Call::Action => Pins::default(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Cursored; docs/spec/queries/pagination.yaml, Scoped
    pub(super) fn opened_answer(
        head: &Head,
        source: &dyn Source,
        asked: &Asked<'_>,
        pins: &Pins,
    ) -> Result<Answer, Fault> {
        let mut read = String::from("{\"table\":");
        storage::json::write_text(&head.def.name, &mut read);
        source.sign(head, &mut read);
        Answer::open(
            asked.cursor,
            asked.end_cursor,
            cursor::scope("query", &read),
            &pins.ends,
        )
        .map_err(|message| invalid(&message))
    }

    /// docs/spec/sync/pages.yaml, Stand
    fn stood(
        &mut self,
        def: &Arc<TableDef>,
        cursor: Option<&Cursor>,
        fields: &[String],
    ) -> Result<Option<Vec<ColValue>>, Fault> {
        let Some(Cursor::At { key, .. }) = cursor else {
            return Ok(None);
        };
        self.standing(def, key, fields).map(Some)
    }

    /// docs/spec/sync/pages.yaml, Stand
    fn standing(
        &mut self,
        def: &Arc<TableDef>,
        position: &Position,
        fields: &[String],
    ) -> Result<Vec<ColValue>, Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("page standing");
        let key: Vec<ColValue> = position.iter().map(|(_, col)| col.clone()).collect();
        let Some(ColValue::Text(row_id)) = key.last() else {
            return Ok(key);
        };
        if System::decode(&def.name).is_some() {
            return Ok(key);
        }
        let filed = match value::RowId::decode(row_id) {
            Some(row) => self.mapped(&def.name, row)?,
            None => None,
        };
        let store = self.env.store;
        let row_id = filed.as_deref().unwrap_or(row_id);
        let Some((row, _)) =
            super::ids::at(store, &def.name, row_id, |doc| store.documents().row(doc))
                .map_err(|error| self.unread(def, error))?
        else {
            return Ok(key);
        };
        let current = key_in(&row, fields).map_err(|refusal| page_fault(&refusal))?;
        let encoded = |col: &ColValue| {
            let mut out = Vec::new();
            col.write_key(&mut out);
            out
        };
        let stands = fields.iter().enumerate().all(|(at, field)| {
            matches!(field.as_str(), "_creationTime" | "_id")
                || current.get(at).map(encoded) == key.get(at).map(encoded)
        });
        Ok(if stands { current } else { key })
    }
}

/// docs/spec/runtime/dispatch.yaml, Cursored
fn placed(fields: &[String], key: Vec<ColValue>) -> Position {
    key.into_iter()
        .enumerate()
        .map(|(at, col)| (fields.get(at).cloned().unwrap_or_default(), col))
        .collect()
}

/// docs/spec/sync/pages.yaml, Stand, Sealed
fn split_at(split: &str, scope: &str, fields: &[String], equal: &[ColValue]) -> Option<String> {
    let (sealed, key) = cursor::hosted(split)?;
    let cursor = match key {
        Some(key) => {
            let mut values = equal.to_vec();
            cursor::stands(key, &mut values)?;
            if values.len() != fields.len() {
                return None;
            }
            Cursor::At {
                scope: scope.to_owned(),
                key: placed(fields, values),
                sealed: Some(sealed),
            }
        }
        None => Cursor::Unplaced {
            scope: Some(scope.to_owned()),
            sealed,
        },
    };
    Some(cursor.encode())
}

/// docs/spec/runtime/dispatch.yaml, Cursored
const SOFT_PAGE_ROWS: usize = 6_144;

/// docs/spec/runtime/dispatch.yaml, Cursored
fn split_status(
    (rows_limit, bytes_limit): (Option<usize>, Option<usize>),
    bounds: &Bounds,
    cut: bool,
    (rows, bytes): (usize, usize),
    returned: usize,
) -> Option<&'static str> {
    let limit = |limit: Option<usize>, cap: usize| limit.unwrap_or(usize::MAX).min(cap);
    let past = |used: usize, limit: usize| used.saturating_mul(4) > limit.saturating_mul(3);
    let recommended = past(rows, limit(rows_limit, bounds.documents))
        || past(bytes, limit(bytes_limit, bounds.bytes))
        || returned > SOFT_PAGE_ROWS;
    match (cut, recommended) {
        (true, _) => Some("SplitRequired"),
        (false, true) => Some("SplitRecommended"),
        (false, false) => None,
    }
}

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(super) fn page_answer(
    rows: &Buffer,
    done: bool,
    continue_cursor: &str,
    split: Option<&str>,
    status: Option<&str>,
) -> (Vec<u8>, Option<runtime::Handed>) {
    let text = |out: &mut Writer, text: Option<&str>| match text {
        Some(text) => {
            out.byte(Tag::STRING);
            out.str(text);
        }
        None => out.byte(Tag::NULL),
    };
    let write = |out: &mut Writer| {
        out.byte(Tag::OBJECT);
        out.count(5);
        out.str("continueCursor");
        text(out, Some(continue_cursor));
        out.str("isDone");
        out.byte(if done { Tag::TRUE } else { Tag::FALSE });
        out.str("page");
        rows.write_rows(out);
        out.str("pageStatus");
        text(out, status);
        out.str("splitCursor");
        text(out, split);
    };
    (measured(&write), rows.handing())
}

/// docs/spec/runtime/dispatch.yaml, Cursored
pub(super) fn measured(write: &dyn Fn(&mut Writer)) -> Vec<u8> {
    let mut measure = Writer::measure();
    write(&mut measure);
    let mut out = Writer::with_capacity(measure.size());
    write(&mut out);
    out.finish()
}

/// docs/spec/runtime/dispatch.yaml, Cursored
fn sized(held: Option<&Value>) -> Result<Option<usize>, String> {
    match held {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Float64(size)) if !size.is_finite() => Ok(None),
        Some(Value::Float64(size)) if size.fract() == 0.0 && *size < 0.0 => Err(format!(
            "invalid value: {}, expected usize",
            unexpected(&Value::Float64(*size))
        )),
        Some(Value::Float64(size)) if size.fract() == 0.0 => Ok(Some(*size as usize)),
        Some(Value::Int64(size)) => usize::try_from(*size)
            .map(Some)
            .map_err(|_| format!("invalid value: integer `{size}`, expected usize")),
        Some(other) => Err(format!(
            "invalid type: {}, expected usize",
            unexpected(other)
        )),
    }
}

/// docs/spec/runtime/dispatch.yaml, Cursored
#[cold]
#[optimize(size)]
#[inline(never)]
fn unexpected(held: &Value) -> String {
    match held {
        Value::Null => "null".to_owned(),
        Value::Float64(number) if number.fract() == 0.0 => format!("integer `{number}`"),
        Value::Float64(number) => format!("floating point `{number}`"),
        Value::Int64(number) => format!("integer `{number}`"),
        Value::Boolean(flag) => format!("boolean `{flag}`"),
        Value::String(text) => format!("string \"{text}\""),
        Value::Array(_) => "sequence".to_owned(),
        Value::Object(_) | Value::Bytes(_) | Value::CommitTs => "map".to_owned(),
    }
}
