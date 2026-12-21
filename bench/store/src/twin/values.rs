//! Each kind's values as the oracles write and read them (`packages/embedded/bench/oracle/values.ts`,
//! word for word): the seed, a write drawn over a view (the next value and the intent it means),
//! and the tokens a value read back shows, each as the words the Lean model reads
//! (`lean/Oracle/Tokens.lean`). Text tokens are single characters from U+4E00, list and tree
//! tokens an item's `k`, map values `m<n>`, each minted once a history; an object's parts
//! ([`PARTS`]) are each written and read as their own kind. The twin's own kinds: a rich text is
//! a text whose characters each show their `b` mark as their `v` (0 unmarked), one character
//! marked a write; a paper is an object whose title is rich and whose `items` part is its
//! `blocks`, each block's `ref` the model's key of its token (`asg`), minted `m<n>` by a device and
//! hosted `h<n>` by the deployment; an outline is a tree whose every node holds its token as its
//! text `t` too, written with the node, and read back as that token only where the two agree.

use std::collections::BTreeMap;

use value::{Object, Value};

use super::Kind;

pub(super) const KEYS: [&str; 4] = ["a", "b", "c", "d"];

/// `values.ts`, `PASTE`: a paste's characters, past a chunk's bound in bytes.
const PASTE: usize = 1400;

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

/// The paper's parts a write draws among, each a part of the Lean model's object: its blocks
/// half the time, as the `minted` check writes them.
const PAPER: [(&str, Kind); 4] = [
    ("title", Kind::Rich),
    ("items", Kind::List),
    ("items", Kind::List),
    ("top", Kind::Map),
];

/// The mark key a rich text's writes set.
const MARK: &str = "b";

/// Who writes: a device, which mints a new block's row id, or the deployment, whose handlers and
/// server mutations name it by the id the row is filed under.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum By {
    Device,
    Deployment,
}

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

/// A rich text's characters and each one's `b` mark (`marks.rs`, `written`): the view of no rich
/// value holds none.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a mark's offsets, nonnegative integers"
)]
fn rich(value: &Value) -> (Vec<char>, Vec<Option<f64>>) {
    let chars: Vec<char> = match value.get("text") {
        Some(Value::String(text)) => text.chars().collect(),
        _ => Vec::new(),
    };
    let mut marked = vec![None; chars.len()];
    if let Some(Value::Array(marks)) = value.get("marks") {
        for mark in marks {
            let (Some(Value::String(key)), Some(Value::Float64(from)), Some(Value::Float64(to))) =
                (mark.get("key"), mark.get("from"), mark.get("to"))
            else {
                continue;
            };
            if key != MARK {
                continue;
            }
            let v = match mark.get("value") {
                Some(Value::Float64(v)) => Some(*v),
                _ => None,
            };
            for at in (*from as usize)..(*to as usize).min(chars.len()) {
                if let Some(slot) = marked.get_mut(at) {
                    *slot = v;
                }
            }
        }
    }
    (chars, marked)
}

/// A rich text of `chars`, each run of one mark a mark.
#[expect(clippy::cast_precision_loss, reason = "an offset, far below 2^52")]
fn written(chars: &[char], marked: &[Option<f64>]) -> Value {
    let mut marks = Vec::new();
    let mut at = 0;
    while at < marked.len() {
        let Some(Some(v)) = marked.get(at).copied() else {
            at += 1;
            continue;
        };
        let mut to = at + 1;
        while marked.get(to).copied().flatten() == Some(v) {
            to += 1;
        }
        let mut mark = Object::with_capacity(4);
        mark.insert("from", Value::Float64(at as f64));
        mark.insert("key", Value::String(MARK.to_owned()));
        mark.insert("to", Value::Float64(to as f64));
        mark.insert("value", Value::Float64(v));
        marks.push(Value::Object(mark));
        at = to;
    }
    let mut out = Object::with_capacity(2);
    out.insert("marks", Value::Array(marks));
    out.insert("text", Value::String(chars.iter().collect()));
    Value::Object(out)
}

/// A paper's part `name`: its rich title, its blocks as the model's `items`, and its plain keys
/// as `top`; it has no other.
fn paper(value: &Value, name: &str) -> Value {
    let held = object(Some(value));
    match name {
        "title" => held
            .get("title")
            .cloned()
            .unwrap_or_else(|| written(&[], &[])),
        "items" => held
            .get("blocks")
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new())),
        "top" => Value::Object(without(&held, &|key| {
            matches!(key, "_id" | "title" | "blocks")
        })),
        _ => Value::Null,
    }
}

/// `value` with its paper part `name` replaced by `next`.
fn papered(value: &Value, name: &str, next: Value) -> Value {
    let mut held = object(Some(value));
    match name {
        "items" => {
            held.insert("blocks", next);
        }
        "top" => {
            held = without(&held, &|key| !matches!(key, "title" | "blocks"));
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

/// `value` with every block `ref` a device minted named by the id the deployment files its row
/// under, as a replayed handler's `ctx.db.insert` returns it, and the model's words for each
/// (docs/spec/storage/ids.md, Named); any other kind's value as it is.
pub(super) fn hosted(kind: Kind, value: &Value) -> (Value, Vec<String>) {
    if kind != Kind::Paper {
        return (value.clone(), Vec::new());
    }
    let mut words = Vec::new();
    let blocks = items(&paper(value, "items"))
        .into_iter()
        .map(|block| {
            let mut block = block.clone();
            if let Some(minted) = text(&block, "ref").and_then(|id| id.strip_prefix('m')) {
                let id = format!("h{minted}");
                words.push(format!(
                    "part items asg {} {id}",
                    clean(text(&block, "k").unwrap_or("?"))
                ));
                block.insert("ref", Value::String(id));
            }
            Value::Object(block)
        })
        .collect();
    if words.is_empty() {
        return (value.clone(), words);
    }
    (papered(value, "items", Value::Array(blocks)), words)
}

/// A seed's item, named by `id` where it names one.
fn named_item(id: Option<String>, token: &str, parent: Option<Value>) -> Value {
    let item = item(token, 0.0, parent);
    match (id, item) {
        (Some(id), Value::Object(mut fields)) => {
            fields.insert("_id", Value::String(id));
            Value::Object(fields)
        }
        (_, item) => item,
    }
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

pub(super) struct Tokens {
    next: u64,
    /// `values.ts`, `Tokens`: how many keys a map draws from, [`KEYS`] then `k<n>` padded to 128
    /// characters.
    keys: usize,
}

impl Default for Tokens {
    fn default() -> Self {
        Self::new(KEYS.len())
    }
}

fn key(n: usize) -> String {
    KEYS.get(n).map_or_else(
        || format!("{:x<128}", format!("k{n}")),
        |key| (*key).to_owned(),
    )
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
    pub(super) const fn new(keys: usize) -> Self {
        Self { next: 0, keys }
    }

    fn mint(&mut self, kind: Kind) -> String {
        self.next += 1;
        match kind {
            Kind::Text | Kind::Rich => u32::try_from(self.next)
                .ok()
                .map(|n| 0x4e00 + n)
                .and_then(|code| char::from_u32(if code < 0xd800 { code } else { code + 0x800 }))
                .map_or_else(|| "?".to_owned(), String::from),
            Kind::Map => format!("m{}", self.next),
            _ => format!("t{}", self.next),
        }
    }

    /// The row's first value: `size` items, a tree's nodes four to a parent by their index; an
    /// object's parts minted in the order `values.ts` evaluates them (its `meta` map first).
    /// `named`, every item but each fourth naming an `_id` of three writers' indices, as
    /// `values.ts` names them.
    #[expect(clippy::cast_precision_loss, reason = "a seed's index, far below 2^52")]
    pub(super) fn seed(&mut self, kind: Kind, size: usize, named: bool) -> Value {
        let id =
            |at: usize| (named && at % 4 != 3).then(|| format!("d{}.{}", at % 3, size - 1 - at));
        match kind {
            Kind::Object => {
                let mut meta = object(Some(&self.seed(Kind::Map, size, false)));
                let mut out = object(Some(&self.seed(Kind::Map, size, false)));
                out.insert("title", self.seed(Kind::Text, size, false));
                out.insert("items", self.seed(Kind::List, size, named));
                out.insert("nodes", self.seed(Kind::Tree, size.min(400), named));
                meta.insert("note", self.seed(Kind::Text, size.min(40), false));
                out.insert("meta", Value::Object(meta));
                Value::Object(out)
            }
            Kind::Text => Value::String((0..size).map(|_| self.mint(kind)).collect()),
            Kind::Rich => {
                let chars: Vec<char> = (0..size)
                    .flat_map(|_| self.mint(kind).chars().collect::<Vec<_>>())
                    .collect();
                let marked: Vec<Option<f64>> = chars
                    .iter()
                    .map(|_| {
                        self.next += 1;
                        Some(self.next as f64)
                    })
                    .collect();
                written(&chars, &marked)
            }
            Kind::Paper => {
                let mut out = object(Some(&self.seed(Kind::Map, size, false)));
                out.insert("title", self.seed(Kind::Rich, size.min(40), false));
                let blocks = (0..size)
                    .map(|_| {
                        let token = self.mint(Kind::List);
                        self.next += 1;
                        block(&token, 0.0, &format!("h{}", self.next))
                    })
                    .collect();
                out.insert("blocks", Value::Array(blocks));
                Value::Object(out)
            }
            Kind::List => Value::Array(
                (0..size)
                    .map(|at| named_item(id(at), &self.mint(kind), None))
                    .collect(),
            ),
            Kind::Tree => Value::Array(
                (0..size)
                    .map(|at| {
                        let parent = (at > 0).then(|| Value::Float64(((at - 1) / 4) as f64));
                        named_item(id(at), &self.mint(kind), parent)
                    })
                    .collect(),
            ),
            Kind::Outline => outlined(self.seed(Kind::Tree, size, named)),
            Kind::Map => {
                let mut out = Object::with_capacity(size.min(self.keys));
                for n in 0..size.min(self.keys) {
                    out.insert(key(n), Value::String(self.mint(kind)));
                }
                Value::Object(out)
            }
        }
    }

    /// A write over `view` at fractions `pick` (what) and `at` (where), `by` a device or the
    /// deployment.
    pub(super) fn write(
        &mut self,
        kind: Kind,
        view: &Value,
        (pick, at): (f64, f64),
        by: By,
    ) -> (Value, Intent) {
        match kind {
            Kind::Object => self.object(view, pick, at),
            Kind::Text => self.text(view, pick, at),
            Kind::List => self.list(view, pick, at),
            Kind::Tree => self.tree(view, pick, at),
            Kind::Outline => {
                let (next, intent) = self.tree(view, pick, at);
                (outlined(next), intent)
            }
            Kind::Map => self.map(view, pick, at),
            Kind::Rich => self.rich(view, pick, at),
            Kind::Paper => self.paper(view, pick, at, by),
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a fraction scaled to the parts' count"
    )]
    fn paper(&mut self, view: &Value, pick: f64, at: f64, by: By) -> (Value, Intent) {
        let scaled = pick * PAPER.len() as f64;
        let index = (PAPER.len() - 1).min(scaled.floor() as usize);
        let (name, inner) = PAPER.get(index).copied().unwrap_or(("top", Kind::Map));
        let pick = scaled - index as f64;
        let read = paper(view, name);
        let (next, intent) = if inner == Kind::List {
            self.blocks(&read, pick, at, by)
        } else {
            self.write(inner, &read, (pick, at), by)
        };
        let words = intent
            .words
            .split(" | ")
            .map(|words| format!("part {name} {words}"))
            .collect::<Vec<_>>()
            .join(" | ");
        (
            papered(view, name, next),
            Intent {
                words,
                parent: None,
            },
        )
    }

    /// A paper's blocks written as a list's items are, a new block naming its row by the id its
    /// writer has for it and a gone one its `ref` with it.
    fn blocks(&mut self, view: &Value, pick: f64, at: f64, by: By) -> (Value, Intent) {
        let held = items(view);
        if pick < 0.5 || held.is_empty() {
            let index = place(at, held.len() + 1);
            let token = self.mint(Kind::List);
            self.next += 1;
            let id = match by {
                By::Device => format!("m{}", self.next),
                By::Deployment => format!("h{}", self.next),
            };
            let mut next: Vec<Value> = held
                .iter()
                .map(|item| Value::Object((*item).clone()))
                .collect();
            next.insert(index.min(next.len()), block(&token, 0.0, &id));
            let words = format!(
                "ins {token} {} {} ~ 0 | asg {token} {id}",
                word(k(index.checked_sub(1).and_then(|i| held.get(i))).as_deref()),
                word(k(held.get(index)).as_deref())
            );
            return (
                Value::Array(next),
                Intent {
                    words,
                    parent: None,
                },
            );
        }
        let (next, intent) = self.list(view, pick, at);
        let gone = intent
            .words
            .strip_prefix("del ")
            .map(|token| format!(" | asg {token} -"));
        (
            next,
            Intent {
                words: format!("{}{}", intent.words, gone.unwrap_or_default()),
                parent: None,
            },
        )
    }

    /// A rich text written: characters inserted unmarked or one deleted as a text's are, or one
    /// character marked with a value no write set before, or its mark taken off.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a minted count, and a fraction of five as values.ts draws it"
    )]
    fn rich(&mut self, view: &Value, pick: f64, at: f64) -> (Value, Intent) {
        let (mut chars, mut marked) = rich(view);
        let plain = |words: String| Intent {
            words,
            parent: None,
        };
        let unit = |chars: &[char], at: Option<usize>| {
            at.and_then(|at| chars.get(at)).map(char::to_string)
        };
        if pick < 0.45 || chars.is_empty() {
            let index = place(at, chars.len() + 1).min(chars.len());
            let count = if (0.57..0.6).contains(&pick) {
                PASTE
            } else {
                1 + ((pick * 5.0).floor() as usize) % 3
            };
            let tokens: Vec<String> = (0..count).map(|_| self.mint(Kind::Rich)).collect();
            let words = format!(
                "ins {} {} {} ~ 0",
                tokens.join(","),
                word(unit(&chars, index.checked_sub(1)).as_deref()),
                word(unit(&chars, Some(index)).as_deref())
            );
            for (offset, token) in tokens.iter().flat_map(|token| token.chars()).enumerate() {
                chars.insert(index + offset, token);
                marked.insert(index + offset, None);
            }
            return (written(&chars, &marked), plain(words));
        }
        let index = (chars.len() - 1).min(place(at, chars.len()));
        let token = unit(&chars, Some(index)).unwrap_or_default();
        if pick < 0.7 {
            chars.remove(index);
            marked.remove(index);
            return (written(&chars, &marked), plain(format!("del {token}")));
        }
        let unmark = pick >= 0.9 && marked.get(index).copied().flatten().is_some();
        let v = if unmark {
            None
        } else {
            self.next += 1;
            Some(self.next as f64)
        };
        if let Some(slot) = marked.get_mut(index) {
            *slot = v;
        }
        let words = format!("set {token} {}", v.map_or(0, |v| v as i64));
        (written(&chars, &marked), plain(words))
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
        let (next, intent) = self.write(
            inner,
            &part(view, name),
            (scaled - index as f64, at),
            By::Device,
        );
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
            let count = if (0.57..0.6).contains(&pick) {
                PASTE
            } else {
                1 + ((pick * 5.0).floor() as usize) % 3
            };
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
        let key = key((self.keys - 1).min(place(at, self.keys)));
        if pick < 0.8 || held.get(&key).is_none() {
            let value = self.mint(Kind::Map);
            held.insert(key.as_str(), Value::String(value.clone()));
            return (Value::Object(held), plain(format!("asg {key} {value}")));
        }
        held.remove(&key);
        (Value::Object(held), plain(format!("asg {key} -")))
    }
}

fn block(token: &str, v: f64, id: &str) -> Value {
    let mut block = Object::with_capacity(3);
    block.insert("k", Value::String(token.to_owned()));
    block.insert("ref", Value::String(id.to_owned()));
    block.insert("v", Value::Float64(v));
    Value::Object(block)
}

/// A paper's blocks as the model's list, each block's `ref` its token's key.
fn blocks(value: &Value) -> String {
    let refs: Vec<String> = items(value)
        .iter()
        .filter_map(|block| {
            Some(format!(
                "{}:{}",
                clean(text(block, "k")?),
                clean(text(block, "ref")?)
            ))
        })
        .collect();
    let list = observe(Kind::List, value);
    let kept = list
        .rsplit_once(' ')
        .map_or(list.as_str(), |(kept, _)| kept);
    if refs.is_empty() {
        return format!("{kept} .");
    }
    format!("{kept} {}", refs.join(","))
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
        Kind::Paper => PARTS
            .iter()
            .map(|(name, inner)| match *name {
                "title" => observe(Kind::Rich, &paper(value, name)),
                "items" => blocks(&paper(value, name)),
                "top" => observe(Kind::Map, &paper(value, name)),
                _ => observe(*inner, &Value::Null),
            })
            .collect::<Vec<_>>()
            .join(" "),
        Kind::Rich => {
            let (chars, marked) = rich(value);
            let order = chars.iter().map(char::to_string).collect();
            let v = chars
                .iter()
                .zip(&marked)
                .map(|(c, v)| format!("{c}:{}", v.map_or(0, |v| v as i64)))
                .collect();
            format!("{} {} . .", joined(order), joined(v))
        }
        Kind::Text => {
            let order = match value {
                Value::String(text) => text.chars().map(String::from).collect(),
                _ => Vec::new(),
            };
            format!("{} . . .", joined(order))
        }
        Kind::List | Kind::Tree | Kind::Outline => {
            let held = items(value);
            let ids: BTreeMap<&str, &str> = held
                .iter()
                .filter_map(|item| Some((text(item, "_id")?, text(item, "k")?)))
                .collect();
            let order = held.iter().map(|item| spelled(kind, item)).collect();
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
                if kind != Kind::List {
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

/// An item's token as the model reads it: an outline's node whose text `t` is not its token reads
/// as both, a token the model never minted.
fn spelled(kind: Kind, item: &Object) -> String {
    let token = text(item, "k").unwrap_or("?");
    match text(item, "t") {
        Some(t) if kind == Kind::Outline && t != token => clean(&format!("{token}!{t}")),
        _ => clean(token),
    }
}

/// `value`'s nodes, each that holds no text `t` given its token as one (an outline's node as its
/// device or seed writes it).
fn outlined(value: Value) -> Value {
    let Value::Array(nodes) = value else {
        return value;
    };
    Value::Array(
        nodes
            .into_iter()
            .map(|node| match node {
                Value::Object(mut fields) if fields.get("t").is_none() => {
                    if let Some(token) = text(&fields, "k").map(str::to_owned) {
                        fields.insert("t", Value::String(token));
                    }
                    Value::Object(fields)
                }
                node => node,
            })
            .collect(),
    )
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
