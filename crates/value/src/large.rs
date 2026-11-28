use crate::Limits;

/// Convex's refusal of a value past a document's bound (convex-backend
/// `crates/common/src/document.rs` `check_user_size`), its sizes in `humansize`'s `BINARY` format,
/// which a stored row and a collaborative field's value are both refused in.
pub struct Large;

impl Large {
    /// The refusal of a value `bytes` long as `Value::size` measures it, or `None` when it fits.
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
