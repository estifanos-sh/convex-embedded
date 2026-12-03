//! A collaborative field's name on the wire.

use value::{Domain, Hasher, Hex};

/// `fieldRef`: `H(field-lineage-key, 0x00 ‖ lp(lp(table) ‖ lp(lineage) ‖ lp(field)))`, in hex,
/// as the deployment names the field (`component/sequenced/lineage.ts`). A row this replica
/// inserts is its own lineage.
#[must_use]
pub fn reference(table: &str, lineage: &str, field: &str) -> String {
    let parts = [table, lineage, field];
    let body = parts.iter().map(|part| 4 + part.len()).sum::<usize>();
    let mut hasher = Hasher::new(Domain::FIELD_LINEAGE_KEY);
    hasher
        .fixed(&[0])
        .fixed(&u32::try_from(body).unwrap_or(u32::MAX).to_be_bytes());
    for part in parts {
        hasher.bytes(part.as_bytes());
    }
    Hex::encode(&hasher.finish())
}
