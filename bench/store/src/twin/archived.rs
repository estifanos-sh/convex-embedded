//! `bench-store twin archived`: a refused held record's archive is the after-image its device
//! showed once it was written (docs/spec/mutations/revisions.yaml, Shown), hand built where the
//! drawn histories do not reach: they refuse a record as it is written, never after a landing or
//! beside an earlier refusal, and never under the writer a copy of the store pushed. Each case
//! writes twice offline, a text `xya` then `xyab` on `xy`, a list `a` then `b` after its items
//! `x`, `y`, an object an item `a` then a plain key `b`, a text `y` taking `x` then `yb` while the
//! landing takes `x` too, and checks each refused record's archive
//! against what its write showed, an item's `_id` aside: the field's dictionary naming the
//! writer after the write renames the ids it minted (docs/spec/sync/peers.yaml, Indexed).
//!
//! - A landing since: another writer's `Z` (an object's item and plain key) lands before both are
//!   refused in one call.
//! - An earlier refusal: `xya` is refused in one call, `xyab` in the next.
//! - A copy's rows: a copy of the store under the same writer pushed `T` first, as a restored
//!   store's twin does (docs/spec/sync/reclaim.yaml, Rotate), and its row lands before the
//!   refusal; and again with the store closed and opened between the writes and the landing.
//!   The device holds no push's answer, so the copy's answer waits while both writes are
//!   unanswered and the view shows them both until the refusal (docs/spec/sync/reclaim.yaml,
//!   Wait).
//! - Across a reopen: the landing since, or the earlier refusal, written to the store, which is
//!   closed and opened before the (later) refusal, so its archive is what the store kept.
//!
//! Each case counts the bytes the flush after the landing wrote: the head's documents it rewrote,
//! the landing kept for the pending records' archives, and the records' rows.

use remote::held::{Answer, Code, Settled, Verdict};
use storage::held::{Doc, Field, Mutation};
use value::{Object, Value};

use super::deployment::{Deployment, Ran, held};
use super::pairs::landed;
use super::{Device, NAME, Out, at};

/// A field's kind, its row's value, and each write the cases draw over a view: the device's first
/// and second, the other writer's landing and the copy's.
struct Shape {
    name: &'static str,
    kind: sequence::Kind,
    seed: Value,
    first: fn(&Value) -> Value,
    second: fn(&Value) -> Value,
    landing: fn(&Value) -> Value,
    copy: fn(&Value) -> Value,
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn item(k: &str) -> Value {
    let mut item = Object::with_capacity(1);
    item.insert("k", text(k));
    Value::Object(item)
}

/// `view`'s text with `added` after it, or before it when `first`.
fn texted(view: &Value, added: &str, first: bool) -> Value {
    let held = match view {
        Value::String(held) => held.as_str(),
        _ => "",
    };
    if first {
        text(&format!("{added}{held}"))
    } else {
        text(&format!("{held}{added}"))
    }
}

/// `view`'s text without its first `taken`.
fn untexted(view: &Value, taken: &str) -> Value {
    let held = match view {
        Value::String(held) => held.as_str(),
        _ => "",
    };
    text(&held.replacen(taken, "", 1))
}

/// `items` with an item `k` last, or first when `first`.
fn listed(items: &Value, k: &str, first: bool) -> Value {
    let mut items = match items {
        Value::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    items.insert(if first { 0 } else { items.len() }, item(k));
    Value::Array(items)
}

/// `view`'s object with `key` set to `value` and, given `k`, its `items` holding an item `k`
/// first.
fn keyed(view: &Value, key: Option<(&str, &str)>, k: Option<(&str, bool)>) -> Value {
    let mut held = match view {
        Value::Object(fields) => fields.clone(),
        _ => Object::new(),
    };
    if let Some((key, value)) = key {
        held.insert(key, text(value));
    }
    if let Some((k, first)) = k {
        let items = held
            .get("items")
            .cloned()
            .unwrap_or(Value::Array(Vec::new()));
        held.insert("items", listed(&items, k, first));
    }
    Value::Object(held)
}

fn shapes() -> Vec<Shape> {
    let item_kind = || Box::new(sequence::Kind::Map(Vec::new()));
    let mut object = Object::with_capacity(4);
    object.insert("title", text("xy"));
    object.insert("items", Value::Array(vec![item("x"), item("y")]));
    object.insert("nodes", Value::Array(Vec::new()));
    let mut meta = Object::with_capacity(1);
    meta.insert("note", text(""));
    object.insert("meta", Value::Object(meta));
    vec![
        Shape {
            name: "text",
            kind: sequence::Kind::Text,
            seed: text("xy"),
            first: |view| texted(view, "a", false),
            second: |view| texted(view, "b", false),
            landing: |view| texted(view, "Z", true),
            copy: |view| texted(view, "T", false),
        },
        Shape {
            name: "text taken",
            kind: sequence::Kind::Text,
            seed: text("xy"),
            first: |view| untexted(view, "x"),
            second: |view| texted(view, "b", false),
            landing: |view| untexted(view, "x"),
            copy: |view| texted(view, "T", false),
        },
        Shape {
            name: "list",
            kind: sequence::Kind::List(item_kind()),
            seed: Value::Array(vec![item("x"), item("y")]),
            first: |view| listed(view, "a", false),
            second: |view| listed(view, "b", false),
            landing: |view| listed(view, "Z", true),
            copy: |view| listed(view, "T", false),
        },
        Shape {
            name: "object",
            kind: sequence::Kind::Map(vec![
                ("title".to_owned(), sequence::Kind::Text),
                ("items".to_owned(), sequence::Kind::List(item_kind())),
                ("nodes".to_owned(), sequence::Kind::Tree(item_kind())),
                (
                    "meta".to_owned(),
                    sequence::Kind::Map(vec![("note".to_owned(), sequence::Kind::Text)]),
                ),
            ]),
            seed: Value::Object(object),
            first: |view| keyed(view, None, Some(("a", false))),
            second: |view| keyed(view, Some(("b", "2")), None),
            landing: |view| keyed(view, Some(("Z", "z")), Some(("Z", true))),
            copy: |view| keyed(view, Some(("T", "t")), None),
        },
    ]
}

/// `value` without any item's `_id`.
fn plain(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(plain).collect()),
        Value::Object(fields) => {
            let mut out = Object::with_capacity(fields.len());
            for (key, field) in fields.iter().filter(|(key, _)| *key != "_id") {
                out.insert(key, plain(field));
            }
            Value::Object(out)
        }
        _ => value.clone(),
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => format!("\"{text}\""),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(shown).collect::<Vec<_>>().join(",")
        ),
        Value::Object(fields) if fields.len() == 1 && fields.get("k").is_some() => {
            fields.get("k").map_or_else(String::new, |k| match k {
                Value::String(k) => k.clone(),
                _ => "?".to_owned(),
            })
        }
        Value::Object(fields) => {
            let entries: Vec<String> = fields
                .iter()
                .filter(|(key, _)| !matches!(*key, "nodes" | "meta"))
                .map(|(key, field)| format!("{key}:{}", shown(field)))
                .collect();
            format!("{{{}}}", entries.join(","))
        }
        _ => "?".to_owned(),
    }
}

/// The device's write drawn by `next` over its view, its record's counter and the view it
/// showed.
fn written(device: &mut Device, next: fn(&Value) -> Value) -> Out<(i64, Value)> {
    let view = device.read()?;
    let field = device.field()?;
    let version = field.sequence();
    let counter = field
        .write(&next(&view), version, (0, Mutation::default()), &mut || {
            Ok(true)
        })
        .map_err(held)?
        .ok_or("the write changed nothing")?;
    device.held.author(NAME, counter, 0);
    device.persist()?;
    Ok((counter, plain(&device.read()?)))
}

/// One call carrying `counters`, each refused: the archive each refusal keeps.
fn refused(device: &mut Device, counters: &[i64], ts: u64) -> Out<Vec<(i64, Value)>> {
    let mut cursor = None;
    let mut fence = false;
    let mut entries = Vec::with_capacity(counters.len());
    for counter in counters {
        let minted = device
            .held
            .minted(&mut device.fields, NAME, *counter, &mut cursor)
            .map_err(|error| format!("its mint: {error}"))?;
        fence |= minted.3;
        entries.push((NAME.to_owned(), *counter));
    }
    device
        .held
        .fly(&mut device.fields, &entries, fence)
        .map_err(|error| format!("its call: {error}"))?;
    let settled = device
        .held
        .answer(
            &mut device.fields,
            Answer::Ran {
                ts,
                verdicts: vec![Verdict::Refused(Code::Rejected); counters.len()],
                chunks: Vec::new(),
            },
        )
        .map_err(|error| format!("its answer: {error}"))?;
    device.persist()?;
    Ok(settled
        .into_iter()
        .filter_map(|each| match each {
            Settled::Refused { counter, shown, .. } => Some((counter, plain(&shown))),
            Settled::Folded { .. } | Settled::Replaced { .. } => None,
        })
        .collect())
}

/// What the device's field keeps for its pending records' images: the landings kept; a text's
/// images of records a record before them left too.
fn kept(device: &mut Device) -> Out<String> {
    Ok(match device.field()? {
        Field::Text(chars) => format!(
            "{} landings, {} images",
            chars.arrived.len(),
            chars.images.len()
        ),
        Field::Kinds(containers) => format!("{} landings", containers.trailing()),
    })
}

/// The field's flush written as the store's commit writes it: the bytes of the head's documents,
/// of the kept landings and of the records' rows it wrote.
fn persisted(device: &mut Device) -> Out<(usize, usize, usize)> {
    let flush = device.field()?.flush().map_err(held)?;
    let bytes = |landing: bool| -> usize {
        flush
            .docs
            .iter()
            .filter(|(_, doc, ..)| (*doc == Doc::Landed) == landing)
            .filter_map(|(.., bytes)| bytes.as_ref())
            .map(Vec::len)
            .sum()
    };
    let (docs, landings) = (bytes(false), bytes(true));
    let rows = flush
        .records
        .iter()
        .filter_map(|(_, bytes)| bytes.as_ref())
        .map(Vec::len)
        .sum();
    let store = device.store.as_ref().ok_or("no store")?;
    store.held().write(at(), &flush).map_err(held)?;
    Ok((docs, landings, rows))
}

/// The copy's write drawn by `next` pushed and applied.
fn pushed(copy: &mut Device, deployment: &mut Deployment, next: fn(&Value) -> Value) -> Out<()> {
    landed(copy, deployment)?;
    let (counter, _) = written(copy, next)?;
    let mut cursor = None;
    let minted = copy
        .held
        .minted(&mut copy.fields, NAME, counter, &mut cursor)
        .map_err(|error| format!("its mint: {error}"))?;
    let call = copy
        .held
        .fly(&mut copy.fields, &[(NAME.to_owned(), counter)], minted.3)
        .map_err(|error| format!("its call: {error}"))?;
    let verdicts = deployment.push(
        (copy.index, copy.writer.tie()),
        (call.records.as_slice(), call.pairs.as_slice()),
        (
            &std::collections::BTreeSet::new(),
            &|_| Ran::As,
            &i64::unsigned_abs,
            &|_| 0,
        ),
        &mut |_, expected| expected.clone(),
    )?;
    if verdicts.iter().any(|verdict| *verdict != Verdict::Applied) {
        return Err(format!("the copy's push answered {verdicts:?}"));
    }
    Ok(())
}

/// The device's store closed and opened again.
fn reopen(device: &mut Device, kind: &sequence::Kind) -> Out<()> {
    let writer = device.writer;
    match device.reopen(kind, true, &mut |index| (writer, index))? {
        Some(lost) => Err(lost),
        None => Ok(()),
    }
}

/// One case: whether every archive is the after-image its write showed.
fn case(shape: &Shape, name: &str, dir: &std::path::Path) -> Out<bool> {
    let kind = &shape.kind;
    let mut deployment = Deployment::new(kind.clone(), NAME, shape.seed.clone());
    deployment.start()?;
    let mut device = Device::new(kind, &shape.seed, 1, &dir.join("device"))?;
    deployment.name(1, device.writer.tie());
    landed(&mut device, &deployment)?;
    if name.starts_with("a copy's rows") {
        let mut copy = Device::new(kind, &shape.seed, 1, &dir.join("copy"))?;
        pushed(&mut copy, &mut deployment, shape.copy)?;
    }
    let first = written(&mut device, shape.first)?;
    let second = written(&mut device, shape.second)?;
    let reopened = name.ends_with("across a reopen");
    if name.starts_with("a landing") {
        deployment.outside(&mut |view| (shape.landing)(view))?;
    }
    if name.starts_with("a copy's rows") && reopened {
        reopen(&mut device, kind)?;
    }
    device.held.heard = Some((device.writer, 0));
    let (landing, _) = landed(&mut device, &deployment)?;
    let (docs, landings, rows) = persisted(&mut device)?;
    let view = plain(&device.read()?);
    let held = kept(&mut device)?;
    if name.starts_with("a landing") && reopened {
        reopen(&mut device, kind)?;
    }
    let ts = u64::from(deployment.version) + 1;
    let archives = if name.starts_with("an earlier refusal") {
        let mut archives = refused(&mut device, &[first.0], ts)?;
        if reopened {
            reopen(&mut device, kind)?;
        }
        archives.extend(refused(&mut device, &[second.0], ts + 1)?);
        archives
    } else {
        refused(&mut device, &[first.0, second.0], ts)?
    };
    let left = kept(&mut device)?;
    let settled = plain(&device.read()?);
    let copied = name.starts_with("a copy's rows");
    let shows = !copied || view == second.1;
    let expected = [first, second];
    let exact = landing.is_empty()
        && shows
        && archives.len() == expected.len()
        && expected.iter().all(|(counter, image)| {
            archives
                .iter()
                .any(|(archived, shown)| archived == counter && shown == image)
        });
    let each = |pairs: &[(i64, Value)]| {
        pairs
            .iter()
            .map(|(counter, value)| format!("#{counter} {}", shown(value)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "archived: {} {name}: showed {}, landed {}{} (kept {held}; after {left}; the landing's flush \
         wrote {docs} B of documents, {landings} B of kept landings, {rows} B of rows), archived {}, \
         then {}: {}",
        shape.name,
        each(&expected),
        shown(&view),
        if landing.is_empty() {
            String::new()
        } else {
            format!(" refusing [{}]", landing.join(", "))
        },
        each(&archives),
        shown(&settled),
        if !shows {
            "MISBUILT: the copy's rows landed over a pending write (docs/spec/sync/reclaim.yaml, Wait)"
        } else if exact {
            "exact"
        } else {
            "MISBUILT: an archive is not the after-image its write showed"
        }
    );
    Ok(exact)
}

/// `twin archived`: each shape's cases' archives against what each write showed.
pub(super) fn archived() -> bool {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-archived-{}", std::process::id()));
    let mut exact = true;
    for shape in shapes() {
        for name in [
            "a landing since",
            "an earlier refusal",
            "a copy's rows",
            "a copy's rows across a reopen",
            "a landing across a reopen",
            "an earlier refusal across a reopen",
        ] {
            std::fs::remove_dir_all(&dir).ok();
            exact &= case(&shape, name, &dir).unwrap_or_else(|error| {
                println!("archived: {} {name}: threw {error}", shape.name);
                false
            });
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    exact
}
