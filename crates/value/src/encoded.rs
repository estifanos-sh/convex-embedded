use crate::{Reader, Refusal, Value, Writer};

/// A value held as its canonical encoding, built into a [`Value`] only by a reader that walks it:
/// a schema's validators stay one block each rather than a tree of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded(Box<[u8]>);

impl Encoded {
    /// Reads one value, refusing what [`Value::read`] refuses, without building it.
    pub fn read(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let start = input.at();
        Value::walk(input, 0, true)?;
        Ok(Self(input.since(start).into()))
    }

    /// The value `bytes` encode, whole.
    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let encoded = Self::read(&mut input)?;
        input.finish()?;
        Ok(encoded)
    }

    pub fn write(&self, out: &mut Writer) {
        out.raw(&self.0);
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The value it encodes, built.
    pub fn value(&self) -> Result<Value, Refusal> {
        Value::decode(&self.0)
    }
}

impl From<&Value> for Encoded {
    fn from(value: &Value) -> Self {
        Self(value.encode().into())
    }
}
