use crate::Fault;

/// docs/spec/runtime/value.yaml, Lax
#[derive(Debug)]
pub struct Lax<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Lax<'a> {
    #[must_use]
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// docs/spec/runtime/value.yaml, Lax
    #[must_use]
    pub const fn at(&self) -> usize {
        self.at
    }

    /// docs/spec/runtime/value.yaml, Lax
    #[inline]
    pub fn u64(&mut self) -> Option<u64> {
        Self::varint(self.bytes, &mut self.at).ok()
    }

    /// docs/spec/runtime/value.yaml, Lax
    #[inline]
    pub fn usize(&mut self) -> Option<usize> {
        self.u64().and_then(|value| usize::try_from(value).ok())
    }

    /// docs/spec/runtime/value.yaml, Lax
    #[inline]
    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(count)?;
        let taken = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    /// docs/spec/runtime/value.yaml, Lax
    #[inline]
    pub fn field(&mut self) -> Option<&'a [u8]> {
        let length = self.usize()?;
        self.take(length)
    }

    /// docs/spec/runtime/value.yaml, Lax
    #[inline]
    pub(crate) fn varint(bytes: &[u8], at: &mut usize) -> Result<u64, (Fault, &'static str)> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let Some(&byte) = bytes.get(*at) else {
                return Err((Fault::Truncated, "a varint's next group"));
            };
            let bits = u64::from(byte & 0x7f);
            if shift == 63 && byte > 1 {
                return Err((Fault::Overflow, "a varint within 64 bits"));
            }
            *at += 1;
            value |= bits << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err((Fault::Overflow, "a varint within 64 bits"))
    }
}
