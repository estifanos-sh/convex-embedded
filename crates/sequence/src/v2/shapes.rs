//! A field's schema as a table of shapes, one per position its kind declares, built once and
//! shared by every container made at that position and by every clone of the field, so a
//! container holds its schema as an index.

use std::sync::Arc;

use crate::schema::Kind;

/// One schema position: its kind, a list's or tree's item, and a map's nested keys in byte
/// order with their kinds' tags and shapes.
#[derive(Debug)]
pub struct Shape {
    pub kind: Kind,
    /// A list's or tree's item's shape: `NONE` for a plain value's.
    pub item: Option<u32>,
    pub nested: Arc<[(Arc<str>, u8)]>,
    /// Each nested key's shape, in `nested`'s order; `NONE` for a plain value's.
    pub children: Box<[u32]>,
    /// The nested keys' places in `nested`, in the order the schema declares them: the order a
    /// map makes their containers in.
    pub declared: Box<[u32]>,
    /// Whether it holds a list or a tree: what it renders then costs its items.
    pub lists: bool,
}

/// A shape index that names no container: a plain value's.
pub const NONE: u32 = u32::MAX;

#[derive(Debug)]
pub struct Shapes {
    table: Vec<Shape>,
    /// The names a list item and a tree node render their identity and children under, shared
    /// by every value the field renders.
    pub id: Arc<str>,
    pub children: Arc<str>,
}

impl Shapes {
    /// The table `kind` declares, its own shape first.
    #[must_use]
    pub fn new(kind: &Kind) -> Self {
        let mut shapes = Self {
            table: Vec::new(),
            id: Arc::from("_id"),
            children: Arc::from("children"),
        };
        shapes.add(kind);
        shapes
    }

    fn add(&mut self, kind: &Kind) -> u32 {
        let at = u32::try_from(self.table.len()).unwrap_or(NONE);
        let declared: Vec<&(String, Kind)> = match kind {
            Kind::Map(fields) => fields.iter().collect(),
            _ => Vec::new(),
        };
        let mut fields = declared.clone();
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        let place = |key: &String| {
            fields
                .binary_search_by(|(held, _)| held.cmp(key))
                .ok()
                .and_then(|at| u32::try_from(at).ok())
                .unwrap_or(NONE)
        };
        let order: Box<[u32]> = declared.iter().map(|(key, _)| place(key)).collect();
        self.table.push(Shape {
            kind: kind.clone(),
            item: None,
            nested: fields
                .iter()
                .map(|(key, kind)| (Arc::from(key.as_str()), kind.tag()))
                .collect(),
            children: Box::new([]),
            declared: order.clone(),
            lists: Self::lists(kind),
        });
        let item = kind.item().map(|item| self.contained(item));
        let mut children = vec![NONE; fields.len()];
        for (index, (_, nested)) in order.iter().zip(&declared) {
            if let Some(child) = children.get_mut(*index as usize) {
                *child = self.contained(nested);
            }
        }
        let shape = &mut self.table[at as usize];
        shape.item = item;
        shape.children = children.into_boxed_slice();
        at
    }

    /// A nested position's shape: `NONE` for a plain value's, which no container holds.
    fn contained(&mut self, kind: &Kind) -> u32 {
        if matches!(kind, Kind::Value) {
            NONE
        } else {
            self.add(kind)
        }
    }

    fn lists(kind: &Kind) -> bool {
        match kind {
            Kind::List(_) | Kind::Tree(_) => true,
            Kind::Map(fields) => fields.iter().any(|(_, kind)| Self::lists(kind)),
            _ => false,
        }
    }

    #[must_use]
    pub fn get(&self, at: u32) -> &Shape {
        &self.table[at as usize]
    }
}

impl Shape {
    /// Where nested key `name` stands in `nested`.
    #[must_use]
    pub fn key(&self, name: &str) -> Option<usize> {
        self.nested
            .binary_search_by(|(held, _)| (**held).cmp(name))
            .ok()
    }
}
