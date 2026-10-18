//! `ties` (search tie-break): rows of one table with one title and one creation time, so a search
//! scores and dates them alike, some mapped to hosted ids (pulled, or minted and uploaded), some
//! held under their minted ids alone. A search orders them as Convex's `PostingListMatch` does:
//! the hosted ones by their internal ids' sixteen bytes, greatest first, and the rest after every
//! one of them; and a page past each of them, by its cursor, starts right after it.

use std::path::Path;

use storage::{
    CommitOptions, DocWrite, EmbeddedStore, IdMapping, IdMappingContent, IndexDef, SearchKey,
    SearchSpec, StorageError, StoreSchema, TableDef, TablePlacement, WriteBatch,
};
use value::{Object, Value};

use super::{fresh, Random};

const TABLE: &str = "titles";
/// The deployment table number the hosted ids name: one whose varint takes two bytes.
const NUMBER: u32 = 10_031;
const ROWS: usize = 40;

/// Base32 text of `number`'s varint, `internal` and their Fletcher-16 checksum, as convex-backend
/// `id_v6.rs` spells a document id.
pub(crate) fn hosted(number: u32, internal: [u8; 16]) -> String {
    const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let mut bytes = Vec::new();
    let mut rest = number;
    loop {
        let low = u8::try_from(rest & 0x7F).unwrap_or(0);
        rest >>= 7;
        if rest == 0 {
            bytes.push(low);
            break;
        }
        bytes.push(low | 0x80);
    }
    bytes.extend_from_slice(&internal);
    let (mut low, mut high) = (0u8, 0u8);
    for byte in &bytes {
        low = low.wrapping_add(*byte);
        high = high.wrapping_add(low);
    }
    bytes.extend_from_slice(&[low, high]);
    let (mut out, mut held, mut bits) = (String::new(), 0u32, 0u32);
    for byte in bytes {
        held = (held << 8 | u32::from(byte)) & 0xFFFF;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(ALPHABET[((held >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(ALPHABET[((held << (5 - bits)) & 31) as usize]));
    }
    out
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![TableDef {
            name: TABLE.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: vec![IndexDef {
                name: "search_title".to_owned(),
                fields: vec!["title".to_owned()],
                columns: None,
            }],
        }],
    }
}

/// The rows' minted ids, and the internal ids of those mapped to hosted ids.
type Held = Vec<(String, Option<[u8; 16]>)>;

fn seeded(store: &EmbeddedStore, random: &mut Random) -> Result<Held, StorageError> {
    let data = Value::Object(Object::from([(
        "title",
        Value::String("sync cache".to_owned()),
    )]))
    .encode();
    let mut held = Vec::new();
    let mut batch = WriteBatch::default();
    for _ in 0..ROWS {
        let mut minted = [0u8; 16];
        let mut internal = [0u8; 16];
        for byte in minted.iter_mut().chain(internal.iter_mut()) {
            *byte = u8::try_from(random.next() & 0xFF).unwrap_or(0);
        }
        let id = format!("{TABLE}|{}", value::Hex::encode(&minted));
        batch.doc_writes.push(DocWrite {
            table: TABLE.to_owned(),
            id: id.clone(),
            data: data.clone().into(),
            creation_time: 1_000.0,
            insert: true,
        });
        let mapped = !random.next().is_multiple_of(3);
        if mapped {
            batch.id_mappings.push(IdMapping {
                table: TABLE.to_owned(),
                local_id: id.clone(),
                mapping: IdMappingContent::Mapped {
                    convex_id: hosted(NUMBER, internal),
                },
                created_time: 1,
                updated_time: 1,
            });
        }
        held.push((id, mapped.then_some(internal)));
    }
    store.doc().commit(batch, CommitOptions::default())?;
    Ok(held)
}

fn spec(after: Option<SearchKey>) -> SearchSpec<'static> {
    SearchSpec {
        table: TABLE.to_owned(),
        index: "search_title".to_owned(),
        query: "sync".to_owned(),
        filters: Vec::new(),
        filter_values: None,
        after,
        staged: Vec::new(),
        deleted: Vec::new(),
    }
}

pub(crate) fn ties(dir: &Path) -> Result<(), StorageError> {
    let inputs = crate::inputs::Inputs::open()?;
    let store = EmbeddedStore::open(
        &fresh(dir, "ties"),
        "selector",
        "identity",
        inputs.entropy,
        inputs.now,
    )?;
    store.setup(&schema())?;
    let mut random = Random(0x7135);
    let mut held = seeded(&store, &mut random)?;
    // Convex's order: the hosted rows by internal id, greatest first, then the rows no hosted id
    // names, which Convex has not seen and the device orders by their ids, greatest first.
    held.sort_by(|left, right| {
        right
            .1
            .is_some()
            .cmp(&left.1.is_some())
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| right.0.cmp(&left.0))
    });
    let expected: Vec<String> = held.iter().map(|(id, _)| id.clone()).collect();
    let ranked = store.doc().search().read(&spec(None), 0, None)?;
    let ordered = ranked.ids == expected;
    let mut paged = true;
    for (at, id) in expected.iter().enumerate() {
        let after = SearchKey {
            score: ranked.scores.get(at).copied().unwrap_or_default(),
            creation_time: 1_000.0,
            id: id.clone(),
        };
        let rest = store.doc().search().read(&spec(Some(after)), 0, None)?;
        paged &= rest.ids == expected[at + 1..];
    }
    let mapped = held
        .iter()
        .filter(|(_, internal)| internal.is_some())
        .count();
    println!(
        "ties rows={ROWS} hosted={mapped} minted={} scores-equal={} ordered-as-convex={ordered} pages-from-each-cursor={paged}",
        ROWS - mapped,
        ranked
            .scores
            .windows(2)
            .all(|pair| pair[0].to_bits() == pair[1].to_bits()),
    );
    if ordered && paged {
        Ok(())
    } else {
        Err(StorageError::Invariant(format!(
            "ties ordered {:?}, not {expected:?}",
            ranked.ids
        )))
    }
}
