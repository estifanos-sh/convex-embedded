//! docs/spec/runtime/dispatch.yaml, Searched

use rustc_hash::FxHashMap;
use storage::SearchSpec;
use storage::{ColValue, TableDef};
use value::{Limits, Object, Value};

use super::cursor::{Cursor, Position};
use super::page::{Asked, page_answer};
use super::query::{Head, Source};
use super::session::{Fault, Session, authored, invalid, page_fault, text};
use super::state::Buffer;

/// docs/spec/runtime/dispatch.yaml, Searched
type Ranked<'r> = (Object, Option<&'r [u8]>);

/// docs/spec/runtime/dispatch.yaml, Searched
pub(super) struct Search {
    index: String,
    query: String,
    filters: Vec<(String, Value)>,
    /// docs/spec/search/rank.yaml, Candidates
    after: Option<storage::SearchHit>,
    /// docs/spec/search/rank.yaml, Cursor; docs/spec/queries/pagination.yaml, Pass
    until: Option<storage::SearchHit>,
    /// docs/spec/search/rank.yaml, Candidates
    resumed: bool,
    /// docs/spec/runtime/dispatch.yaml, Searched
    inputs: Option<SearchInputs>,
}

/// docs/spec/runtime/dispatch.yaml, Searched
struct SearchInputs {
    filters: Vec<String>,
    values: Vec<u8>,
    staged: Vec<(String, f64, Vec<u8>)>,
    deleted: Vec<String>,
}

impl Search {
    /// docs/spec/search/rank.yaml, Match
    pub(super) fn decode(def: &TableDef, index: &str, source: &Value) -> Result<Self, Fault> {
        if !def.search_indexes.iter().any(|held| held.name == index) {
            return Err(invalid(&format!("Index {}.{index} not found.", def.name)));
        }
        let mut search = Self {
            index: index.to_owned(),
            query: String::new(),
            filters: Vec::new(),
            after: None,
            until: None,
            resumed: false,
            inputs: None,
        };
        for filter in source
            .get("filters")
            .and_then(Value::as_array)
            .unwrap_or(&[])
        {
            match text(filter, "type") {
                Some("Search") => text(filter, "value")
                    .unwrap_or("")
                    .clone_into(&mut search.query),
                _ => search.filters.push((
                    text(filter, "fieldPath").unwrap_or("").to_owned(),
                    filter.get("value").cloned().unwrap_or(Value::Null),
                )),
            }
        }
        if search.filters.len() > Limits::SEARCH_FILTERS {
            return Err(invalid(&format!(
                "a search query takes at most {} filter expressions",
                Limits::SEARCH_FILTERS
            )));
        }
        Ok(search)
    }
}

impl Source for Search {
    /// docs/spec/runtime/dispatch.yaml, Cursored
    fn sign(&self, _: &Head, out: &mut String) {
        out.push_str(",\"search\":");
        storage::json::write_text(&self.index, out);
        out.push_str(",\"query\":");
        storage::json::write_text(&self.query, out);
        out.push_str(",\"filters\":[");
        for (at, (field, held)) in self.filters.iter().enumerate() {
            out.push_str(if at == 0 { "[" } else { ",[" });
            storage::json::write_text(field, out);
            out.push_str(",[");
            storage::json::write(held, out);
            out.push_str("]]");
        }
        out.push_str("]}");
    }

    /// docs/spec/runtime/dispatch.yaml, Searched; docs/spec/search/consistency.yaml, Watch
    fn fetch(&mut self, session: &mut Session<'_, '_>, head: &mut Head) -> Result<(), Fault> {
        let limit = head.limit.unwrap_or(usize::MAX);
        let want = head
            .hint
            .min(limit.saturating_sub(head.emitted))
            .clamp(1, Limits::SEARCH_RESULTS);
        let mut inputs = match self.inputs.take() {
            Some(inputs) => inputs,
            None => session.search_inputs(&head.def.name, &self.filters)?,
        };
        let spec = SearchSpec {
            table: head.def.name.clone(),
            index: self.index.clone(),
            query: self.query.clone(),
            filters: std::mem::take(&mut inputs.filters),
            filter_values: Some(&inputs.values),
            staged: inputs
                .staged
                .iter()
                .map(|(id, time, bytes)| storage::SearchRow {
                    id: id.clone(),
                    creation_time: *time,
                    fields: bytes,
                })
                .collect(),
            deleted: std::mem::take(&mut inputs.deleted),
            after: self.after.take(),
            until: self.until.clone(),
        };
        let ranked = session
            .env
            .store
            .documents()
            .search(&spec, want)
            .map_err(authored)?;
        let stood = spec.after;
        inputs.filters = spec.filters;
        inputs.deleted = spec.deleted;
        session.state.reads.tracker.table(&head.def.name);
        let rows = Session::ranked_rows(&ranked, &inputs.staged, want)?;
        self.inputs = Some(inputs);
        self.after = want
            .min(ranked.hits.len())
            .checked_sub(1)
            .and_then(|last| ranked.hits.get(last))
            .cloned()
            .or(stood);
        let mut kept = Buffer::default();
        for (document, bytes) in rows {
            let size = session.measure(&head.def, &document)?;
            let id = document.get("_id").and_then(Value::as_str).unwrap_or("");
            session
                .state
                .meter
                .point(&head.def.name, id)
                .map_err(authored)?;
            session
                .state
                .meter
                .read(&head.def.name, size)
                .map_err(authored)?;
            session.state.reads.tracker.doc(&head.def.name, id);
            let passes = head
                .filters
                .iter()
                .all(|filter| filter.passes(&document).unwrap_or(false));
            match (passes, bytes) {
                (false, _) => {}
                (true, Some(bytes)) => kept.row(bytes),
                (true, None) => kept.row(&Value::Object(document).encode()),
            }
        }
        Session::hand(&head.def, &mut kept)?;
        session.place(&head.def.name, &kept)?;
        head.emitted += kept.len();
        head.buffer.append(kept);
        let ended = ranked.hits.len() <= want;
        let full = head.emitted >= limit;
        // docs/spec/search/rank.yaml, Candidates
        if ended && ranked.capped && !self.resumed && !full {
            return Err(scanned_too_many());
        }
        head.exhausted |= ended || full;
        head.hint = head.hint.saturating_mul(2);
        Ok(())
    }

    fn ranked(&mut self) -> Option<&mut Search> {
        Some(self)
    }
}

impl Search {
    /// docs/spec/queries/pagination.yaml, Paginated
    pub(super) fn page(
        &mut self,
        session: &mut Session<'_, '_>,
        head: &mut Head,
        asked: &Asked<'_>,
    ) -> Result<(Vec<u8>, Option<runtime::Handed>), Fault> {
        let size = asked.size;
        let answer = Session::opened_answer(head, self, asked, &session.pins())?;
        if matches!(answer.start, Some(Cursor::End { .. })) {
            let stays = answer.continued(None);
            return Ok(page_answer(&Buffer::default(), true, &stays, None, None));
        }
        // docs/spec/search/rank.yaml, Cursor
        let hit = |cursor: Option<&Cursor>| match cursor {
            Some(Cursor::At { key, .. }) => stand(key)
                .map(Some)
                .ok_or_else(|| invalid("Failed to parse cursor")),
            _ => Ok(None),
        };
        let after = hit(answer.start.as_ref())?;
        self.until = hit(answer.end.as_ref().map(|(_, end)| end))?;
        // docs/spec/search/rank.yaml, Candidates
        self.resumed = after.is_some();
        self.after = after;
        // docs/spec/queries/pagination.yaml, Pass
        let pinned = answer.end.is_some();
        if !pinned {
            head.limit = Some(head.limit.unwrap_or(usize::MAX).min(size));
        }
        head.hint = usize::MAX;
        while !head.exhausted && head.limit != Some(0) {
            #[cfg(feature = "counters")]
            let _phase = storage::Phase::enter("page fetch");
            self.fetch(session, head)?;
        }
        let exhausted = pinned || head.buffer.len() < size;
        let last = self.after.as_ref().filter(|_| !exhausted);
        let continue_cursor = answer.continued(last.map(|last| {
            vec![
                ("$score".to_owned(), ColValue::Real(f64::from(last.score))),
                (
                    "_creationTime".to_owned(),
                    ColValue::Real(last.creation_time),
                ),
                ("_id".to_owned(), ColValue::Text(last.id.clone())),
            ]
        }));
        Ok(page_answer(
            &head.buffer,
            answer.is_done(exhausted),
            &continue_cursor,
            None,
            None,
        ))
    }
}

impl Session<'_, '_> {
    /// docs/spec/runtime/dispatch.yaml, Searched
    fn ranked_rows<'r>(
        ranked: &'r storage::SearchRanked,
        staged: &[(String, f64, Vec<u8>)],
        want: usize,
    ) -> Result<Vec<Ranked<'r>>, Fault> {
        let mut stored = ranked.rows.iter();
        let mut overlay: FxHashMap<&str, (f64, &[u8])> = staged
            .iter()
            .map(|(id, time, bytes)| (id.as_str(), (*time, bytes.as_slice())))
            .collect();
        let mut rows = Vec::new();
        for hit in ranked.hits.iter().take(want) {
            if let Some((time, bytes)) = overlay.remove(hit.id.as_str())
                && let Ok(Value::Object(mut fields)) = Value::decode(bytes)
            {
                fields.insert("_id", Value::String(hit.id.clone()));
                fields.insert("_creationTime", Value::Float64(time));
                rows.push((fields, None));
                continue;
            }
            let Some(document) = stored.next() else {
                continue;
            };
            let Value::Object(fields) =
                Value::decode(document.bytes).map_err(|refusal| page_fault(&refusal))?
            else {
                return Err(page_fault(
                    &value::Reader::new(document.bytes).refusal_at(0, "a document"),
                ));
            };
            rows.push((fields, Some(document.bytes)));
        }
        Ok(rows)
    }

    /// docs/spec/runtime/dispatch.yaml, Searched
    fn search_inputs(
        &self,
        table: &str,
        filters: &[(String, Value)],
    ) -> Result<SearchInputs, Fault> {
        let values: Object = filters
            .iter()
            .enumerate()
            .map(|(at, (_, held))| (format!("f{at}"), held.clone()))
            .collect();
        let mut inputs = SearchInputs {
            filters: filters.iter().map(|(field, _)| field.clone()).collect(),
            values: Value::Object(values).encode(),
            staged: Vec::new(),
            deleted: Vec::new(),
        };
        if self.writing() {
            let overlay = self
                .env
                .store
                .writes()
                .run()
                .overlay(table)
                .map_err(authored)?;
            inputs.staged = overlay
                .rows
                .into_iter()
                .map(|row| {
                    let fields = Value::Object(row.fields).encode();
                    (row.id, row.creation_time, fields)
                })
                .collect();
            inputs.deleted = overlay.deleted;
            inputs.staged.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            inputs.deleted.sort_unstable();
        }
        Ok(inputs)
    }
}

/// docs/spec/search/rank.yaml, Candidates
#[cold]
#[optimize(size)]
#[inline(never)]
fn scanned_too_many() -> Fault {
    invalid(&format!(
        "Search query scanned too many documents (fetched {}). Consider using a smaller limit, paginating the query, or using a filter field to limit the number of documents pulled from the search index.",
        Limits::SEARCH_RESULTS
    ))
}

/// docs/spec/search/rank.yaml, Cursor
#[expect(
    clippy::cast_possible_truncation,
    reason = "docs/spec/runtime/dispatch.yaml, Cursored"
)]
fn stand(key: &Position) -> Option<storage::SearchHit> {
    match key.as_slice() {
        [
            (_, ColValue::Real(score)),
            (_, ColValue::Real(creation_time)),
            (_, ColValue::Text(id)),
        ] => Some(storage::SearchHit {
            id: id.clone(),
            score: *score as f32,
            creation_time: *creation_time,
        }),
        _ => None,
    }
}
