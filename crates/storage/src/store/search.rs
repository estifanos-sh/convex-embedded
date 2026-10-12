use std::cmp::Ordering;

use super::documents::TableRuntime;
use super::{StorageError, Txn};
use std::collections::BTreeMap;

use crate::keyspace::search::{
    self, rank, sort, Entry, Ranked, Ranking, Terms, Weight, UNIQUE_TERMS,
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

#[cold]
#[inline(never)]
fn unsatisfiable(what: &str, name: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("{what} {name}"))
}

impl Txn<'_> {
    /// `spec`'s results: the rows its terms match and its filters admit, ranked by BM25 over the
    /// index's rows with the mutation's staged rows laid over them, the first [`value::Limits::SEARCH_RESULTS`] of that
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
        // Only the first `SEARCH_RESULTS` are ever answered: the ranking keeps no more while it scores.
        let (mut ranked, offered) =
            self.search_ranked(&runtime, &spec.index, &spec.query, &wanted, &staged)?;
        let capped = offered >= value::Limits::SEARCH_RESULTS;
        sort(&mut ranked, &mut rank);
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

    /// The stored rows of `table` that `rows` names by id and creation time, in that order, with
    /// the merge fields `merge` names rendered; a row gone since is left out.
    pub(super) fn doc_rows(
        &self,
        table: &str,
        rows: &[(String, f64)],
        merge: &[String],
    ) -> Result<Page, StorageError> {
        let runtime = self.store().runtime(table)?;
        self.rows_read(&runtime, rows, Some(merge))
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
        let mut kept = crate::keyspace::documents::Found::default();
        if !rows.is_empty() {
            let identity = self.identity_key.read();
            self.documents_run(runtime, &identity, &mut |documents| {
                kept = documents.found(rows)?;
                Ok(())
            })?;
        }
        kept.hits.retain(|(_, body)| body.is_some());
        self.page_of(runtime, merge, &kept, kept.hits.len(), None)
    }

    /// Every row the query matches, with its score: the index's postings of the terms it chooses
    /// beside the staged rows, over totals that count the staged rows in place of what they
    /// replace. The terms are chosen first, by name; then each is read and folded into the
    /// ranking in byte order, so the query holds one term's postings at a time.
    #[inline(never)]
    fn search_ranked(
        &self,
        runtime: &TableRuntime,
        index: &str,
        query: &str,
        wanted: &[(usize, Vec<u8>)],
        staged: &Staged<'_>,
    ) -> Result<(Vec<Ranked>, usize), StorageError> {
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
        // The staged rows' frequency of every term the query may score, by term.
        let mut staged_terms: BTreeMap<&str, usize> = BTreeMap::new();
        let mut totals_staged = Vec::with_capacity(staged.entries.len());
        for entry in &staged.entries {
            totals_staged.push(&entry.head);
            for (term, _) in &entry.terms {
                if terms.exact(term) || terms.expands(term) {
                    *staged_terms.entry(term.as_str()).or_default() += 1;
                }
            }
        }
        let mut ranking = Ranking::default();
        let mut scored: Vec<(String, Weight)> = Vec::new();
        let mut empty = false;
        let identity = self.identity_key.read();
        self.documents_run(runtime, &identity, &mut |documents| {
            documents
                .search(index, &mut |search| {
                    let mut totals = search.totals()?;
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
                    for head in &totals_staged {
                        totals.add(head);
                    }
                    if totals.rows == 0 {
                        empty = true;
                        return Ok(());
                    }
                    // Convex keeps the spelled and filter terms, then the smallest prefixed
                    // terms to its cap.
                    let mut chosen = Vec::new();
                    for term in &terms.exact {
                        if staged_terms.contains_key(term.as_str())
                            || search.holds(term, &excluded)?
                        {
                            chosen.push((term.clone(), true));
                        }
                    }
                    let bound = UNIQUE_TERMS.saturating_sub(filters);
                    let needed = UNIQUE_TERMS.saturating_sub(chosen.len() + filters);
                    let mut expanding = search.expansions(&terms, bound, &excluded)?;
                    expanding.extend(
                        staged_terms
                            .keys()
                            .filter(|term| terms.expands(term))
                            .map(|term| (*term).to_owned()),
                    );
                    expanding.sort_unstable();
                    expanding.dedup();
                    chosen.extend(expanding.into_iter().take(needed).map(|term| (term, false)));
                    chosen.sort_unstable();
                    for (term, exact) in chosen {
                        let frequency = search.frequency(&term, &excluded)?.saturating_add(
                            u64::try_from(staged_terms.get(term.as_str()).copied().unwrap_or(0))
                                .unwrap_or(u64::MAX),
                        );
                        scored.push((term, Weight::new(totals, exact, frequency)));
                    }
                    merged(search, &scored, &excluded, wanted, &mut ranking)
                })
                .map(|_| ())
        })?;
        if empty {
            return Ok((Vec::new(), 0));
        }
        staged_offer(staged, &scored, wanted, &mut ranking);
        Ok(ranking.ranked())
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

    /// Indexes a searched root text whole from its rendered copy: what a row written into a
    /// generation whose field's projection is already in place reads for its terms.
    pub(super) fn search_rendered(
        &self,
        manifest: &crate::types::MergeFieldManifest,
    ) -> Result<(), StorageError> {
        if !self.searched(manifest)?
            || self
                .merge_projection_root(manifest, super::projection::Projected::Root)?
                .is_none()
        {
            return Ok(());
        }
        let value::Value::String(text) = self.merge_projection_value(manifest, None)? else {
            return Ok(());
        };
        let runtime = self.store().runtime(&manifest.table)?;
        let identity = self.identity_key.read();
        self.documents_run(&runtime, &identity, &mut |documents| {
            documents.search_text(&manifest.field, &manifest.row_id, &text)
        })
    }
}

/// Scores every stored row the `scored` terms' postings hold, document at a time: the terms'
/// postings merged in row order, each row's head read once and its score summed over its terms in
/// byte order, as Tantivy's sum adds it, and offered to `ranking`, which keeps its best.
fn merged(
    search: &mut search::Search<'_, '_>,
    scored: &[(String, Weight)],
    excluded: &dyn Fn(&str) -> bool,
    wanted: &[(usize, Vec<u8>)],
    ranking: &mut Ranking,
) -> Result<(), StorageError> {
    let mut cursors = scored
        .iter()
        .map(|(term, _)| search.cursor(term))
        .collect::<Vec<_>>();
    let mut heads = Vec::with_capacity(cursors.len());
    for cursor in &mut cursors {
        heads.push(search.next(cursor, excluded)?);
    }
    while let Some(row) = heads
        .iter()
        .filter_map(|head| head.as_ref().map(|(row, _)| row))
        .min()
        .cloned()
    {
        let mut id = None;
        let mut frequencies = Vec::new();
        for (at, head) in heads.iter_mut().enumerate() {
            if head.as_ref().is_some_and(|(held, _)| *held == row) {
                if let Some((_, hit)) = head.take() {
                    frequencies.push((at, hit.frequency));
                    id = Some(hit.id);
                }
                if let Some(cursor) = cursors.get_mut(at) {
                    *head = search.next(cursor, excluded)?;
                }
            }
        }
        let Some(id) = id else { break };
        let head = search
            .head(&id)?
            .ok_or_else(|| unsatisfiable("a posting has no head", &id))?;
        if !head.admits(wanted) {
            continue;
        }
        let mut score: Option<f32> = None;
        for (at, frequency) in frequencies {
            if let Some((_, weight)) = scored.get(at) {
                let part = weight.part(head.length, frequency);
                score = Some(score.map_or(part, |score| score + part));
            }
        }
        if let Some(score) = score {
            ranking.offer((id, score, head.creation_time));
        }
    }
    Ok(())
}

/// Scores the staged rows, which no posting holds, over the same terms in the same order, and
/// offers each to `ranking`.
fn staged_offer(
    staged: &Staged<'_>,
    scored: &[(String, Weight)],
    wanted: &[(usize, Vec<u8>)],
    ranking: &mut Ranking,
) {
    for (row, entry) in staged.rows.iter().zip(&staged.entries) {
        if !entry.head.admits(wanted) {
            continue;
        }
        let held = entry
            .terms
            .iter()
            .map(|(term, frequency)| (term.as_str(), *frequency))
            .collect::<rustc_hash::FxHashMap<_, _>>();
        let mut score: Option<f32> = None;
        for (term, weight) in scored {
            if let Some(frequency) = held.get(term.as_str()) {
                let part = weight.part(entry.head.length, *frequency);
                score = Some(score.map_or(part, |score| score + part));
            }
        }
        if let Some(score) = score {
            ranking.offer((row.id.clone(), score, entry.head.creation_time));
        }
    }
}
