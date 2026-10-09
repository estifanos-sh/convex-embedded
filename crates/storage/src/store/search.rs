use std::cmp::Ordering;

use super::documents::TableRuntime;
use super::{FxHashMap, StorageError, Txn};
use crate::keyspace::search::{
    self, sort, Chosen, Entry, Hit, Ranked, Terms, Tiebreak, Totals, RESULTS, UNIQUE_TERMS,
};
use crate::store::Page;
use crate::types::{SearchRanked, SearchRow, SearchSpec};

/// The rows a mutation staged over the table, each in id order as the caller sends them: the rows
/// it wrote with their entries, and the ids it deleted.
struct Staged<'s> {
    rows: &'s [SearchRow],
    entries: Vec<Entry>,
    deleted: &'s [String],
}

impl Staged<'_> {
    fn holds(&self, id: &str) -> bool {
        self.rows
            .binary_search_by(|row| row.id.as_str().cmp(id))
            .is_ok()
            || self
                .deleted
                .binary_search_by(|held| held.as_str().cmp(id))
                .is_ok()
    }
}

/// Relevance order, as Convex's `PostingListMatch` sorts descending: the higher score first, then
/// the newer row, then the greater internal id.
fn rank(left: &Ranked, right: &Ranked) -> Ordering {
    right
        .1
        .total_cmp(&left.1)
        .then_with(|| right.2.total_cmp(&left.2))
        .then_with(|| Tiebreak::new(&right.0).cmp(&Tiebreak::new(&left.0)))
}

#[cold]
#[inline(never)]
fn unsatisfiable(what: &str, name: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("{what} {name}"))
}

impl Txn<'_> {
    /// `spec`'s results: the rows its terms match and its filters admit, ranked by BM25 over the
    /// index's rows with the mutation's staged rows laid over them, the first [`RESULTS`] of that
    /// order past `spec.after`, with the stored rows of the first `rows` of them and the merge
    /// fields `merge` discloses rendered. Ranking and rows are one read, so a row answers as it
    /// stood when it was scored.
    #[inline(never)]
    pub(super) fn search_read(
        &self,
        spec: &SearchSpec,
        rows: usize,
        merge: Option<&[String]>,
    ) -> Result<SearchRanked, StorageError> {
        let runtime = self.store().runtime(&spec.table)?;
        let layout = runtime
            .layout
            .search
            .iter()
            .find(|index| index.name == spec.index)
            .ok_or_else(|| unsatisfiable("unknown search index", &spec.index))?;
        let mut wanted = Vec::with_capacity(spec.filters.len());
        for (nth, field) in spec.filters.iter().enumerate() {
            let at = layout
                .filters
                .iter()
                .position(|held| held == field)
                .ok_or_else(|| unsatisfiable("no search filter field", field))?;
            let value = match &spec.filter_values {
                Some(value::Value::Object(values)) => values.get(format!("f{nth}").as_str()),
                _ => None,
            };
            wanted.push((at, search::filter_key(value)));
        }
        let mut entries = Vec::with_capacity(spec.staged.len());
        for row in &spec.staged {
            let value::Value::Object(fields) = &row.fields else {
                return Err(unsatisfiable("a staged document is not an object", &row.id));
            };
            entries.push(layout.entry(fields, row.creation_time));
        }
        let staged = Staged {
            rows: &spec.staged,
            entries,
            deleted: &spec.deleted,
        };
        let mut ranked =
            self.search_ranked(&runtime, &spec.index, &spec.query, &wanted, &staged)?;
        sort(&mut ranked, &mut rank);
        let capped = ranked.len() >= RESULTS;
        ranked.truncate(RESULTS);
        let start = spec.after.as_ref().map_or(0, |after| {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a cursor's score is an f32 score widened"
            )]
            let after: Ranked = (after.id.clone(), after.score as f32, after.creation_time);
            ranked.partition_point(|held| rank(held, &after) != Ordering::Greater)
        });
        let stored = ranked[start..]
            .iter()
            .take(rows)
            .filter(|(id, _, _)| !staged.holds(id))
            .map(|(id, _, time)| (id.clone(), *time))
            .collect::<Vec<_>>();
        let page = self.rows_read(&runtime, &stored, merge)?;
        let scores = ranked[start..]
            .iter()
            .map(|(_, score, _)| f64::from(*score))
            .collect();
        let times = ranked[start..].iter().map(|(_, _, time)| *time).collect();
        Ok(SearchRanked {
            ids: ranked.drain(start..).map(|(id, _, _)| id).collect(),
            scores,
            times,
            capped,
            version: self.version()?,
            page,
        })
    }

    /// The stored rows of `table` that `rows` names, read at the state a ranking under `version`
    /// read, or `None` once a commit has moved the store past it.
    #[inline(never)]
    pub(super) fn search_rows(
        &self,
        table: &str,
        rows: &[(String, f64)],
        version: i64,
        merge: Option<&[String]>,
    ) -> Result<Option<Page>, StorageError> {
        if self.version()? != version {
            return Ok(None);
        }
        let runtime = self.store().runtime(table)?;
        self.rows_read(&runtime, rows, merge).map(Some)
    }

    fn version(&self) -> Result<i64, StorageError> {
        Ok(i64::try_from(self.driver.version()?).unwrap_or(i64::MAX))
    }

    /// The stored rows `rows` names by id and creation time, in that order, with the merge fields
    /// `merge` discloses rendered.
    fn rows_read(
        &self,
        runtime: &TableRuntime,
        rows: &[(String, f64)],
        merge: Option<&[String]>,
    ) -> Result<Page, StorageError> {
        let mut kept = Vec::new();
        if !rows.is_empty() {
            let identity = self.identity_key.read();
            self.documents_run(runtime, &identity, &mut |documents| {
                kept = documents.found(rows)?;
                Ok(())
            })?;
        }
        kept.retain(|(_, doc)| doc.is_some());
        self.page_of(runtime, merge, &kept, None)
    }

    /// Every row the query matches, with its score: the index's postings of the terms it chooses
    /// beside the staged rows, over totals that count the staged rows in place of what they
    /// replace.
    #[inline(never)]
    fn search_ranked(
        &self,
        runtime: &TableRuntime,
        index: &str,
        query: &str,
        wanted: &[(usize, Vec<u8>)],
        staged: &Staged<'_>,
    ) -> Result<Vec<Ranked>, StorageError> {
        let terms = Terms::new(query);
        let excluded = |id: &str| staged.holds(id);
        let filters = wanted
            .iter()
            .enumerate()
            .filter(|(at, (field, key))| {
                !wanted[..*at]
                    .iter()
                    .any(|(other, held)| other == field && held == key)
            })
            .count();
        let mut chosen = Chosen::default();
        for term in &terms.exact {
            chosen.hits(term, true);
        }
        let mut totals = Totals::default();
        let mut expansions = Chosen::default();
        let identity = self.identity_key.read();
        self.documents_run(runtime, &identity, &mut |documents| {
            documents
                .search(index, &mut |search| {
                    totals = search.totals()?;
                    for row in staged
                        .rows
                        .iter()
                        .map(|row| row.id.as_str())
                        .chain(staged.deleted.iter().map(String::as_str))
                    {
                        if let Some(held) = search.head(row)? {
                            totals.remove(&held);
                        }
                    }
                    for term in &mut chosen.terms {
                        search.postings(&term.name, &excluded, &mut term.hits)?;
                    }
                    let bound = UNIQUE_TERMS.saturating_sub(filters);
                    expansions.terms = search.expansions(&terms, bound, &excluded)?;
                    // Each posting's row: its creation time, length and whether it passes the
                    // filters, read once however many of the chosen terms the row holds.
                    let mut heads: FxHashMap<String, (f64, u32, bool)> = FxHashMap::default();
                    for term in chosen.terms.iter_mut().chain(&mut expansions.terms) {
                        for hit in &mut term.hits {
                            let (creation_time, length, admitted) = if let Some(held) =
                                heads.get(&hit.id)
                            {
                                *held
                            } else {
                                let head = search.head(&hit.id)?.ok_or_else(|| {
                                    unsatisfiable("a posting has no head", &hit.id)
                                })?;
                                let read = (head.creation_time, head.length, head.admits(wanted));
                                heads.insert(hit.id.clone(), read);
                                read
                            };
                            hit.creation_time = creation_time;
                            hit.length = length;
                            hit.admitted = admitted;
                        }
                    }
                    Ok(())
                })
                .map(|_| ())
        })?;
        for (row, entry) in staged.rows.iter().zip(&staged.entries) {
            totals.add(&entry.head);
            for (term, frequency) in &entry.terms {
                let into = if chosen.scores(term) {
                    &mut chosen
                } else if terms.expands(term) {
                    &mut expansions
                } else {
                    continue;
                };
                into.hits(term, false).push(Hit {
                    id: row.id.clone(),
                    frequency: *frequency,
                    creation_time: entry.head.creation_time,
                    length: entry.head.length,
                    admitted: entry.head.admits(wanted),
                });
            }
        }
        chosen.terms.retain(|term| !term.hits.is_empty());
        // Convex keeps the spelled and filter terms, then the smallest prefixed terms to its cap.
        let needed = UNIQUE_TERMS.saturating_sub(chosen.terms.len() + filters);
        for term in expansions.terms.into_iter().take(needed) {
            *chosen.hits(&term.name, false) = term.hits;
        }
        if totals.rows == 0 {
            return Ok(Vec::new());
        }
        Ok(chosen.scored(totals))
    }

    /// Whether a search index searches `manifest`'s field, a collaborative text.
    pub(super) fn searched(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<bool, StorageError> {
        if manifest.kind != crate::types::MergeFieldKind::Text {
            return Ok(false);
        }
        Ok(self
            .store()
            .runtime(&manifest.table)?
            .layout
            .search
            .iter()
            .any(|index| index.merged && index.field == manifest.field))
    }

    /// Indexes a collaborative text field's new version in the search indexes over it, in the
    /// transaction that moves the field: by what its projection's update `changed`, or, for a text
    /// built whole, by its whole rendered text.
    pub(super) fn search_text(
        &self,
        manifest: &crate::types::MergeFieldManifest,
        doc: &crate::field::MergeField,
        changed: Option<&[(String, String)]>,
    ) -> Result<(), StorageError> {
        let runtime = self.store().runtime(&manifest.table)?;
        let text = match changed {
            Some(_) => None,
            None => Some(doc.with_materialized_engine(manifest.kind, |engine| {
                Ok(engine
                    .materialized()
                    .text_string(merge::protocol::Address::Root)
                    .unwrap_or_default())
            })?),
        };
        let identity = self.identity_key.read();
        self.documents_run(
            &runtime,
            &identity,
            &mut |documents| match (&text, changed) {
                (Some(text), _) => documents.search_text(&manifest.field, &manifest.row_id, text),
                (None, Some(changed)) => {
                    documents.search_edit(&manifest.field, &manifest.row_id, changed)
                }
                (None, None) => Ok(()),
            },
        )
    }
}
