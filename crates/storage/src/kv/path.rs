use std::cmp::Ordering;

use crate::cell::Value;

use super::exec::{Direction, Edge, Exec};
use super::shape::Shape;
use super::sql::{compare, value, Op, Where};
use crate::error::StorageError;

/// How a statement reads its table: the key it scans (the primary key, or an index followed by
/// the primary key), and the edges its conditions put on that key.
pub(crate) struct Path {
    pub(crate) index: Option<usize>,
    /// The key's columns, the primary key's after an index's own.
    columns: Vec<usize>,
    /// How many leading columns an equality binds.
    bound: usize,
    pub(crate) lower: Edge,
    pub(crate) upper: Edge,
    /// An `IN` list on the column after the bound ones: one scan per value, in order.
    pub(crate) fan: Option<Vec<Value>>,
}

impl Path {
    /// The key whose leading columns the most equalities bind, narrowed by a range, an `IN`
    /// list, or a lexicographic bound on the columns after them. A partial index is a candidate
    /// only when the statement names it.
    #[expect(
        clippy::too_many_lines,
        reason = "transitional: deleted with the SQL reader"
    )]
    pub(crate) fn choose(
        exec: &mut Exec<'_>,
        shape: &Shape,
        named: Option<&str>,
        filter: &Where,
        params: &[Value],
    ) -> Result<Self, StorageError> {
        let conds = filter
            .conds
            .iter()
            .map(|cond| Ok((column(shape, &cond.column)?, cond)))
            .collect::<Result<Vec<_>, StorageError>>()?;
        let mut candidates: Vec<(Option<usize>, Vec<usize>)> = vec![(None, shape.key.clone())];
        let named = named.map(|name| exec.physical(name));
        for (at, index) in shape.indexes.iter().enumerate() {
            let usable = match &named {
                Some(name) => name.eq_ignore_ascii_case(&index.name),
                None => index.filter.is_empty(),
            };
            if usable {
                candidates.push((
                    Some(at),
                    index.columns.iter().chain(&shape.key).copied().collect(),
                ));
            }
        }
        if named.is_some() && candidates.len() > 1 {
            candidates.remove(0);
        }
        let tuple = match &filter.tuple {
            Some(tuple) if tuple.holds(params)? => Some((
                tuple
                    .columns
                    .iter()
                    .map(|name| column(shape, name))
                    .collect::<Result<Vec<_>, _>>()?,
                tuple
                    .values
                    .iter()
                    .map(|arg| value(arg, params))
                    .collect::<Result<Vec<_>, _>>()?,
                tuple.op,
            )),
            _ => None,
        };
        let mut best: Option<(usize, Self)> = None;
        for (index, columns) in candidates {
            let mut prefix = Vec::new();
            for &at in &columns {
                let equal = conds
                    .iter()
                    .find(|(held, cond)| *held == at && cond.op == Op::Eq);
                match equal.and_then(|(_, cond)| cond.arg.as_ref()) {
                    Some(arg) => prefix.push(value(arg, params)?),
                    None => break,
                }
            }
            let bound = prefix.len();
            let mut lower = Edge::Including(prefix.clone());
            let mut upper = Edge::Including(prefix.clone());
            let mut score = bound * 3;
            let mut fan = None;
            let free = &columns[bound..];
            if let Some((tuple_columns, values, op)) = &tuple {
                if free.get(..tuple_columns.len()) == Some(tuple_columns.as_slice()) {
                    let mut edge = prefix.clone();
                    edge.extend(values.iter().cloned());
                    if *op == Op::Gt {
                        lower = Edge::Excluding(edge);
                    } else {
                        upper = Edge::Excluding(edge);
                    }
                    score += 2;
                }
            }
            if let Some(&next) = free.first() {
                if let Some((_, cond)) = conds
                    .iter()
                    .find(|(at, cond)| *at == next && cond.op == Op::In)
                {
                    let mut values = cond
                        .list
                        .iter()
                        .map(|arg| value(arg, params))
                        .collect::<Result<Vec<_>, _>>()?;
                    values.retain(|value| !matches!(value, Value::Null));
                    values.sort_by(compare);
                    values.dedup_by(|a, b| compare(a, b) == Ordering::Equal);
                    fan = Some(values);
                    score += 1;
                } else if score == bound * 3 {
                    for (_, cond) in conds.iter().filter(|(at, _)| *at == next) {
                        let Some(arg) = &cond.arg else { continue };
                        let mut edge = prefix.clone();
                        edge.push(value(arg, params)?);
                        match cond.op {
                            Op::Gt => lower = Edge::Excluding(edge),
                            Op::Ge => lower = Edge::Including(edge),
                            Op::Lt => upper = Edge::Excluding(edge),
                            Op::Le => upper = Edge::Including(edge),
                            _ => continue,
                        }
                        score += 1;
                    }
                }
            }
            if best.as_ref().is_none_or(|(held, _)| score > *held) {
                best = Some((
                    score,
                    Self {
                        index,
                        columns,
                        bound,
                        lower,
                        upper,
                        fan,
                    },
                ));
            }
        }
        best.map(|(_, path)| path).ok_or_else(|| {
            StorageError::Unsatisfiable("a statement with no key to read".to_owned())
        })
    }

    /// The whole primary key, when equalities bind every column of it.
    pub(crate) fn point(&self, shape: &Shape) -> Option<Vec<Value>> {
        if self.index.is_some() || self.bound < shape.key.len() || self.fan.is_some() {
            return None;
        }
        match &self.lower {
            Edge::Including(prefix) => Some(prefix[..shape.key.len()].to_vec()),
            Edge::Excluding(_) => None,
        }
    }

    /// The direction that yields rows in `order`, when the key's order serves it.
    pub(crate) fn serves(&self, order: &[(usize, Direction)]) -> Option<Direction> {
        let Some((_, first)) = order.first() else {
            return Some(Direction::Asc);
        };
        if self.fan.is_some() {
            return None;
        }
        let bound = &self.columns[..self.bound];
        let listed: Vec<usize> = order
            .iter()
            .filter(|(column, _)| !bound.contains(column))
            .map(|(column, direction)| (direction == first).then_some(*column))
            .collect::<Option<_>>()?;
        (self.columns[self.bound..].get(..listed.len()) == Some(listed.as_slice()))
            .then_some(*first)
    }
}

fn column(shape: &Shape, name: &str) -> Result<usize, StorageError> {
    shape
        .column(name)
        .ok_or_else(|| StorageError::Unsatisfiable(format!("no column {name} on {}", shape.name)))
}
