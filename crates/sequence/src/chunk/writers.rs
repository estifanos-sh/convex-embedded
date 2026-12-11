use super::Chosen;

use crate::id::Writer;

#[derive(Clone, Debug, Default)]
pub struct Writers {
    index: Chosen<Writer, u32>,
    given: u32,
}

impl Writers {
    #[must_use]
    pub fn get(&self, writer: &Writer) -> Option<u32> {
        self.index.get(writer).copied()
    }

    pub fn admit(&mut self, writer: Writer) -> u32 {
        if let Some(index) = self.index.get(&writer) {
            return *index;
        }
        let index = self.given;
        self.given += 1;
        self.index.insert(writer, index);
        index
    }

    #[must_use]
    pub const fn given(&self) -> u32 {
        self.given
    }
}
