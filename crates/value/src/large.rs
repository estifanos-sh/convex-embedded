use crate::Limits;

/// docs/spec/runtime/limits/documents.yaml, Document; docs/spec/runtime/limits/transactions.yaml, Text
pub struct Large;

impl Large {
    /// docs/spec/runtime/limits/documents.yaml, Measured
    #[must_use]
    pub fn refusal(bytes: usize) -> Option<String> {
        (bytes > Limits::DOCUMENT_BYTES).then(|| Self::refused(bytes))
    }

    /// docs/spec/runtime/limits/documents.yaml, Bounds
    #[must_use]
    pub fn array(len: usize) -> Option<String> {
        (len > Limits::ARRAY_ITEMS).then(|| Self::long(len))
    }

    /// docs/spec/runtime/limits/documents.yaml, Bounds
    #[must_use]
    pub fn object(count: usize) -> Option<String> {
        (count > Limits::OBJECT_FIELDS).then(|| Self::wide(count))
    }

    /// docs/spec/runtime/limits/documents.yaml, Bounds
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn nested() -> String {
        format!(
            "Value is too nested (nested {} levels deep > maximum nesting {})",
            Limits::VALUE_NESTING + 1,
            Limits::VALUE_NESTING
        )
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn long(len: usize) -> String {
        format!(
            "Array length is too long ({len} > maximum length {})",
            Limits::ARRAY_ITEMS
        )
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn wide(count: usize) -> String {
        format!(
            "Object has too many fields ({count} > maximum number {})",
            Limits::OBJECT_FIELDS
        )
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn refused(bytes: usize) -> String {
        format!(
            "Value is too large ({} > maximum size {})",
            Self::format(bytes),
            Self::format(Limits::DOCUMENT_BYTES)
        )
    }

    /// docs/spec/runtime/kernel.yaml, Bounded
    #[must_use]
    pub fn format(bytes: usize) -> String {
        let mut scaled = f64::from(u32::try_from(bytes).unwrap_or(u32::MAX));
        let mut unit = 0;
        while scaled >= 1024.0 && unit < 3 {
            scaled /= 1024.0;
            unit += 1;
        }
        let unit = ["B", "KiB", "MiB", "GiB"][unit];
        if scaled.fract() == 0.0 {
            format!("{scaled:.0} {unit}")
        } else {
            format!("{scaled:.2} {unit}")
        }
    }
}
