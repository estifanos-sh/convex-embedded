use crate::{Reader, Refusal, Value, Writer};

/// docs/spec/runtime/value.yaml, Unbuilt
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded(Box<[u8]>);

impl Encoded {
    /// docs/spec/runtime/value.yaml, Unbuilt; docs/spec/runtime/value.yaml, Faults
    pub fn read(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let start = input.at();
        Value::walk(input, 0, true)?;
        Ok(Self(input.since(start).into()))
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let encoded = Self::read(&mut input)?;
        input.finish()?;
        Ok(encoded)
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn write(&self, out: &mut Writer) {
        out.raw(&self.0);
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn value(&self) -> Result<Value, Refusal> {
        Value::decode(&self.0)
    }
}

impl From<&Value> for Encoded {
    fn from(value: &Value) -> Self {
        Self(value.encode().into())
    }
}
