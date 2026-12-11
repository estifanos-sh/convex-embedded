use super::documents::TableRuntime;
use super::{Built, StorageError, Txn};
use std::collections::BTreeMap;

use crate::data::Sink;
use crate::keyspace::search::{
    self, Entry, Podium, Ranked, Terms, Totals, UNIQUE_TERMS, Weight, rank, sort,
};
use crate::objects::Objects;
use crate::types::{SearchHit, SearchRanked, SearchRow, SearchSpec};
use std::cmp::Ordering;

/// The rows a mutation staged over the table, each in id order as the caller sends them: the rows
/// it wrote with their entries, and the ids it deleted.
struct Staged<'s> {
    rows: &'s [SearchRow<'s>],
    entries: Vec<Entry>,
    deleted: &'s [String],
}

/// Rows a mutation's staged writes replace, each by its number, with the terms an index holds of
/// it, in the order of their numbers.
type Replaced = Vec<crate::keyspace::documents::Indexed>;

impl Staged<'_> {
    /// Each row the store holds that the staged ones replace or delete, with the terms the index
    /// `name` holds of it.
    fn replacing(
        &self,
        documents: &mut crate::keyspace::documents::Documents<'_, '_>,
        name: &str,
    ) -> Result<Replaced, StorageError> {
        let mut out = Vec::with_capacity(self.rows.len() + self.deleted.len());
        for row in self
            .rows
            .iter()
            .map(|row| row.id.as_str())
            .chain(self.deleted.iter().map(String::as_str))
        {
            if let Some(indexed) = documents.indexed(name, row)? {
                out.push(indexed);
            }
        }
        out.sort_unstable_by_key(|(number, _)| *number);
        Ok(out)
    }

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
#[optimize(size)]
#[inline(never)]
fn unsatisfiable(what: &str, name: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("{what} {name}"))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn broken(what: &str, name: &str) -> StorageError {
    StorageError::Invariant(format!("{what} {name}"))
}

impl Txn<'_> {
    /// `spec`'s results: the rows its terms match and its filters admit, ranked by BM25 over the
    /// index's rows with the mutation's staged rows laid over them, the first
    /// [`value::Limits::SEARCH_RESULTS`] of that order past the row `spec.after` stands on, with
    /// the stored rows of the first `rows` of those: a page reads the bodies it returns, never the
    /// rows before its cursor (docs/spec/search/cost.yaml, Search). Ranking and rows are one read,
    /// so a row answers as it stood when it was scored.
    #[inline(never)]
    pub(super) fn search_read(
        &self,
        spec: &SearchSpec<'_>,
        rows: usize,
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
                .position(|held| held.field == *field)
                .ok_or_else(|| unsatisfiable("no search filter field", field))?;
            let name = format!("f{nth}");
            let value = spec
                .filter_values
                .and_then(|values| value::Entries::new(values).ok())
                .and_then(|mut values| values.find(|(held, _)| *held == name))
                .map(|(_, value)| value);
            wanted.push((
                at,
                search::filter_key(value, layout.filters[at].ids.as_deref()),
            ));
        }
        let mut entries = Vec::with_capacity(spec.staged.len());
        for row in &spec.staged {
            let Ok(mut fields) = value::Entries::new(row.fields) else {
                return Err(broken("a staged document is not an object", &row.id));
            };
            entries.push(layout.entry(&mut fields, row.creation_time));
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
        if let Some(after) = &spec.after {
            let identity = self.identity_key.read();
            let hosted = self.driver.keys(&mut |keys| {
                keys.id_mapping_internal(&identity, &runtime.def.name, &after.id)
            })?;
            let stand = (after.id.clone(), after.score, after.creation_time, hosted);
            let past = ranked.partition_point(|row| rank(row, &stand) != Ordering::Greater);
            ranked.drain(..past);
        }
        let stored = ranked
            .iter()
            .take(rows)
            .filter(|(id, _, _, _)| !staged.holds(id))
            .map(|(id, _, time, _)| (id.clone(), *time))
            .collect::<Vec<_>>();
        #[cfg(feature = "counters")]
        crate::SEARCHED[0].fetch_add(stored.len() as u64, std::sync::atomic::Ordering::Relaxed);
        let mut rows_read = Objects::default();
        self.rows_read(&runtime, &stored, &mut rows_read)?;
        Ok(SearchRanked {
            hits: ranked
                .into_iter()
                .map(|(id, score, creation_time, _)| SearchHit {
                    id,
                    score,
                    creation_time,
                })
                .collect(),
            capped,
            rows: rows_read,
        })
    }

    /// The value of the top-level key `root` of each row `rows` names by id and creation time, in
    /// that order. A row lacking a required one of `fields` is `Unheld`, and only the row `read`
    /// names refuses it (docs/spec/fields/disclosure.yaml, Absent).
    pub(super) fn doc_built(
        &self,
        table: &str,
        rows: &[(String, f64)],
        read: Option<&str>,
        root: &str,
        fields: &[String],
    ) -> Result<Vec<Built>, StorageError> {
        let runtime = self.store().runtime(table)?;
        let identity = self.identity_key.read();
        let data = &runtime.layout.data;
        let required = fields.iter().find(|field| {
            runtime
                .def
                .merge_fields
                .iter()
                .any(|def| def.field == **field && !def.optional)
        });
        let mut lacking = None;
        let mut out = Vec::with_capacity(rows.len());
        self.documents_run(&runtime, &identity, &mut |documents| {
            documents.found(rows, &mut |found, at, bytes| {
                let id = found.id(&found.hits[at]);
                let (mut picked, _) = data.pick(bytes, &[root])?;
                out.push(match (picked.remove(root), required) {
                    (Some(value), _) => Built::Held(value),
                    (None, None) => Built::Absent,
                    (None, Some(field)) => {
                        if read == Some(id) {
                            lacking = Some((id.to_owned(), field));
                        }
                        Built::Unheld
                    }
                });
                Ok(true)
            })?;
            Ok(())
        })?;
        if let Some((id, field)) = lacking {
            self.fields_met();
            return Err(super::fields::pending(table, &id, field));
        }
        Ok(out)
    }

    /// Writes to `out` the stored rows `rows` names by id and creation time, in that order.
    fn rows_read(
        &self,
        runtime: &TableRuntime,
        rows: &[(String, f64)],
        out: &mut dyn Sink,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        Self::page_rows(runtime, out, &mut |visit| {
            let mut found = crate::keyspace::documents::Found::default();
            if !rows.is_empty() {
                self.documents_run(runtime, &identity, &mut |documents| {
                    found = documents.found(rows, visit)?;
                    Ok(())
                })?;
            }
            Ok(found)
        })?;
        Ok(())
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
        let mut ranking = Podium::default();
        let mut scored: Vec<(String, Weight)> = Vec::new();
        let mut empty = false;
        let identity = self.identity_key.read();
        self.documents(runtime, |documents| {
            let replacing = staged.replacing(documents, index)?;
            let excluded = |number: u64| {
                replacing
                    .binary_search_by_key(&number, |(held, _)| *held)
                    .is_ok()
            };
            documents.search(index, &mut |mut search| {
                let mut totals = match search.as_deref_mut() {
                    Some(search) => search.totals()?,
                    None => Totals::default(),
                };
                // The rows the staged ones replace, each term the query may score that they
                // hold counted out of its document frequency.
                let replaced = replaced_terms(&mut search, &replacing, &terms, &mut totals)?;
                for head in &totals_staged {
                    totals.add(head);
                }
                if totals.rows == 0 {
                    empty = true;
                    return Ok(());
                }
                let admitted = |term: &str, documents: u64| {
                    documents.saturating_sub(replaced.get(term).copied().unwrap_or(0))
                };
                // Convex keeps the spelled and filter terms, then the smallest prefixed
                // terms to its cap.
                let mut chosen = Vec::new();
                for term in &terms.exact {
                    if staged_terms.contains_key(term.as_str())
                        || admitted(term, stored_documents(&mut search, term)?) > 0
                    {
                        chosen.push((term.clone(), true));
                    }
                }
                let needed = UNIQUE_TERMS.saturating_sub(chosen.len() + filters);
                let mut expanding = match search.as_deref_mut() {
                    Some(search) => search.expansions(&terms, needed, &|term, documents| {
                        admitted(term, documents) > 0
                    })?,
                    None => Vec::new(),
                };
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
                    let frequency = admitted(&term, stored_documents(&mut search, &term)?)
                        .saturating_add(
                            u64::try_from(staged_terms.get(term.as_str()).copied().unwrap_or(0))
                                .unwrap_or(u64::MAX),
                        );
                    scored.push((term, Weight::new(totals, exact, frequency)));
                }
                match search {
                    Some(search) => merged(search, &scored, &excluded, wanted, &mut ranking),
                    None => Ok(()),
                }
            })
        })?;
        if empty {
            return Ok((Vec::new(), 0));
        }
        staged_offer(staged, &scored, wanted, &mut ranking, &mut |id| {
            self.driver
                .keys(&mut |keys| keys.id_mapping_internal(&identity, &runtime.def.name, id))
        })?;
        Ok(ranking.ranked())
    }
}

/// Counts out of `totals` each stored row `replacing` names, and returns each term the query may
/// score that those rows hold, with the rows holding it.
fn replaced_terms(
    search: &mut Option<&mut search::Search<'_, '_>>,
    replacing: &Replaced,
    terms: &Terms,
    totals: &mut Totals,
) -> Result<BTreeMap<String, u64>, StorageError> {
    let mut replaced = BTreeMap::new();
    let Some(search) = search.as_deref_mut() else {
        return Ok(replaced);
    };
    for (row, stored) in replacing {
        let Some(head) = search.head(*row)? else {
            continue;
        };
        totals.remove(&head);
        for (term, _) in stored {
            if terms.exact(term) || terms.expands(term) {
                *replaced.entry(term.clone()).or_default() += 1;
            }
        }
    }
    Ok(replaced)
}

/// How many stored rows hold `term`; none when the index holds nothing.
fn stored_documents(
    search: &mut Option<&mut search::Search<'_, '_>>,
    term: &str,
) -> Result<u64, StorageError> {
    search
        .as_deref_mut()
        .map_or(Ok(0), |search| search.documents(term))
}

/// Scores every stored row the `scored` terms' postings hold and every `wanted` filter admits,
/// document at a time: the terms' postings merged in row order and intersected with each filter
/// value's, each skipping past the rows another refuses, so only an admitted row's head is read,
/// once, and its score summed over its terms in byte order, as Tantivy's sum adds it, and offered
/// to `ranking`, which keeps its best (docs/spec/search/cost.yaml, Search).
fn merged(
    search: &mut search::Search<'_, '_>,
    scored: &[(String, Weight)],
    excluded: &dyn Fn(u64) -> bool,
    wanted: &[(usize, Vec<u8>)],
    ranking: &mut Podium,
) -> Result<(), StorageError> {
    let mut cursors = scored
        .iter()
        .map(|(term, _)| search.cursor(term))
        .collect::<Vec<_>>();
    let mut heads = Vec::with_capacity(cursors.len());
    for cursor in &mut cursors {
        heads.push(search.next(cursor, excluded)?);
    }
    let mut filters = Vec::with_capacity(wanted.len());
    for (position, value) in wanted {
        let mut postings = search.filtered(*position, value);
        let front = search.next(&mut postings, excluded)?.map(|hit| hit.number);
        filters.push((postings, front));
    }
    while let Some(number) = heads.iter().flatten().map(|hit| hit.number).min() {
        // docs/spec/search/rank.yaml, Match: the first row past `number` every filter admits.
        let mut target = number;
        for (postings, front) in &mut filters {
            if front.is_some_and(|front| front < target) {
                postings.seek(target);
                *front = search.next(postings, excluded)?.map(|hit| hit.number);
            }
            match front {
                Some(front) => target = target.max(*front),
                None => return Ok(()),
            }
        }
        if target > number {
            for (cursor, head) in cursors.iter_mut().zip(&mut heads) {
                if head.is_some_and(|hit| hit.number < target) {
                    cursor.seek(target);
                    *head = search.next(cursor, excluded)?;
                }
            }
            continue;
        }
        let mut frequencies = Vec::new();
        for (at, head) in heads.iter_mut().enumerate() {
            if let Some(hit) = head.take_if(|hit| hit.number == number) {
                frequencies.push((at, hit.frequency));
                if let Some(cursor) = cursors.get_mut(at) {
                    *head = search.next(cursor, excluded)?;
                }
            }
        }
        #[cfg(feature = "counters")]
        crate::SEARCHED[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (head, id) = search
            .named(number)?
            .ok_or_else(|| broken("a posting has no head", &number.to_string()))?;
        let mut score: Option<f32> = None;
        for (at, frequency) in frequencies {
            if let Some((_, weight)) = scored.get(at) {
                let part = weight.part(head.length, frequency);
                score = Some(score.map_or(part, |score| score + part));
            }
        }
        if let Some(score) = score {
            let hosted = search.hosted(&id)?;
            ranking.offer((id, score, head.creation_time, hosted));
        }
    }
    Ok(())
}

/// The internal id of the hosted id the store maps a row to, when it maps it to one.
type Internal<'h> = dyn FnMut(&str) -> Result<Option<[u8; 16]>, StorageError> + 'h;

/// Scores the staged rows, which no posting holds, over the same terms in the same order, and
/// offers each to `ranking`.
fn staged_offer(
    staged: &Staged<'_>,
    scored: &[(String, Weight)],
    wanted: &[(usize, Vec<u8>)],
    ranking: &mut Podium,
    hosted: &mut Internal<'_>,
) -> Result<(), StorageError> {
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
            ranking.offer((
                row.id.clone(),
                score,
                entry.head.creation_time,
                hosted(&row.id)?,
            ));
        }
    }
    Ok(())
}
