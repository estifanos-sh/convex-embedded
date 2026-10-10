use std::collections::BTreeMap;

use crate::{Reader, Refusal, Value, Writer};

/// The field names a table's schema supplies, so a row under it carries its values without them.
///
/// A shape belongs to one store generation: a row is read under the shape of the generation that
/// wrote it, and a schema change is a new generation, which migration fills by reading each row
/// under the old shape and writing it under the new one. So no shape ever changes under a stored
/// row, and a row's value never depends on the shape it was written under.
///
/// A row is a presence bitmap over the names, a byte per eight, its unused high bits clear; then
/// each present field's value in name order; then the fields the shape lacks, as an object's
/// fields are written (a count, then name and value in ascending order), never a name the shape
/// holds. Each value keeps its own tag, so a field of any type needs nothing from the schema, and
/// a row under one shape has exactly one encoding.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    names: Vec<String>,
}

impl Shape {
    /// The shape of these names, put in ascending UTF-8 order, each once.
    #[must_use]
    pub fn new(names: impl IntoIterator<Item = String>) -> Self {
        let mut names: Vec<String> = names.into_iter().collect();
        names.sort_unstable();
        names.dedup();
        Self { names }
    }

    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    #[must_use]
    pub fn encode(&self, fields: &BTreeMap<String, Value>) -> Vec<u8> {
        let mut out = Writer::new();
        self.write(fields, &mut out);
        out.finish()
    }

    /// The row `bytes` encode under this shape, or where they stop being its canonical encoding.
    pub fn decode(&self, bytes: &[u8]) -> Result<BTreeMap<String, Value>, Refusal> {
        let mut input = Reader::new(bytes);
        let fields = self.read(&mut input)?;
        input.finish()?;
        Ok(fields)
    }

    pub fn write(&self, fields: &BTreeMap<String, Value>, out: &mut Writer) {
        let mut bitmap = vec![0u8; self.names.len().div_ceil(8)];
        let mut present = Vec::with_capacity(self.names.len());
        for (index, name) in self.names.iter().enumerate() {
            if let Some(value) = fields.get(name) {
                bitmap[index / 8] |= 1 << (index % 8);
                present.push(value);
            }
        }
        for byte in bitmap {
            out.byte(byte);
        }
        for value in present {
            value.write(out);
        }
        let extra: Vec<(&String, &Value)> = fields
            .iter()
            .filter(|(name, _)| self.names.binary_search(name).is_err())
            .collect();
        out.count(extra.len());
        for (name, value) in extra {
            out.str(name);
            value.write(out);
        }
    }

    /// The fields `wanted` names of the row `bytes` encode under this shape, every other field
    /// read past without being built: a row's index keys read its indexed columns alone.
    pub fn select(
        &self,
        bytes: &[u8],
        wanted: &dyn Fn(&str) -> bool,
    ) -> Result<BTreeMap<String, Value>, Refusal> {
        let mut input = Reader::new(bytes);
        let width = self.names.len().div_ceil(8);
        let mut bitmap = Vec::with_capacity(width);
        for _ in 0..width {
            bitmap.push(input.byte()?);
        }
        let mut fields = BTreeMap::new();
        for (index, name) in self.names.iter().enumerate() {
            if bitmap[index / 8] & (1 << (index % 8)) == 0 {
                continue;
            }
            if wanted(name) {
                fields.insert(name.clone(), Value::read(&mut input)?);
            } else {
                Value::skip(&mut input)?;
            }
        }
        for _ in 0..input.count()? {
            let name = input.text()?;
            if wanted(name) {
                fields.insert(name.to_owned(), Value::read(&mut input)?);
            } else {
                Value::skip(&mut input)?;
            }
        }
        Ok(fields)
    }

    pub fn read(&self, input: &mut Reader<'_>) -> Result<BTreeMap<String, Value>, Refusal> {
        let width = self.names.len().div_ceil(8);
        let mut bitmap = Vec::with_capacity(width);
        for index in 0..width {
            let at = input.at();
            let byte = input.byte()?;
            let used = self.names.len() - index * 8;
            if used < 8 && byte >> used != 0 {
                return Err(input.refusal_at(at, "a presence bitmap within the shape"));
            }
            bitmap.push(byte);
        }
        let mut fields = BTreeMap::new();
        for (index, name) in self.names.iter().enumerate() {
            if bitmap[index / 8] & (1 << (index % 8)) != 0 {
                fields.insert(name.clone(), Value::read(input)?);
            }
        }
        let count = input.count()?;
        let mut last: Option<&str> = None;
        for _ in 0..count {
            let at = input.at();
            let name = input.text()?;
            if last.is_some_and(|last| last >= name) {
                return Err(input.refusal_at(at, "extra fields in ascending order"));
            }
            if self
                .names
                .binary_search_by(|held| held.as_str().cmp(name))
                .is_ok()
            {
                return Err(input.refusal_at(at, "an extra field the shape does not hold"));
            }
            last = Some(name);
            fields.insert(name.to_owned(), Value::read(input)?);
        }
        Ok(fields)
    }
}
