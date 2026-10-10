/// A stored document's size and nesting as Convex bounds them (convex-backend
/// `crates/common/src/document.rs` `MAX_USER_SIZE` and `MAX_DOCUMENT_NESTING`), the bounds
/// `packages/embedded/src/lib/size.ts` and `runtime/value.ts` measure in TypeScript.
pub struct DocumentSize;

impl DocumentSize {
    /// The largest document Convex stores.
    pub const MAX_BYTES: usize = 1 << 20;

    /// The deepest a stored document may nest.
    pub const MAX_NESTING: usize = 16;

    /// The shortest hosted id a table's documents carry (`packages/embedded/src/lib/table.ts`).
    pub const SHORTEST_ID: usize = 31;

    /// What `_creationTime` adds to a document (`"_creationTime"`, its terminator and a float).
    pub const CREATION_BYTES: usize = 14 + 9;

    /// What an `_id` of a hosted id `length` characters long adds to a document (`"_id"`, its
    /// terminator, and the string's marker, text and terminator).
    #[must_use]
    pub const fn id(length: usize) -> usize {
        4 + 2 + length
    }

    /// Convex's refusal of a document `bytes` long, its sizes in `humansize`'s `BINARY` format,
    /// or `None` when it fits.
    #[must_use]
    pub fn refusal(bytes: usize) -> Option<String> {
        (bytes > Self::MAX_BYTES).then(|| Self::refused(bytes))
    }

    /// Convex's refusal of a document nested `nesting` levels deep, or `None` when within.
    #[must_use]
    pub fn nested(nesting: usize) -> Option<String> {
        (nesting > Self::MAX_NESTING).then(|| Self::overnested(nesting))
    }

    #[cold]
    #[inline(never)]
    fn overnested(nesting: usize) -> String {
        format!(
            "Document is too nested (nested {nesting} levels deep > maximum nesting {})",
            Self::MAX_NESTING
        )
    }

    #[cold]
    #[inline(never)]
    fn refused(bytes: usize) -> String {
        format!(
            "Value is too large ({} > maximum size {})",
            Self::format(bytes),
            Self::format(Self::MAX_BYTES)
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
