//! Each kind's values as the oracles write and read them (`packages/embedded/bench/oracle/values.ts`,
//! word for word): the seed, a write drawn over a view (the next value and the intent it means),
//! and the tokens a value read back shows, each as the words the Lean model reads
//! (`lean/Oracle/Tokens.lean`). Text tokens are single characters from U+4E00, list and tree
//! tokens an item's `k`, map values `m<n>`, each minted once a history; an object's parts
//! ([`PARTS`]) are each written and read as their own kind.

use std::collections::BTreeMap;

use value::{Object, Value};

use super::Kind;

const KEYS: [&str; 4] = ["a", "b", "c", "d"];

/// An object's nested containers (`model.ts`, `PARTS`), each a model of its own kind: a text, a
/// list and a tree of plain objects, a nested map with a text of its own, and the object's plain
/// keys.
pub(super) const PARTS: [(&str, Kind); 6] = [
    ("title", Kind::Text),
    ("items", Kind::List),
    ("nodes", Kind::Tree),
    ("meta", Kind::Map),
    ("note", Kind::Text),
    ("top", Kind::Map),
];

/// The object's nested keys: the rest of its keys, and of its `meta`'s, are plain.
const NESTED: [&str; 4] = ["title", "items", "nodes", "meta"];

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

/// `value`'s fields, or none where it is no object (`values.ts`, `object`).
fn object(value: Option<&Value>) -> Object {
    match value {
        Some(Value::Object(fields)) => fields.clone(),
        _ => Object::new(),
    }
}

fn without(held: &Object, gone: &dyn Fn(&str) -> bool) -> Object {
    let mut out = Object::with_capacity(held.len());
    for (key, value) in held.iter() {
        if !gone(key) {
            out.insert(key, value.clone());
        }
    }
    out
}

/// An object's part `name` as its kind reads it: `meta` without its nested `note`, `top` the
/// object's plain keys alone.
fn part(value: &Value, name: &str) -> Value {
    let held = object(Some(value));
    let empty = || Value::String(String::new());
    match name {
        "meta" => Value::Object(without(&object(held.get("meta")), &|key| key == "note")),
        "note" => object(held.get("meta"))
            .get("note")
            .cloned()
            .unwrap_or_else(empty),
        "top" => Value::Object(without(&held, &|key| key == "_id" || NESTED.contains(&key))),
        "title" => held.get("title").cloned().unwrap_or_else(empty),
        _ => held
            .get(name)
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new())),
    }
}

/// `value` with its part `name` replaced by `next`.
fn placed(value: &Value, name: &str, next: Value) -> Value {
    let mut held = object(Some(value));
    match name {
        "meta" => {
            let mut meta = object(Some(&next));
            if let Some(note) = object(held.get("meta")).get("note") {
                meta.insert("note", note.clone());
            }
            held.insert("meta", Value::Object(meta));
        }
        "note" => {
            let mut meta = object(held.get("meta"));
            meta.insert("note", next);
            held.insert("meta", Value::Object(meta));
        }
        "top" => {
            held = without(&held, &|key| !NESTED.contains(&key));
            for (key, value) in object(Some(&next)).iter() {
                held.insert(key, value.clone());
            }
        }
        _ => {
            held.insert(name, next);
        }
    }
    Value::Object(held)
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
        match kind {
            Kind::Text => u32::try_from(self.next)
                .ok()
                .and_then(|n| char::from_u32(0x4e00 + n))
                .map_or_else(|| "?".to_owned(), String::from),
            Kind::Map => format!("m{}", self.next),
            _ => format!("t{}", self.next),
        }
    }

    /// The row's first value: `size` items, a tree's nodes four to a parent by their index; an
    /// object's parts minted in the order `values.ts` evaluates them (its `meta` map first).
    #[expect(clippy::cast_precision_loss, reason = "a seed's index, far below 2^52")]
    pub(super) fn seed(&mut self, kind: Kind, size: usize) -> Value {
        match kind {
            Kind::Object => {
                let mut meta = object(Some(&self.seed(Kind::Map, size)));
                let mut out = object(Some(&self.seed(Kind::Map, size)));
                out.insert("title", self.seed(Kind::Text, size));
                out.insert("items", self.seed(Kind::List, size));
                out.insert("nodes", self.seed(Kind::Tree, size.min(400)));
                meta.insert("note", self.seed(Kind::Text, size.min(40)));
                out.insert("meta", Value::Object(meta));
                Value::Object(out)
            }
            Kind::Text => Value::String((0..size).map(|_| self.mint(kind)).collect()),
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
            Kind::Map => {
                let mut out = Object::with_capacity(KEYS.len());
                for key in KEYS.iter().take(size.min(KEYS.len())) {
                    out.insert(*key, Value::String(self.mint(kind)));
                }
                Value::Object(out)
            }
        }
    }

    /// A write over `view` at fractions `pick` (what) and `at` (where).
    pub(super) fn write(
        &mut self,
        kind: Kind,
        view: &Value,
        pick: f64,
        at: f64,
    ) -> (Value, Intent) {
        match kind {
            Kind::Object => self.object(view, pick, at),
            Kind::Text => self.text(view, pick, at),
            Kind::List => self.list(view, pick, at),
            Kind::Tree => self.tree(view, pick, at),
            Kind::Map => self.map(view, pick, at),
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a fraction scaled to the parts' count"
    )]
    fn object(&mut self, view: &Value, pick: f64, at: f64) -> (Value, Intent) {
        let scaled = pick * PARTS.len() as f64;
        let index = (PARTS.len() - 1).min(scaled.floor() as usize);
        let (name, inner) = PARTS.get(index).copied().unwrap_or(("top", Kind::Map));
        let (next, intent) = self.write(inner, &part(view, name), scaled - index as f64, at);
        (
            placed(view, name, next),
            Intent {
                words: format!("part {name} {}", intent.words),
                parent: intent.parent,
            },
        )
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a fraction of five, as values.ts draws it"
    )]
    fn text(&mut self, view: &Value, pick: f64, at: f64) -> (Value, Intent) {
        let units: Vec<char> = match view {
            Value::String(text) => text.chars().collect(),
            _ => Vec::new(),
        };
        let plain = |words: String| Intent {
            words,
            parent: None,
        };
        let unit = |at: Option<usize>| at.and_then(|at| units.get(at)).map(char::to_string);
        if pick < 0.6 || units.is_empty() {
            let index = place(at, units.len() + 1).min(units.len());
            let count = 1 + ((pick * 5.0).floor() as usize) % 3;
            let tokens: Vec<String> = (0..count).map(|_| self.mint(Kind::Text)).collect();
            let mut next: String = units.iter().take(index).collect();
            next.extend(tokens.iter().map(String::as_str));
            next.extend(units.iter().skip(index));
            let words = format!(
                "ins {} {} {} ~ ~",
                tokens.join(","),
                word(unit(index.checked_sub(1)).as_deref()),
                word(unit(Some(index)).as_deref())
            );
            return (Value::String(next), plain(words));
        }
        let index = (units.len() - 1).min(place(at, units.len()));
        let token = unit(Some(index)).unwrap_or_default();
        let next: String = units
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .map(|(_, c)| *c)
            .collect();
        (Value::String(next), plain(format!("del {token}")))
    }

    #[expect(clippy::cast_precision_loss, reason = "a minted count, far below 2^52")]
    fn list(&mut self, view: &Value, pick: f64, at: f64) -> (Value, Intent) {
        let plain = |words: String| Intent {
            words,
            parent: None,
        };
        let held = items(view);
        if pick < 0.5 || held.is_empty() {
            let index = place(at, held.len() + 1);
            let token = self.mint(Kind::List);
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

    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a minted count and a tree's parent index"
    )]
    fn tree(&mut self, view: &Value, pick: f64, at: f64) -> (Value, Intent) {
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
            return (
                Value::Array(next),
                Intent {
                    words: format!("set {token} {v}"),
                    parent: None,
                },
            );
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
        let token = self.mint(Kind::Tree);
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

    fn map(&mut self, view: &Value, pick: f64, at: f64) -> (Value, Intent) {
        let plain = |words: String| Intent {
            words,
            parent: None,
        };
        let mut held = object(Some(view));
        let key = KEYS[(KEYS.len() - 1).min(place(at, KEYS.len()))];
        if pick < 0.8 || held.get(key).is_none() {
            let value = self.mint(Kind::Map);
            held.insert(key, Value::String(value.clone()));
            return (Value::Object(held), plain(format!("asg {key} {value}")));
        }
        held.remove(key);
        (Value::Object(held), plain(format!("asg {key} -")))
    }
}

/// What a reader can tell of `value`, as the model's four words a container (an object's six
/// parts' in [`PARTS`] order).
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
        Kind::Object => PARTS
            .iter()
            .map(|(name, inner)| observe(*inner, &part(value, name)))
            .collect::<Vec<_>>()
            .join(" "),
        Kind::Text => {
            let order = match value {
                Value::String(text) => text.chars().map(String::from).collect(),
                _ => Vec::new(),
            };
            format!("{} . . .", joined(order))
        }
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
        Kind::Map => {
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

/// The standing tree tokens a value shows (an object's `nodes`): what a re-key of a tree insert
/// finds its parent in.
pub(super) fn shown(kind: Kind, value: &Value) -> Vec<String> {
    let held = if kind == Kind::Object {
        part(value, "nodes")
    } else {
        value.clone()
    };
    items(&held)
        .iter()
        .filter_map(|item| text(item, "k").map(str::to_owned))
        .collect()
}
