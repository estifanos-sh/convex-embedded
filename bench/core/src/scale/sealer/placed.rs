//! The `sealer` row's placed envelopes: a mutation's page places each sealed envelope of a row by
//! walking the row's fields once, so what it walks for one sealed field stays flat as a table's
//! sealed fields grow tenfold (docs/spec/fields/sealed.yaml, Opened; Principle 7).

use value::Value;

use super::TABLE;
use kernel::Placer;

/// The sealed fields of one table, at `n` and `10n`.
const FIELDS: (u64, u64) = (50, 500);

/// The table whose rows seal `fields` envelopes, each to the row's vault.
const SEALED: &str = "ledgers";

fn name(at: u64) -> String {
    format!("sealed{at:04}")
}

/// A schema whose `SEALED` table seals `fields` fields to the vault its `vault` field names.
fn schema(fields: u64) -> binding::Schema {
    let table = |name: &str, sealed: Option<Vec<binding::SealedFieldDef>>| binding::TableDef {
        name: name.to_owned(),
        placement: binding::Placement::Replicated,
        columns: Vec::new(),
        merge_fields: None,
        sealed_fields: sealed,
        readers: None,
        keyed: None,
        audience: None,
        scope: None,
        document: None,
        indexes: Vec::new(),
        search_indexes: None,
        vector_indexes: None,
    };
    let sealed = (0..fields)
        .map(|at| binding::SealedFieldDef {
            field: name(at),
            audience: "vault".to_owned(),
            table: TABLE.to_owned(),
            validator: r#"{"type":"string"}"#.to_owned(),
        })
        .collect();
    binding::Schema {
        hash: "0".repeat(64),
        tables: vec![table(TABLE, None), table(SEALED, Some(sealed))],
    }
}

/// The row entries one row's placing walked for each of its `fields` sealed envelopes.
fn walked(fields: u64) -> Result<u64, String> {
    let mut row = value::Object::new();
    row.insert("vault", Value::String("vault".to_owned()));
    for at in 0..fields {
        row.insert(name(at).as_str(), Value::Bytes(vec![7; 8]));
    }
    let (placed, walked) =
        Placer::new(&schema(fields)).places(SEALED, &Value::Object(row).encode())?;
    if u64::try_from(placed).ok() != Some(fields) {
        return Err(format!("sealer: {placed} of {fields} envelopes placed"));
    }
    Ok(walked / fields)
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let counts = (walked(FIELDS.0)?, walked(FIELDS.1)?);
    let held = counts.1 <= 2 * counts.0.max(1);
    lines.push(super::super::gate(
        "sealer: a page's places of a row sealing n fields",
        "read",
        "entries walked a field",
        FIELDS,
        counts,
        "<= 2x",
        held,
    ));
    Ok(held)
}
