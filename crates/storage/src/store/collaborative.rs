//! A collaborative field's name on the wire.

use value::{Domain, Hasher, Hex};

/// `fieldRef`: `H(field-lineage-key, 0x00 ‖ lp(lp(table) ‖ lp(lineage) ‖ lp(field)))`, in hex,
/// as the deployment names the field (`component/sequenced/lineage.ts`). A row this replica
/// inserts is its own lineage.
#[must_use]
pub fn reference(table: &str, lineage: &str, field: &str) -> String {
    let mut body = Vec::new();
    for part in [table, lineage, field] {
        let length = u32::try_from(part.len()).unwrap_or(u32::MAX);
        body.extend_from_slice(&length.to_be_bytes());
        body.extend_from_slice(part.as_bytes());
    }
    let mut hasher = Hasher::new(Domain::FIELD_LINEAGE_KEY);
    hasher.fixed(&[0]).bytes(&body);
    Hex::encode(&hasher.finish())
}
