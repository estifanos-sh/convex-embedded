//! A publication's edits landed over the answer its subscriber holds, as a host lands them
//! (docs/spec/queries/watches.yaml, Shared), so a bench reads every answer a watch published.

use binding::WatchEdit;
use value::{Fault, Refusal, Value};

pub(super) fn apply(held: &[u8], edits: &[WatchEdit], puts: &[u8]) -> Result<Vec<u8>, Refusal> {
    let mut root = Value::decode(held)?;
    let Value::Array(puts) = Value::decode(puts)? else {
        return Err(unlanded());
    };
    let mut puts = puts.into_iter();
    for edit in edits {
        land(&mut root, edit, &mut puts).ok_or_else(unlanded)?;
    }
    Ok(root.encode())
}

#[cold]
#[optimize(size)]
#[inline(never)]
const fn unlanded() -> Refusal {
    Refusal {
        at: 0,
        expected: "edits that land over the answer held",
        fault: Fault::Malformed,
    }
}

fn land(root: &mut Value, edit: &WatchEdit, puts: &mut impl Iterator<Item = Value>) -> Option<()> {
    let (WatchEdit::Set { path, .. }
    | WatchEdit::Remove { path }
    | WatchEdit::Splice { path, .. }
    | WatchEdit::Text { path, .. }) = edit;
    let (parent, last) = match edit {
        WatchEdit::Set { .. } | WatchEdit::Remove { .. } => {
            let (last, parent) = path.split_last()?;
            (parent, Some(last))
        }
        WatchEdit::Splice { .. } | WatchEdit::Text { .. } => (path.as_slice(), None),
    };
    let mut node = root;
    for key in parent {
        node = child(node, key)?;
    }
    match (edit, last) {
        (WatchEdit::Set { .. }, Some(key)) => {
            let value = puts.next()?;
            match node {
                Value::Object(fields) => {
                    fields.insert(key.as_str(), value);
                }
                Value::Array(items) => *items.get_mut(key.parse::<usize>().ok()?)? = value,
                _ => return None,
            }
        }
        (WatchEdit::Remove { .. }, Some(key)) => match node {
            Value::Object(fields) => {
                fields.remove(key)?;
            }
            _ => return None,
        },
        (WatchEdit::Splice { at, cut, put, .. }, None) => {
            let Value::Array(held) = node else {
                return None;
            };
            let at = usize::try_from(*at).ok()?;
            let end = at + usize::try_from(*cut).ok()?;
            held.get(at..end)?;
            let put: Vec<Value> = puts.take(usize::try_from(*put).ok()?).collect();
            held.splice(at..end, put);
        }
        (WatchEdit::Text { at, cut, put, .. }, None) => {
            let Value::String(text) = node else {
                return None;
            };
            let units: Vec<u16> = text.encode_utf16().collect();
            let at = usize::try_from(*at).ok()?;
            let end = at + usize::try_from(*cut).ok()?;
            let mut next = String::from_utf16(units.get(..at)?).ok()?;
            next.push_str(put);
            next.push_str(&String::from_utf16(units.get(end..)?).ok()?);
            *text = next;
        }
        _ => return None,
    }
    Some(())
}

fn child<'a>(node: &'a mut Value, key: &str) -> Option<&'a mut Value> {
    match node {
        Value::Object(fields) => fields.get_mut(key),
        Value::Array(items) => items.get_mut(key.parse::<usize>().ok()?),
        _ => None,
    }
}
