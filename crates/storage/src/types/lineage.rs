//! docs/spec/fields/lineage.yaml, Packed

use value::{Hasher, Minted, Reader, Refusal, Writer};

use crate::keyspace::hosted::Hosted;

const ID: usize = 16;

/// docs/spec/fields/lineage.yaml, Packed
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Packed(Box<[Block]>);

/// docs/spec/fields/lineage.yaml, Packed
#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    table: Box<str>,
    number: u32,
    entries: Box<[[[u8; ID]; 2]]>,
}

impl Block {
    fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let table = input.text()?.into();
        let number = input.u32()?;
        let entries = input.list(&mut |input| Ok([input.array()?, input.array()?]))?;
        if !entries.is_sorted_by(|[a, _], [b, _]| a < b) {
            return Err(input.refusal_at(input.at(), "pairs in hosted order"));
        }
        Ok(Self {
            table,
            number,
            entries: entries.into(),
        })
    }
}

impl Packed {
    /// docs/spec/fields/lineage.yaml, Packed
    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let mut blocks = input.list(&mut Block::decode)?;
        let at = input.at();
        blocks.sort_unstable_by_key(|block| block.number);
        if !blocks.is_sorted_by(|a, b| a.number < b.number) {
            return Err(input.refusal_at(at, "one block of pairs a table number"));
        }
        input.finish()?;
        Ok(Self(blocks.into()))
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn print(&self, print: &mut Hasher) {
        for block in &self.0 {
            print
                .bytes(block.table.as_bytes())
                .fixed(&block.entries.len().to_be_bytes());
            for [own, bits] in &block.entries {
                print.fixed(own).fixed(bits);
            }
        }
    }

    /// docs/spec/fields/lineage.yaml, Packed
    #[must_use]
    pub fn lineage(&self, tables: &[String], id: &str) -> Option<(&str, String)> {
        if self.0.is_empty() {
            return None;
        }
        let hosted = Hosted::decode(id)?;
        let at = self
            .0
            .binary_search_by_key(&hosted.table, |block| block.number)
            .ok()?;
        let block = self
            .0
            .get(at)
            .filter(|block| tables.iter().any(|table| **table == *block.table))?;
        let at = block
            .entries
            .binary_search_by(|[held, _]| held.cmp(&hosted.internal))
            .ok()?;
        let [own, bits] = *block.entries.get(at)?;
        let table = &*block.table;
        (own != bits).then(|| (table, Minted { table, bits }.text()))
    }

    /// docs/spec/fields/lineage.yaml, Counted
    pub(crate) fn inlined(lineage: Option<usize>, named: &[(&str, Option<u32>, usize)]) -> usize {
        let field = |name: &str, bytes: usize| name.len() + 1 + 2 + bytes;
        let packed = named.iter().map(|&(table, number, count)| {
            Writer::width(table.len() as u64)
                + table.len()
                + number.map_or(1, |number| Writer::width(u64::from(number)))
                + Writer::width(count as u64)
                + count * 2 * ID
        });
        let packed =
            (!named.is_empty()).then(|| Writer::width(named.len() as u64) + packed.sum::<usize>());
        let fields = [("lineage", lineage), ("pairs", packed)];
        let held = fields
            .iter()
            .filter_map(|&(name, bytes)| Some(field(name, bytes?)))
            .sum();
        if held == 0 {
            0
        } else {
            field("embedded", held)
        }
    }
}
