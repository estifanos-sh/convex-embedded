//! `bench-store twin removed`: a held field's removal on the device (docs/spec/fields/log.yaml,
//! Removed), hand built where the drawn histories cannot reach it: they write values, never a
//! patch naming the field `undefined`. A device seeds the row and removes the field, `null` as the
//! store's commit hands it; its view is the kind's empty value, the store's document then holding
//! no key for it. A second removal writes nothing. Another writer's plain write moves the row
//! before the field is born, and the removal, re-keyed onto the moved value as the landing keys
//! it, leaves what the other write added, what the removal deleted staying deleted.

use storage::held::Mutation;
use value::{Object, Value};

use super::deployment::{Deployment, held};
use super::pairs::landed;
use super::{Device, Kind, NAME, Out};

struct Case {
    kind: Kind,
    seeded: Value,
    moved: Value,
    empty: Value,
    beside: Value,
}

fn map(entries: &[(&str, &str)]) -> Value {
    let mut out = Object::with_capacity(entries.len());
    for (key, value) in entries {
        out.insert(*key, Value::String((*value).to_owned()));
    }
    Value::Object(out)
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => format!("\"{text}\""),
        Value::Object(fields) => {
            let entries: Vec<String> = fields
                .iter()
                .map(|(key, field)| format!("{key}:{}", shown(field)))
                .collect();
            format!("{{{}}}", entries.join(","))
        }
        _ => "?".to_owned(),
    }
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            kind: Kind::Text,
            seeded: Value::String("written".to_owned()),
            moved: Value::String("written and pushed".to_owned()),
            empty: Value::String(String::new()),
            beside: Value::String(" and pushed".to_owned()),
        },
        Case {
            kind: Kind::Map,
            seeded: map(&[("a", "1")]),
            moved: map(&[("a", "1"), ("b", "2")]),
            empty: map(&[]),
            beside: map(&[("b", "2")]),
        },
    ]
}

/// The removal's record: none where the field already shows its empty value.
fn removal(device: &mut Device) -> Out<Option<i64>> {
    let field = device.field()?;
    let version = field.sequence();
    let counter = field
        .write(&Value::Null, version, 0, Mutation::default())
        .map_err(held)?;
    if let Some(counter) = counter {
        device.held.author(NAME, counter, 0);
    }
    device.persist()?;
    Ok(counter)
}

/// `twin removed`: each kind's removal, again, and beside another writer's.
pub(super) fn removed() -> Out<bool> {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-removed-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut held = true;
    for case in cases() {
        let schema = case.kind.schema();
        let mut deployment = Deployment::new(schema.clone(), NAME, case.seeded.clone());
        let mut device = Device::new(&schema, &case.seeded, 1, &dir)?;
        deployment.name(1, device.writer.tie());
        let (first, again, view, landed) = match removal(&mut device) {
            Ok(first) => {
                let view = device.read()?;
                let again = removal(&mut device)?;
                deployment.plain(&mut |_| case.moved.clone())?;
                deployment.start()?;
                let (refused, _) = landed(&mut device, &deployment)?;
                let after = device.read()?;
                (
                    first.map_or_else(|| "none".to_owned(), |n| format!("#{n}")),
                    again,
                    view,
                    if refused.is_empty() {
                        Ok(after)
                    } else {
                        Err(refused.join(", "))
                    },
                )
            }
            Err(error) => {
                held = false;
                println!("removed: {}: the removal threw {error}", case.kind.name());
                drop(device);
                continue;
            }
        };
        let exact = first != "none"
            && again.is_none()
            && view == case.empty
            && landed.as_ref().is_ok_and(|after| *after == case.beside);
        held &= exact;
        println!(
            "removed: {}: removal {first} shows {}, again {}, beside a moved row lands {}: {}",
            case.kind.name(),
            shown(&view),
            again.map_or_else(|| "none".to_owned(), |n| format!("#{n}")),
            match &landed {
                Ok(after) => shown(after),
                Err(refused) => format!("refusing [{refused}]"),
            },
            if exact {
                "exact"
            } else {
                "MISAPPLIED: the removal did not empty the field once, or what it deleted came back"
            }
        );
        drop(device);
    }
    std::fs::remove_dir_all(&dir).ok();
    Ok(held)
}
