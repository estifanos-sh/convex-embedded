use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

use super::search::{invalid, unsatisfiable};
use super::{StorageError, Txn};
use crate::keyspace::search::{Tiebreak, filter_key};
use crate::keyspace::vector::{Group, Layout, Query, score};
use crate::types::{VectorHit, VectorSpec};

/// docs/spec/search/vector.yaml, Bound
#[derive(Clone, Copy)]
struct Lower(f32);

impl PartialEq for Lower {
    fn eq(&self, other: &Self) -> bool {
        self.0.total_cmp(&other.0).is_eq()
    }
}

impl Eq for Lower {}

impl PartialOrd for Lower {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Lower {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// docs/spec/search/vector.yaml, Bound
struct Floor {
    limit: usize,
    lowest: BinaryHeap<Reverse<Lower>>,
}

impl Floor {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            lowest: BinaryHeap::with_capacity(limit),
        }
    }

    fn offer(&mut self, lower: f32) {
        if self.lowest.len() < self.limit {
            self.lowest.push(Reverse(Lower(lower)));
        } else if self
            .lowest
            .peek()
            .is_some_and(|Reverse(Lower(least))| *least < lower)
        {
            self.lowest.pop();
            self.lowest.push(Reverse(Lower(lower)));
        }
    }

    fn out(&self, upper: f32) -> bool {
        self.lowest.len() == self.limit
            && self
                .lowest
                .peek()
                .is_some_and(|Reverse(Lower(tau))| upper < *tau)
    }
}

impl Txn<'_> {
    /// docs/spec/search/vector.yaml, Exact, Bound; docs/spec/search/parity.yaml, Approximate; docs/spec/search/cost.yaml, Search
    #[inline(never)]
    pub(super) fn vector_search(&self, spec: &VectorSpec) -> Result<Vec<VectorHit>, StorageError> {
        if spec.limit == 0 {
            return Ok(Vec::new());
        }
        let runtime = self.store().runtime(&spec.table)?;
        let query = Query::new(spec.vector.clone());
        let mut layout: Option<Layout> = None;
        let mut candidates: Vec<(u64, Option<f32>)> = Vec::new();
        let mut scored: Vec<(String, f32)> = Vec::new();
        self.documents(&runtime, |documents| {
            documents.vectors(&spec.index, &mut |index, vectors| {
                layout = Some(index.clone());
                let Some(vectors) = vectors else {
                    return Ok(());
                };
                let Some(centre) = vectors.centre()? else {
                    return Ok(());
                };
                let centred = query.centred(&centre);
                let mut groups: Vec<(usize, Vec<u8>)> = Vec::new();
                for (field, value) in &spec.filter {
                    let position = index
                        .filters
                        .iter()
                        .position(|held| held.field == *field)
                        .ok_or_else(|| unsatisfiable("no vector filter field", field))?;
                    // docs/spec/principles.yaml, Typed
                    if let Some(value) = value {
                        value::Value::decode(value)
                            .map_err(|refusal| invalid("a vector filter value", &refusal))?;
                    }
                    let key = filter_key(value.as_deref(), index.filters[position].ids.as_deref())?;
                    groups.push((position, key));
                }
                groups.sort_unstable();
                groups.dedup();
                let mut floor = Floor::new(spec.limit);
                let mut seen = rustc_hash::FxHashSet::default();
                #[cfg(feature = "counters")]
                let mut read = 0;
                let mut take = |slot: &crate::keyspace::vector::Slot<'_>| {
                    if groups.len() > 1 && !seen.insert(slot.number) {
                        return Ok(());
                    }
                    #[cfg(feature = "counters")]
                    {
                        read += 1;
                    }
                    match slot.bounds(&centred) {
                        None => candidates.push((slot.number, None)),
                        Some(bounds) => {
                            if !floor.out(bounds.upper) {
                                floor.offer(bounds.lower);
                                candidates.push((slot.number, Some(bounds.upper)));
                            }
                        }
                    }
                    Ok(())
                };
                if groups.is_empty() {
                    vectors.scan(Group::All, &mut take)?;
                } else {
                    for (position, key) in &groups {
                        vectors.scan(Group::Filter(*position, key), &mut take)?;
                    }
                }
                #[cfg(feature = "counters")]
                crate::VECTORED[0].fetch_add(read, std::sync::atomic::Ordering::Relaxed);
                candidates.retain(|(_, upper)| !upper.is_some_and(|upper| floor.out(upper)));
                Ok(())
            })?;
            let Some(index) = layout.as_ref() else {
                return Ok(());
            };
            candidates.sort_by(|left, right| match (left.1, right.1) {
                (Some(left), Some(right)) => right.total_cmp(&left),
                (left, right) => left.is_some().cmp(&right.is_some()),
            });
            let mut exact = Floor::new(spec.limit);
            for (number, upper) in &candidates {
                if upper.is_some_and(|upper| exact.out(upper)) {
                    break;
                }
                let mut id = None;
                documents.vectors(&spec.index, &mut |_, vectors| {
                    if let Some(vectors) = vectors {
                        id = Some(vectors.named(*number)?);
                    }
                    Ok(())
                })?;
                let Some(id) = id else { continue };
                #[cfg(feature = "counters")]
                crate::VECTORED[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if let Some(vector) = documents.vector_of(index, &id)? {
                    let score = score(&query.normalized, &vector);
                    exact.offer(score);
                    scored.push((id, score));
                }
            }
            Ok(())
        })?;
        self.ranked(&runtime.def.name, scored, spec.limit)
    }

    /// docs/spec/search/vector.yaml, Order
    fn ranked(
        &self,
        table: &str,
        mut scored: Vec<(String, f32)>,
        limit: usize,
    ) -> Result<Vec<VectorHit>, StorageError> {
        scored.sort_unstable_by(|left, right| right.1.total_cmp(&left.1));
        if let Some(&(_, least)) = scored.get(limit - 1) {
            let ranking = scored.partition_point(|(_, score)| score.total_cmp(&least).is_ge());
            scored.truncate(ranking);
        }
        let identity = self.identity_key.read();
        let mut ranked = Vec::with_capacity(scored.len());
        self.driver.keys(&mut |keys| {
            for (id, score) in std::mem::take(&mut scored) {
                let hosted = keys.id_mapping_internal(&identity, table, &id)?;
                ranked.push((id, score, hosted));
            }
            Ok(())
        })?;
        ranked.sort_by(|left, right| {
            right
                .1
                .total_cmp(&left.1)
                .then_with(|| Tiebreak::new(&right.0, right.2).cmp(&Tiebreak::new(&left.0, left.2)))
        });
        Ok(ranked
            .into_iter()
            .take(limit)
            .map(|(id, score, _)| VectorHit { id, score })
            .collect())
    }
}
