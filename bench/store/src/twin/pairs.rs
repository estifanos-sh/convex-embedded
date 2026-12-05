//! `bench-store twin pairs`: the re-key of a seed of another value than the log was born from,
//! hand built where the drawn histories cannot reach it (docs/spec/fields/log.yaml, Unlanded). A
//! twin history's list items each hold a token no other item holds, so a drawn history never
//! offers two items alike in one field and another; each case here does: a device seeds the row,
//! a plain write moves it, another device's start is born from the moved value, and the device's
//! write over its seed lands on that log. A write touches its item only where the two values pair
//! it exactly; one that writes onto an item they do not is refused, kept as a `rejected` revision,
//! as is a drop of one the log holds an item alike of, and its drop of one the log holds nothing
//! alike of does nothing. An item it places follows the nearest kept item before it.
//!
//! `twin rekey <size> <records> [foreign] [tree]` counts a landing that re-keys `records` unsent
//! records on a list, or a tree, of `size` items: its allocations, blocks and bytes.
//!
//! `twin repointed`: a tree's write whose handler read before a landing that cut a chunk of it,
//! which a drawn history never writes (its writes read at the head): the write's base takes the
//! tree back to the router the landing replaced, and its nodes' keys are read through the maps
//! that stood with that router (docs/spec/fields/log.yaml, Repointed).

use remote::held::{Settled, Transition};
use storage::held::{Field, Mutation};
use value::{Object, Value};

use super::deployment::{Deployment, held};
use super::{Device, Kind, NAME, Out};

fn item(fields: &[(&str, Value)]) -> Value {
    let mut item = Object::with_capacity(fields.len());
    for (key, value) in fields {
        item.insert(*key, value.clone());
    }
    Value::Object(item)
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn number(n: f64) -> Value {
    Value::Float64(n)
}

fn plain(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|each| match each {
                    Value::Object(fields) => {
                        let mut out = Object::with_capacity(fields.len());
                        for (key, field) in fields.iter() {
                            if key != "_id" && key != "parent" {
                                out.insert(key, field.clone());
                            }
                        }
                        Value::Object(out)
                    }
                    other => other.clone(),
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

fn shown(value: &Value) -> String {
    let Value::Array(items) = plain(value) else {
        return String::new();
    };
    let words: Vec<String> = items
        .iter()
        .map(|each| match each {
            Value::Object(fields) => {
                let parts: Vec<String> = fields
                    .iter()
                    .map(|(key, field)| match field {
                        Value::String(text) => format!("{key}:{text}"),
                        Value::Float64(n) => format!("{key}:{n}"),
                        _ => format!("{key}:?"),
                    })
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
            _ => "?".to_owned(),
        })
        .collect();
    format!("[{}]", words.join(" "))
}

/// A list's items in one order, so concurrent inserts between two kept items compare as a set.
fn sorted(value: &Value) -> Vec<Vec<u8>> {
    let mut items: Vec<Vec<u8>> = match value {
        Value::Array(items) => items.iter().map(Value::encode).collect(),
        _ => Vec::new(),
    };
    items.sort_unstable();
    items
}

/// One case: the row `seeded` a device seeds, the plain write's `moved` the field is born from,
/// and the device's write `wrote` over its view.
struct Case {
    name: &'static str,
    seeded: Value,
    moved: Value,
    wrote: &'static dyn Fn(&Value) -> Value,
    /// What the field shows once the write lands where the two values pair what it touched.
    exact: Value,
    /// Whether `exact`'s order is the order it lands in, its inserts between two kept items
    /// placed by the rule and not concurrent with another writer's.
    ordered: bool,
    /// Whether the landing refuses the write, kept as a `rejected` revision.
    refused: bool,
}

/// The device's own write over its view, its record's counter.
fn written(device: &mut Device, next: &Value) -> Out<i64> {
    let field = device.field()?;
    let version = field.sequence();
    let counter = field
        .write(next, version, (0, Mutation::default()), &mut || Ok(true))
        .map_err(held)?
        .ok_or("the write changed nothing")?;
    device.held.author(NAME, counter, 0);
    device.persist()?;
    Ok(counter)
}

/// The device lands the deployment's chunk answer, as the twin's `land` does; the refused
/// records named.
pub(super) fn landed(
    device: &mut Device,
    deployment: &Deployment,
) -> Out<(Vec<String>, heap::Usage)> {
    let page = deployment.page();
    let chunks = deployment.chunks(device.writer, device.index, None)?;
    let transition = Transition {
        ts: u64::from(deployment.version),
        pages: vec![(NAME.to_owned(), page)],
        rows: Vec::new(),
        chunks: vec![(NAME.to_owned(), chunks)],
        ..Transition::default()
    };
    let (usage, settled) =
        bench_trace::HEAP.measure(|| device.held.transition(&mut device.fields, transition));
    let settled = settled.map_err(|error| format!("its landing: {error}"))?;
    let refused = settled
        .into_iter()
        .filter_map(|each| match each {
            Settled::Refused { counter, code, .. } => Some(format!("#{counter} {code:?}")),
            Settled::Folded { .. } | Settled::Replaced { .. } => None,
        })
        .collect();
    Ok((refused, usage))
}

fn set(view: &Value, at: usize, key: &str, to: Value) -> Value {
    let mut next = view.clone();
    if let Value::Array(items) = &mut next
        && let Some(Value::Object(fields)) = items.get_mut(at)
    {
        fields.insert(key, to);
    }
    next
}

#[expect(
    clippy::too_many_lines,
    reason = "each case's three values, written out"
)]
fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "natural key: two items one name",
            seeded: Value::Array(vec![
                item(&[("k", text("a")), ("v", number(1.0))]),
                item(&[("k", text("b")), ("v", number(1.0))]),
            ]),
            moved: Value::Array(vec![
                item(&[("k", text("a")), ("v", number(5.0))]),
                item(&[("k", text("b")), ("v", number(1.0))]),
            ]),
            wrote: &|view| set(view, 0, "v", number(2.0)),
            exact: Value::Array(vec![
                item(&[("k", text("a")), ("v", number(5.0))]),
                item(&[("k", text("b")), ("v", number(1.0))]),
            ]),
            ordered: false,
            refused: true,
        },
        Case {
            name: "place: equal gaps",
            seeded: Value::Array(vec![
                item(&[("n", number(1.0))]),
                item(&[("n", number(2.0))]),
                item(&[("n", number(3.0))]),
            ]),
            moved: Value::Array(vec![
                item(&[("n", number(1.0))]),
                item(&[("n", number(7.0))]),
                item(&[("n", number(3.0))]),
            ]),
            wrote: &|view| set(view, 1, "w", number(1.0)),
            exact: Value::Array(vec![
                item(&[("n", number(1.0))]),
                item(&[("n", number(7.0))]),
                item(&[("n", number(3.0))]),
            ]),
            ordered: false,
            refused: true,
        },
        Case {
            name: "exact: moved, inserted and dropped around paired items",
            seeded: Value::Array(vec![
                item(&[("k", text("a"))]),
                item(&[("k", text("b"))]),
                item(&[("k", text("c"))]),
            ]),
            moved: Value::Array(vec![
                item(&[("k", text("c"))]),
                item(&[("k", text("a"))]),
                item(&[("k", text("z"))]),
                item(&[("k", text("b"))]),
            ]),
            wrote: &|view| {
                let mut next = set(view, 1, "v", number(1.0));
                if let Value::Array(items) = &mut next {
                    items.remove(2);
                    items.insert(1, item(&[("k", text("q"))]));
                }
                next
            },
            exact: Value::Array(vec![
                item(&[("k", text("a"))]),
                item(&[("k", text("q"))]),
                item(&[("k", text("z"))]),
                item(&[("k", text("b")), ("v", number(1.0))]),
            ]),
            ordered: false,
            refused: false,
        },
        Case {
            name: "drop: an item the log holds none alike of",
            seeded: Value::Array(vec![item(&[("k", text("a"))]), item(&[("k", text("b"))])]),
            moved: Value::Array(vec![
                item(&[("k", text("a"))]),
                item(&[("k", text("b")), ("v", number(5.0))]),
            ]),
            wrote: &|_| Value::Array(vec![item(&[("k", text("a"))]), item(&[("k", text("q"))])]),
            exact: Value::Array(vec![
                item(&[("k", text("a"))]),
                item(&[("k", text("q"))]),
                item(&[("k", text("b")), ("v", number(5.0))]),
            ]),
            ordered: true,
            refused: false,
        },
        Case {
            name: "place: others' items between two kept ones",
            seeded: Value::Array(vec![item(&[("k", text("a"))]), item(&[("k", text("b"))])]),
            moved: Value::Array(vec![
                item(&[("k", text("a"))]),
                item(&[("k", text("x"))]),
                item(&[("k", text("y"))]),
                item(&[("k", text("b"))]),
            ]),
            wrote: &|view| {
                let mut next = view.clone();
                if let Value::Array(items) = &mut next {
                    items.insert(1, item(&[("k", text("q"))]));
                }
                next
            },
            exact: Value::Array(vec![
                item(&[("k", text("a"))]),
                item(&[("k", text("q"))]),
                item(&[("k", text("x"))]),
                item(&[("k", text("y"))]),
                item(&[("k", text("b"))]),
            ]),
            ordered: true,
            refused: false,
        },
        Case {
            name: "drop: an item the log holds two alike of",
            seeded: Value::Array(vec![item(&[("k", text("a"))]), item(&[("k", text("a"))])]),
            moved: Value::Array(vec![
                item(&[("k", text("a"))]),
                item(&[("k", text("a"))]),
                item(&[("k", text("z"))]),
            ]),
            wrote: &|_| Value::Array(vec![item(&[("k", text("a"))])]),
            exact: Value::Array(vec![
                item(&[("k", text("a"))]),
                item(&[("k", text("a"))]),
                item(&[("k", text("z"))]),
            ]),
            ordered: true,
            refused: true,
        },
    ]
}

/// `twin pairs`: each case's landing, and whether it touched only what the values pair.
pub(super) fn pairs() -> Out<bool> {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-pairs-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let schema = Kind::List.schema();
    let mut exact = true;
    for case in cases() {
        let mut deployment = Deployment::new(schema.clone(), NAME, case.seeded.clone());
        let mut device = Device::new(&schema, &case.seeded, 1, &dir)?;
        deployment.name(1, device.writer.tie());
        deployment.plain(&mut |_| case.moved.clone())?;
        deployment.start()?;
        let view = device.read()?;
        let next = (case.wrote)(&view);
        let counter = written(&mut device, &next)?;
        let (refused, _) = landed(&mut device, &deployment)?;
        let after = device.read()?;
        let held = refused.is_empty() != case.refused
            && if case.ordered {
                plain(&after) == plain(&case.exact)
            } else {
                sorted(&plain(&after)) == sorted(&plain(&case.exact))
            };
        exact &= held;
        println!(
            "pairs: {}: seed {} moved {} wrote #{counter} {}: lands {} refusing [{}] -> {}",
            case.name,
            shown(&case.seeded),
            shown(&case.moved),
            shown(&next),
            shown(&after),
            refused.join(", "),
            if held {
                "exact"
            } else {
                "MISAPPLIED: the write touched an item the two values do not pair, placed one elsewhere, or was refused or not as the rule says"
            }
        );
        drop(device);
    }
    std::fs::remove_dir_all(&dir).ok();
    Ok(exact)
}

/// `twin rekey <size> <records> [foreign] [tree]`: a list, or a tree four nodes to a parent, of
/// `size` items seeded, the field born from the same value or (`foreign`) from one a plain write
/// moved, `records` unsent records keyed on the seed, and the landing that keys them again counted.
/// A record sets an item's `v`, or places one: a list's among the items, a tree's under a node.
pub(super) fn rekey(kind: Kind, size: usize, records: usize, foreign: bool) -> Out<heap::Usage> {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-rekey-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let schema = kind.schema();
    #[expect(clippy::cast_precision_loss, reason = "a seed's index, far below 2^52")]
    let seeded = Value::Array(
        (0..size)
            .map(|at| {
                let mut fields = vec![("k", text(&format!("t{at}"))), ("v", number(at as f64))];
                if kind == Kind::Tree && at > 0 {
                    fields.push(("parent", number(((at - 1) / 4) as f64)));
                }
                item(&fields)
            })
            .collect(),
    );
    let mut deployment = Deployment::new(schema.clone(), NAME, seeded.clone());
    let mut device = Device::new(&schema, &seeded, 1, &dir)?;
    deployment.name(1, device.writer.tie());
    if foreign {
        deployment.plain(&mut |row| {
            let mut next = row.clone();
            if let Value::Array(items) = &mut next {
                items.push(item(&[("k", text("moved"))]));
            }
            next
        })?;
    }
    deployment.start()?;
    for at in 0..records {
        let view = device.read()?;
        let Value::Array(items) = &view else {
            return Err("no list".to_owned());
        };
        let place = (at * 7919) % items.len().max(1);
        let under = match items.get(place) {
            Some(Value::Object(fields)) => fields.get("_id").cloned(),
            _ => None,
        };
        #[expect(clippy::cast_precision_loss, reason = "a record's index")]
        let next = if at % 2 == 0 {
            set(&view, place, "v", number(-(at as f64) - 1.0))
        } else {
            let mut next = view.clone();
            if let Value::Array(items) = &mut next {
                let token = ("k", text(&format!("w{at}")));
                match (kind, under) {
                    (Kind::Tree, Some(parent)) => items.push(item(&[token, ("parent", parent)])),
                    _ => items.insert(place, item(&[token])),
                }
            }
            next
        };
        written(&mut device, &next)?;
    }
    let (refused, usage) = landed(&mut device, &deployment)?;
    if !refused.is_empty() {
        return Err(format!("the landing refused {}", refused.join(", ")));
    }
    drop(device);
    std::fs::remove_dir_all(&dir).ok();
    Ok(usage)
}

/// `twin repointed`: a tree of 400 nodes four to a parent, seeded as one chunk the deployment's
/// start cuts under its bound; a handler's token at the field's version, acknowledged as the
/// store's floor acknowledges it, so the landing past it is kept; a pending record setting node
/// 1's `v`; a server mutation putting 100 nodes under the root, which its fold cuts into new
/// chunks, retiring the one they landed in; the landing, then the handler's write at that version
/// setting node 2's `v` over what its base shows. The write is a record, and the view shows both
/// values and every node.
pub(super) fn repointed() -> Out<String> {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-repointed-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let schema = Kind::Tree.schema();
    let seeded = Value::Array(
        (0..400u32)
            .map(|at| {
                let mut fields = vec![("k", text(&format!("t{at}"))), ("v", number(f64::from(at)))];
                if at > 0 {
                    fields.push(("parent", number(f64::from((at - 1) / 4))));
                }
                item(&fields)
            })
            .collect(),
    );
    let mut deployment = Deployment::new(schema.clone(), NAME, seeded.clone());
    let mut device = Device::new(&schema, &seeded, 1, &dir)?;
    deployment.name(1, device.writer.tie());
    deployment.start()?;
    let version = device.field()?.sequence();
    device.field()?.ack(0, version).map_err(held)?;
    let view = device.read()?;
    written(&mut device, &set(&view, 1, "v", number(-1.0)))?;
    let parts = deployment.incarnations();
    deployment.outside(&mut |row| {
        let mut next = row.clone();
        if let Value::Array(nodes) = &mut next {
            let under = match nodes.first() {
                Some(Value::Object(fields)) => fields.get("_id").cloned(),
                _ => None,
            };
            for at in 0..100 {
                let mut fields = vec![("k", text(&format!("{at:0>40}")))];
                fields.extend(under.clone().map(|under| ("parent", under)));
                nodes.push(item(&fields));
            }
        }
        next
    })?;
    if deployment.incarnations() <= parts {
        return Err("the outside write cut no chunk".to_owned());
    }
    let (refused, _) = landed(&mut device, &deployment)?;
    if !refused.is_empty() {
        return Err(format!("the landing refused {}", refused.join(", ")));
    }
    let window = device.field()?.window(version, 0);
    let Field::Kinds(kinds) = device.field()? else {
        return Err("no tree".to_owned());
    };
    let based = kinds.based(version, 0).map_err(held)?;
    let next = set(&based, 2, "v", number(-2.0));
    device
        .field()?
        .write(&next, version, (0, Mutation::default()), &mut || Ok(true))
        .map_err(|error| format!("the write at version {version}, window {window}: {error}"))?
        .ok_or("the write at the old version changed nothing")?;
    let after = device.read()?;
    let Value::Array(nodes) = &after else {
        return Err("no tree".to_owned());
    };
    let v = |at: usize| match nodes.get(at) {
        Some(Value::Object(fields)) => fields.get("v").cloned(),
        _ => None,
    };
    drop(device);
    std::fs::remove_dir_all(&dir).ok();
    if nodes.len() != 500 || v(1) != Some(number(-1.0)) || v(2) != Some(number(-2.0)) {
        return Err(format!(
            "the view after the write at version {version} holds {} nodes, node 1 {:?}, node 2 {:?}",
            nodes.len(),
            v(1),
            v(2)
        ));
    }
    Ok(format!(
        "a write at version {version} over a landing that cut a chunk of the tree, window {window}: written, the view's nodes 500"
    ))
}
