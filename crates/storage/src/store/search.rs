use std::cmp::Ordering;

use super::documents::TableRuntime;
use super::{StorageError, Txn};
use std::collections::BTreeMap;

use crate::data::{Records, Sink};
use crate::keyspace::search::{
    self, rank, sort, Entry, Ranked, Ranking, Terms, Weight, UNIQUE_TERMS,
};
use crate::objects::Objects;
use crate::store::Page;
use crate::types::{SearchRanked, SearchRow, SearchSpec};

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
        texts: &mut crate::keyspace::documents::Texts<'_>,
    ) -> Result<Replaced, StorageError> {
        let mut out = Vec::with_capacity(self.rows.len() + self.deleted.len());
        for row in self
            .rows
            .iter()
            .map(|row| row.id.as_str())
            .chain(self.deleted.iter().map(String::as_str))
        {
            if let Some(indexed) = documents.indexed(name, row, texts)? {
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
        spec: &SearchSpec<'_>,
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
                return Err(unsatisfiable("a staged document is not an object", &row.id));
            };
            entries.push(layout.entry(&mut fields, row.creation_time, None));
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
        let identity = self.identity_key.read();
        let hosted = |id: &str| {
            self.driver
                .keys(&mut |keys| keys.id_mapping_internal(&identity, &spec.table, id))
        };
        sort(&mut ranked, &mut rank);
        let start = spec.after.as_ref().map_or(Ok(0), |after| {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a cursor's score is an f32 score widened"
            )]
            let after: Ranked = (
                after.id.clone(),
                after.score as f32,
                after.creation_time,
                hosted(&after.id)?,
            );
            Ok::<_, StorageError>(
                ranked.partition_point(|held| rank(held, &after) != Ordering::Greater),
            )
        })?;
        let stored = ranked[start..]
            .iter()
            .take(rows)
            .filter(|(id, _, _, _)| !staged.holds(id))
            .map(|(id, _, time, _)| (id.clone(), *time))
            .collect::<Vec<_>>();
        let (fields, reader) = super::documents::reading(&runtime.def, merge);
        let mut rows_read = Objects::default();
        self.rows_read(&runtime, &stored, &fields, reader, &mut rows_read)?;
        let scores = ranked[start..]
            .iter()
            .map(|(_, score, _, _)| f64::from(*score))
            .collect();
        let times = ranked[start..]
            .iter()
            .map(|(_, _, time, _)| *time)
            .collect();
        Ok(SearchRanked {
            ids: ranked.drain(start..).map(|(id, _, _, _)| id).collect(),
            scores,
            times,
            capped,
            version: self.version()?,
            rows: rows_read,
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
        let (fields, reader) = super::documents::reading(&runtime.def, merge);
        let mut records = Records::default();
        self.rows_read(&runtime, rows, &fields, reader, &mut records)?;
        Ok(Some(self.page_of(&runtime, records, None)))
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
        let fields = super::documents::page_merge_fields(&runtime.def, Some(merge));
        let mut records = Records::default();
        self.rows_read(
            &runtime,
            rows,
            &fields,
            super::dirty::Reader::Caller,
            &mut records,
        )?;
        Ok(self.page_of(&runtime, records, None))
    }

    /// The value of the top-level key `root` of each row `rows` names by id and creation time,
    /// in that order, with the collaborative `fields` under it rendered; `None` where a row holds
    /// nothing under it. A root that is itself the one field is rendered alone: the row's own
    /// fields hold nothing of it, so they are not read.
    pub(super) fn doc_built(
        &self,
        table: &str,
        rows: &[(String, f64)],
        root: &str,
        fields: &[String],
    ) -> Result<Vec<Option<value::Value>>, StorageError> {
        let runtime = self.store().runtime(table)?;
        let fields = super::documents::page_merge_fields(&runtime.def, Some(fields));
        let mut out = Vec::with_capacity(rows.len());
        if fields.iter().all(|field| field.field == root) {
            for (id, _) in rows {
                let set = self.rendered(&runtime.def, &fields, id, super::dirty::Reader::Caller)?;
                out.push(set.into_iter().next().map(|(_, value)| value));
            }
            return Ok(out);
        }
        let identity = self.identity_key.read();
        let data = &runtime.layout.data;
        self.documents_run(&runtime, &identity, &mut |documents| {
            documents.found(rows, &mut |found, at, bytes| {
                let id = found.id(&found.hits[at]);
                let (mut picked, _) = data.pick(bytes, &[root])?;
                let set = self.rendered(&runtime.def, &fields, id, super::dirty::Reader::Caller)?;
                crate::data::Data::set(&mut picked, set);
                out.push(picked.remove(root));
                Ok(true)
            })?;
            Ok(())
        })?;
        Ok(out)
    }

    fn version(&self) -> Result<i64, StorageError> {
        Ok(i64::try_from(self.driver.version()?).unwrap_or(i64::MAX))
    }

    /// Writes to `out` the stored rows `rows` names by id and creation time, in that order, with
    /// the collaborative `fields` rendered for `reader`.
    fn rows_read(
        &self,
        runtime: &TableRuntime,
        rows: &[(String, f64)],
        fields: &[crate::types::MergeFieldDef],
        reader: super::dirty::Reader,
        out: &mut dyn Sink,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.page_rows(runtime, fields, reader, out, &mut |visit| {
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
        let mut ranking = Ranking::default();
        let mut scored: Vec<(String, Weight)> = Vec::new();
        let mut empty = false;
        let identity = self.identity_key.read();
        self.texts_documents(runtime, &mut |documents, texts| {
            let replacing = staged.replacing(documents, index, texts)?;
            let excluded = |number: u64| {
                replacing
                    .binary_search_by_key(&number, |(held, _)| *held)
                    .is_ok()
            };
            documents
                .search(index, &mut |search| {
                    let mut totals = search.totals()?;
                    // The rows the staged ones replace, each term the query may score that they
                    // hold counted out of its document frequency.
                    let mut replaced: BTreeMap<String, u64> = BTreeMap::new();
                    for (row, stored) in &replacing {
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
                            || admitted(term, search.documents(term)?) > 0
                        {
                            chosen.push((term.clone(), true));
                        }
                    }
                    let needed = UNIQUE_TERMS.saturating_sub(chosen.len() + filters);
                    let mut expanding = search.expansions(&terms, needed, &|term, documents| {
                        admitted(term, documents) > 0
                    })?;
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
                        let frequency = admitted(&term, search.documents(&term)?).saturating_add(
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
        staged_offer(staged, &scored, wanted, &mut ranking, &mut |id| {
            self.driver
                .keys(&mut |keys| keys.id_mapping_internal(&identity, &runtime.def.name, id))
        })?;
        Ok(ranking.ranked())
    }
}

/// Scores every stored row the `scored` terms' postings hold, document at a time: the terms'
/// postings merged in row order, each row's head read once and its score summed over its terms in
/// byte order, as Tantivy's sum adds it, and offered to `ranking`, which keeps its best.
fn merged(
    search: &mut search::Search<'_, '_>,
    scored: &[(String, Weight)],
    excluded: &dyn Fn(u64) -> bool,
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
    while let Some(number) = heads.iter().flatten().map(|hit| hit.number).min() {
        let mut frequencies = Vec::new();
        for (at, head) in heads.iter_mut().enumerate() {
            if let Some(hit) = head.take_if(|hit| hit.number == number) {
                frequencies.push((at, hit.frequency));
                if let Some(cursor) = cursors.get_mut(at) {
                    *head = search.next(cursor, excluded)?;
                }
            }
        }
        let (head, id) = search
            .named(number)?
            .ok_or_else(|| unsatisfiable("a posting has no head", &number.to_string()))?;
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
    ranking: &mut Ranking,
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
