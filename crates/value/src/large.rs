use crate::Limits;

/// docs/spec/runtime/limits/documents.yaml, Document; docs/spec/runtime/limits/transactions.yaml, Text
pub struct Large;

impl Large {
    /// docs/spec/runtime/limits/documents.yaml, Measured
    #[must_use]
    pub fn refusal(bytes: usize) -> Option<String> {
        (bytes > Limits::DOCUMENT_BYTES).then(|| Self::refused(bytes))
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

    fn format(bytes: usize) -> String {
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
