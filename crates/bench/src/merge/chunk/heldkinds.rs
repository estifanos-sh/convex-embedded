//! Lane 7's held gates for every kind (`storage::held::Containers`): offline whole-value writes
//! held as pending records over each container's head, a deployment folding a call of them every
//! 512 under the bound (its chunks re-keyed), each answer installed as a clean jump, and the
//! field read back from its store after a reopen, at N and 10N.

use sequence::Kind;
use sequence::chunk::fold::{Bound, Content, Edited, Fold};
use sequence::chunk::key::Inc;
use serde_json::{Value, json};
use storage::held::{Containers, Docs, Head};
use storage::{EmbeddedStore, FieldAt};
use value::Object;

use super::world::{Out, Random, ratio};

const BOUND: Bound = Bound {
    bytes: 4096,
    chars: usize::MAX,
    runs: Bound::RUNS,
};

const OWN: u32 = 1;

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
fn held(error: storage::StorageError) -> String {
    error.to_string()
}

/// The deployment's copy of the field: each container's docs, folded under the bound.
struct Hosted {
    addresses: Vec<Vec<String>>,
    contents: Vec<Content>,
    kinds: Vec<Kind>,
    docs: Vec<Docs>,
    next: Inc,
    version: u32,
    rekeys: usize,
}

impl Hosted {
    fn new(field: &Containers) -> Self {
        Self {
            addresses: field.addresses.clone(),
            contents: field.contents.clone(),
            kinds: field.kinds.clone(),
            docs: field.head.clone(),
            next: 2,
            version: 0,
            rekeys: 0,
        }
    }

    /// Folds `records` of writer `OWN` and answers what each container replaced.
    fn fold(&mut self, records: &[(i64, Vec<Edited>)]) -> Out<Vec<(Vec<String>, Head)>> {
        self.version += 1;
        let mut heads = Vec::new();
        for (at, address) in self.addresses.iter().enumerate() {
            let ops: Vec<&Edited> = records
                .iter()
                .flat_map(|(_, edits)| edits.iter())
                .filter(|edited| edited.address == *address)
                .collect();
            if ops.is_empty() {
                continue;
            }
            let (Some(docs), Some(content), Some(kind)) = (
                self.docs.get_mut(at),
                self.contents.get(at),
                self.kinds.get(at),
            ) else {
                return Err("a container the field does not declare".to_owned());
            };
            let maps = docs.maps.clone();
            let router = docs.router.clone();
            let index = docs.index.clone();
            let directory = docs.directory.clone();
            let mut reader = docs.clone();
            let mut fold = Fold::new(*content, router, &maps, &mut reader);
            fold = match content {
                Content::List => fold.indexed(index),
                Content::Keyed => fold.keyed(directory, kind.clone()),
                Content::Text | Content::Marks => fold,
                Content::Tree => return Err("the held kinds gate folds no tree".to_owned()),
            };
            for edited in ops {
                if let Some(refused) = fold.record(&edited.ops, OWN).map_err(|e| e.to_string())? {
                    return Err(format!("an honest record refused: {refused}"));
                }
            }
            let folded = fold
                .finish(&BOUND, &mut self.next, self.version)
                .map_err(|e| e.to_string())?;
            self.rekeys += folded.maps.len();
            for map in &folded.maps {
                docs.chunks.remove(&map.inc);
                docs.maps.insert(map.clone());
            }
            for chunk in &folded.chunks {
                docs.chunks.insert(chunk.inc, chunk.clone());
            }
            for ids in &folded.ids {
                docs.ids.insert(ids.number, ids.clone());
            }
            for slots in &folded.slots {
                docs.slots.insert(slots.number, slots.clone());
            }
            docs.router = folded.router.clone();
            docs.index = folded.index.clone();
            docs.directory = folded.directory.clone();
            heads.push((
                address.clone(),
                Head {
                    router: folded.router,
                    chunks: folded.chunks,
                    ids: folded.ids,
                    slots: folded.slots,
                    index: folded.index,
                    directory: folded.directory,
                    maps: folded.maps,
                },
            ));
        }
        Ok(heads)
    }
}

/// The field's value of `name` after `edits` of its items, one char or number each.
fn valued(name: &str, items: &[i64]) -> value::Value {
    let text = || {
        items
            .iter()
            .map(|item| char::from(b'a' + u8::try_from(item.rem_euclid(26)).unwrap_or(0)))
            .collect::<String>()
    };
    match name {
        "rich" => {
            let mut object = Object::with_capacity(2);
            object.insert("marks", value::Value::Array(Vec::new()));
            object.insert("text", value::Value::String(text()));
            value::Value::Object(object)
        }
        "list" => value::Value::Array(
            items
                .iter()
                .map(|item| value::Value::Int64(*item))
                .collect(),
        ),
        _ => value::Value::String(text()),
    }
}

fn kind_of(name: &str) -> Kind {
    match name {
        "rich" => Kind::Rich,
        "list" => Kind::List(Box::new(Kind::Value)),
        _ => Kind::Text,
    }
}

/// Every record's counter and ops, in counter order.
fn pending(field: &Containers) -> Vec<(i64, Vec<Edited>)> {
    field
        .records
        .values()
        .map(|record| (record.counter, record.edits.clone()))
        .collect()
}

/// A field of kind `name` held in a store through `writes` offline writes, flushed every 64,
/// with a call of 64 folded by the deployment every 512 and installed as a clean jump; then the
/// store closed and opened again. Red unless every jump left the value the device wrote, and the
/// reopened field reads the same value with the same records.
fn row(name: &str, writes: usize) -> Out<Value> {
    let mut random = Random::new(23);
    let dir = std::env::temp_dir().join(format!("bench-held-kinds-{name}-{writes}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let at = FieldAt::new("notes", "notes|row", name);
    let store = super::held::opened(&db)?;
    let mut field = Containers::empty(kind_of(name)).map_err(held)?;
    let mut hosted = Hosted::new(&field);
    let mut items: Vec<i64> = Vec::new();
    let (mut flushes, mut records_written, mut bytes_written) = (0usize, 0usize, 0usize);
    let (mut jumps, mut jumped_wrong, mut folded) = (0usize, 0usize, 0usize);
    let mut flush = |field: &mut Containers, store: &EmbeddedStore| -> Out<()> {
        let flush = field.flush().map_err(held)?;
        flushes += 1;
        records_written += flush.records.len();
        bytes_written += flush.head.len()
            + flush
                .docs
                .iter()
                .map(|(_, _, _, bytes)| bytes.as_ref().map_or(0, Vec::len))
                .sum::<usize>()
            + flush
                .records
                .iter()
                .map(|(_, bytes)| bytes.as_ref().map_or(0, Vec::len))
                .sum::<usize>();
        store.held().write(at, &flush).map_err(held)
    };
    for index in 0..writes {
        let place = random.below(items.len() + 1);
        if index % 5 == 4 && place > 0 {
            items.remove(place - 1);
        } else {
            items.insert(place, i64::try_from(random.below(1000)).unwrap_or(0));
        }
        let written = valued(name, &items);
        let version = field.sequence;
        field.write(&written, version, 0).map_err(held)?;
        if index % 512 == 511 {
            let sent = field.send(64);
            let heads = hosted.fold(&sent)?;
            field.jump(heads, Some(OWN)).map_err(held)?;
            for (counter, _) in &sent {
                field.forget(*counter);
                folded += 1;
            }
            jumps += 1;
            if field.read().map_err(held)? != written {
                jumped_wrong += 1;
            }
        }
        if index % 64 == 63 {
            flush(&mut field, &store)?;
        }
    }
    flush(&mut field, &store)?;
    let live = field.read().map_err(held)?;
    let live_folds = field.folds;
    store.close().map_err(held)?;
    drop(store);
    let store = super::held::opened(&db)?;
    let stored = store
        .held()
        .read(at)
        .map_err(held)?
        .ok_or("no held field stored")?;
    let (usage, opened) = crate::HEAP.measure(|| Containers::open(kind_of(name), &stored));
    let mut opened = opened.map_err(held)?;
    let reread = opened.read().map_err(held)?;
    let same = reread == live
        && reread == valued(name, &items)
        && pending(&opened) == pending(&field)
        && (opened.own, opened.counter, opened.offs) == (field.own, field.counter, field.offs);
    let stored_bytes: usize = stored.records.iter().map(|(_, bytes)| bytes.len()).sum();
    store.close().map_err(held)?;
    std::fs::remove_dir_all(&dir).ok();
    let per = |n: u64| ratio(usize::try_from(n).unwrap_or(usize::MAX), writes);
    Ok(json!({
        "held": "kinds",
        "kind": name,
        "writes": writes,
        "pending": field.records.len(),
        "folded": folded,
        "jumps": jumps,
        "jumpedWrong": jumped_wrong,
        "rekeys": hosted.rekeys,
        "same": same,
        "flushes": flushes,
        "recordsWritten/write": ratio(records_written, writes),
        "bytesWritten/write": ratio(bytes_written, writes),
        "folds/write": per(live_folds.records),
        "rebuilt": live_folds.rebuilt,
        "reopenFolds/write": per(opened.folds.records),
        "storedBytes/write": ratio(stored_bytes, writes),
        "docsRead": stored.docs.len(),
        "residentBytes/write": ratio(usize::try_from(usage.live).unwrap_or(0), writes),
    }))
}

/// Each kind's rows at N and 10N; a kind the engine does not fold yet answers its refusal.
pub(super) fn run(red: &mut Vec<String>) {
    for name in ["text", "rich", "list"] {
        let rows = row(name, 1000).and_then(|small| Ok((small, row(name, 10_000)?)));
        let (small, large) = match rows {
            Ok(rows) => rows,
            Err(refused) => {
                println!(
                    "{}",
                    json!({ "held": "kinds", "kind": name, "refused": refused })
                );
                if name == "text" {
                    red.push(format!("kinds {name}: {refused}"));
                }
                continue;
            }
        };
        println!("{small}\n{large}");
        super::held::grown(
            red,
            &format!("kinds {name}"),
            &small,
            &large,
            &[
                "recordsWritten/write",
                "bytesWritten/write",
                "folds/write",
                "reopenFolds/write",
                "storedBytes/write",
            ],
        );
        for line in [&small, &large] {
            if line.get("same") != Some(&Value::Bool(true)) {
                red.push(format!(
                    "kinds {name}: a reopen read other than the live field"
                ));
            }
            if line.get("jumpedWrong") != Some(&json!(0)) {
                red.push(format!(
                    "kinds {name}: a clean jump moved the value the device wrote"
                ));
            }
        }
    }
}
