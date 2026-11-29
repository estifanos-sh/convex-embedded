//! Each kind's values as the oracles write and read them (`packages/embedded/bench/oracle/values.ts`,
//! word for word for the kinds the twin runs): the seed, a write drawn over a view (the next value
//! and the intent it means), and the tokens a value read back shows, each as the words the Lean
//! model reads (`lean/Oracle/Tokens.lean`). List and tree tokens are an item's `k`, map values
//! `m<n>`, each minted once a history.

use std::collections::BTreeMap;

use value::{Object, Value};

use super::Kind;

const KEYS: [&str; 4] = ["a", "b", "c", "d"];

/// A write as its author meant it, in the model's words.
#[derive(Clone, Debug)]
pub(super) struct Intent {
    pub words: String,
    /// A tree insert's parent token, which a re-key may find gone.
    pub parent: Option<String>,
}

fn items(value: &Value) -> Vec<&Object> {
    match value {
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::Object(fields) => Some(fields),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn text<'a>(item: &'a Object, key: &str) -> Option<&'a str> {
    match item.get(key) {
        Some(Value::String(text)) => Some(text.as_str()),
        _ => None,
    }
}

fn k(item: Option<&&Object>) -> Option<String> {
    item.and_then(|item| text(item, "k")).map(str::to_owned)
}

fn word(token: Option<&str>) -> &str {
    token.unwrap_or("-")
}

/// A token or id as one word of the model's line: nothing the line splits on.
fn clean(text: &str) -> String {
    text.replace([' ', ',', ':'], "_")
}

fn item(token: &str, v: f64, parent: Option<Value>) -> Value {
    let mut item = Object::with_capacity(3);
    item.insert("k", Value::String(token.to_owned()));
    item.insert("v", Value::Float64(v));
    if let Some(parent) = parent {
        item.insert("parent", parent);
    }
    Value::Object(item)
}

#[derive(Default)]
pub(super) struct Tokens {
    next: u64,
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "fractions of small counts, as the TypeScript draws them"
)]
fn place(at: f64, n: usize) -> usize {
    (at * n as f64).floor() as usize
}

impl Tokens {
    fn mint(&mut self, kind: Kind) -> String {
        self.next += 1;
        if kind == Kind::Map {
            format!("m{}", self.next)
        } else {
            format!("t{}", self.next)
        }
    }

    #[expect(clippy::cast_precision_loss, reason = "a seed's index, far below 2^52")]
    pub(super) fn seed(&mut self, kind: Kind, size: usize) -> Value {
        match kind {
            Kind::List => Value::Array(
                (0..size)
                    .map(|_| item(&self.mint(kind), 0.0, None))
                    .collect(),
            ),
            Kind::Tree => Value::Array(
                (0..size)
                    .map(|at| {
                        let parent = (at > 0).then(|| Value::Float64(((at - 1) / 4) as f64));
                        item(&self.mint(kind), 0.0, parent)
                    })
                    .collect(),
            ),
            _ => {
                let mut out = Object::with_capacity(KEYS.len());
                for key in KEYS.iter().take(size.min(KEYS.len())) {
                    out.insert(*key, Value::String(self.mint(kind)));
                }
                Value::Object(out)
            }
        }
    }

    /// A write over `view` at fractions `pick` (what) and `at` (where).
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::too_many_lines,
        reason = "one kind a branch, as values.ts writes them"
    )]
    pub(super) fn write(
        &mut self,
        kind: Kind,
        view: &Value,
        pick: f64,
        at: f64,
    ) -> (Value, Intent) {
        let plain = |words: String| Intent {
            words,
            parent: None,
        };
        match kind {
            Kind::List => {
                let held = items(view);
                if pick < 0.5 || held.is_empty() {
                    let index = place(at, held.len() + 1);
                    let token = self.mint(kind);
                    let mut next: Vec<Value> = held
                        .iter()
                        .map(|item| Value::Object((*item).clone()))
                        .collect();
                    next.insert(index.min(next.len()), item(&token, 0.0, None));
                    let words = format!(
                        "ins {token} {} {} ~ 0",
                        word(k(index.checked_sub(1).and_then(|i| held.get(i))).as_deref()),
                        word(k(held.get(index)).as_deref())
                    );
                    return (Value::Array(next), plain(words));
                }
                let index = (held.len() - 1).min(place(at, held.len()));
                let token = k(held.get(index)).unwrap_or_default();
                if pick < 0.75 {
                    let next = held
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != index)
                        .map(|(_, item)| Value::Object((*item).clone()))
                        .collect();
                    return (Value::Array(next), plain(format!("del {token}")));
                }
                self.next += 1;
                let v = self.next;
                let next = held
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let mut item = (*item).clone();
                        if i == index {
                            item.insert("v", Value::Float64(v as f64));
                        }
                        Value::Object(item)
                    })
                    .collect();
                (Value::Array(next), plain(format!("set {token} {v}")))
            }
            Kind::Tree => {
                let held = items(view);
                let ids: BTreeMap<&str, &str> = held
                    .iter()
                    .filter_map(|item| Some((text(item, "_id")?, text(item, "k")?)))
                    .collect();
                let parent_of = |item: &Object| -> Option<String> {
                    match item.get("parent") {
                        Some(Value::String(id)) => ids.get(id.as_str()).map(|k| (*k).to_owned()),
                        Some(Value::Float64(index)) => held
                            .get(*index as usize)
                            .and_then(|item| text(item, "k"))
                            .map(str::to_owned),
                        _ => None,
                    }
                };
                let cloned = || -> Vec<Value> {
                    held.iter()
                        .map(|item| Value::Object((*item).clone()))
                        .collect()
                };
                if pick >= 0.8 && !held.is_empty() {
                    let index = (held.len() - 1).min(place(at, held.len()));
                    let token = k(held.get(index)).unwrap_or_default();
                    self.next += 1;
                    let v = self.next;
                    let mut next = cloned();
                    if let Some(Value::Object(item)) = next.get_mut(index) {
                        item.insert("v", Value::Float64(v as f64));
                    }
                    return (Value::Array(next), plain(format!("set {token} {v}")));
                }
                let under = if pick < 0.4 || held.is_empty() {
                    None
                } else {
                    Some(place(at, held.len()).min(held.len() - 1))
                };
                let parent = under.and_then(|at| k(held.get(at)));
                let siblings: Vec<&&Object> = held
                    .iter()
                    .filter(|item| parent_of(item) == parent)
                    .collect();
                let token = self.mint(kind);
                let link = under.map(|at| {
                    held.get(at)
                        .and_then(|item| text(item, "_id"))
                        .map_or(Value::Float64(at as f64), |id| Value::String(id.to_owned()))
                });
                let mut next = cloned();
                next.push(item(&token, 0.0, link));
                let words = format!(
                    "ins {token} {} - {} 0",
                    word(k(siblings.last().copied()).as_deref()),
                    word(parent.as_deref())
                );
                (Value::Array(next), Intent { words, parent })
            }
            _ => {
                let mut held = match view {
                    Value::Object(fields) => fields.clone(),
                    _ => Object::with_capacity(1),
                };
                let key = KEYS[(KEYS.len() - 1).min(place(at, KEYS.len()))];
                if pick < 0.8 || held.get(key).is_none() {
                    let value = self.mint(kind);
                    held.insert(key, Value::String(value.clone()));
                    return (Value::Object(held), plain(format!("asg {key} {value}")));
                }
                held.remove(key);
                (Value::Object(held), plain(format!("asg {key} -")))
            }
        }
    }
}

/// What a reader can tell of `value`, as the model's four words.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a written v, an integer, and a tree's parent index"
)]
pub(super) fn observe(kind: Kind, value: &Value) -> String {
    let joined = |parts: Vec<String>| {
        if parts.is_empty() {
            ".".to_owned()
        } else {
            parts.join(",")
        }
    };
    match kind {
        Kind::List | Kind::Tree => {
            let held = items(value);
            let ids: BTreeMap<&str, &str> = held
                .iter()
                .filter_map(|item| Some((text(item, "_id")?, text(item, "k")?)))
                .collect();
            let order = held
                .iter()
                .map(|item| clean(text(item, "k").unwrap_or("?")))
                .collect();
            let mut v = Vec::new();
            let mut parent = Vec::new();
            for item in &held {
                let Some(token) = text(item, "k") else {
                    continue;
                };
                match item.get("v") {
                    Some(Value::Float64(n)) => v.push(format!("{}:{}", clean(token), *n as i64)),
                    Some(Value::Int64(n)) => v.push(format!("{}:{n}", clean(token))),
                    _ => {}
                }
                if kind == Kind::Tree {
                    let shown = match item.get("parent") {
                        Some(Value::String(id)) => ids
                            .get(id.as_str())
                            .map_or_else(|| format!("?{id}"), |k| (*k).to_owned()),
                        Some(Value::Float64(index)) => held
                            .get(*index as usize)
                            .and_then(|item| text(item, "k"))
                            .map_or_else(|| format!("?{index}"), str::to_owned),
                        _ => "-".to_owned(),
                    };
                    parent.push(format!("{}:{}", clean(token), clean(&shown)));
                }
            }
            format!("{} {} {} .", joined(order), joined(v), joined(parent))
        }
        _ => {
            let mut keys = Vec::new();
            if let Value::Object(fields) = value {
                for (key, held) in fields.iter() {
                    if key == "_id" {
                        continue;
                    }
                    let shown = match held {
                        Value::String(text) => clean(text),
                        Value::Float64(n) => format!("{n}"),
                        _ => "?".to_owned(),
                    };
                    keys.push(format!("{}:{shown}", clean(key)));
                }
            }
            format!(". . . {}", joined(keys))
        }
    }
}

/// The standing tokens a value shows: what a re-key of a tree insert finds its parent in.
pub(super) fn shown(value: &Value) -> Vec<String> {
    items(value)
        .iter()
        .filter_map(|item| text(item, "k").map(str::to_owned))
        .collect()
}
