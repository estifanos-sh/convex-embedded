use value::{Domain, Hasher, Hex};

#[must_use]
pub fn reference(table: &str, lineage: &str, field: &str) -> String {
    spelled_reference(table, lineage, field).to_string()
}

#[must_use]
pub(crate) fn spelled_reference(table: &str, lineage: &str, field: &str) -> value::Spelled {
    let parts = [table, lineage, field];
    let body = parts.iter().map(|part| 4 + part.len()).sum::<usize>();
    let mut hasher = Hasher::new(Domain::FIELD_LINEAGE_KEY);
    hasher
        .fixed(&[0])
        .fixed(&u32::try_from(body).unwrap_or(u32::MAX).to_be_bytes());
    for part in parts {
        hasher.bytes(part.as_bytes());
    }
    Hex::spelled(&hasher.finish())
}
