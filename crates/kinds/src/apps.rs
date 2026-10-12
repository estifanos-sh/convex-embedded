//! The applications the harness drives: one mutation per schema, a function of the value it reads
//! and four numbers, as a replicated mutation's handler is a function of its base and arguments.
//! The device runs it on its view and the deployment on `B`, so they write the same value exactly
//! when they read the same one. `sequence/kinds/apps.ts` is the same.

use std::collections::BTreeMap;

use crate::value::Value;

const WORDS: [&str; 6] = ["a", "bc", "def", "x", "yz", "hello "];

fn num(value: u32) -> Value {
    Value::Num(f64::from(value))
}

fn obj(fields: Vec<(&str, Value)>) -> Value {
    Value::Obj(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

fn usize_of(value: f64) -> usize {
    format!("{value:.0}").parse().unwrap_or(0)
}

/// Apply schema `kind`'s mutation `params` to `value`.
#[must_use]
pub fn mutate(kind: &str, value: &Value, params: [u32; 4]) -> Value {
    match kind {
        "text" => text(value, params),
        "rich" => rich(value, params),
        "list" => list(value, params),
        "tree" => tree(
            value,
            params,
            &|params| obj(vec![("v", num(params[1] % 100))]),
            &|node, params| set(node, "v", num(params[1] % 100)),
        ),
        "cycle" => {
            // A handful of nodes moved under each other: concurrent moves close cycles.
            let count = Forest::read(value).order().len();
            let op = if count < 5 || params[0].is_multiple_of(6) {
                0
            } else {
                2
            };
            tree(
                value,
                [op, params[1], params[2], params[3]],
                &|params| obj(vec![("v", num(params[1] % 100))]),
                &|node, _| node.clone(),
            )
        }
        "map" => map(value, params),
        "set" => toggle(value, params[1] % 20),
        "count" => Value::Num(value.number() + f64::from(params[1] % 7) - 3.0),
        "cell" => {
            if params[0].is_multiple_of(3) {
                Value::Str(WORDS[params[1] as usize % WORDS.len()].to_owned())
            } else {
                num(params[1] % 100)
            }
        }
        "doc" => doc(value, params),
        _ => value.clone(),
    }
}

/// The handler a divergent push runs on the deployment: the same mutation with other arguments,
/// so its write differs from the device's and the record settles as Head.
#[must_use]
pub const fn diverge(params: [u32; 4]) -> [u32; 4] {
    [
        params[0],
        params[1] ^ 1,
        params[2].wrapping_add(1),
        params[3],
    ]
}

fn set(value: &Value, key: &str, to: Value) -> Value {
    let mut out = value.clone();
    if let Value::Obj(fields) = &mut out {
        fields.insert(key.to_owned(), to);
    }
    out
}

fn text(value: &Value, params: [u32; 4]) -> Value {
    let mut chars: Vec<char> = value.text().chars().collect();
    let len = chars.len();
    if params[0].is_multiple_of(2) || len == 0 {
        let at = params[2] as usize % (len + 1);
        let word = WORDS[params[1] as usize % WORDS.len()];
        chars.splice(at..at, word.chars());
    } else {
        let at = params[2] as usize % len;
        let end = (at + 1 + params[3] as usize % 3).min(len);
        chars.drain(at..end);
    }
    Value::Str(chars.into_iter().collect())
}

type Marks = BTreeMap<String, Value>;

fn rich(value: &Value, params: [u32; 4]) -> Value {
    let mut chars: Vec<char> = value.get("text").map_or("", Value::text).chars().collect();
    let mut marks: Vec<Marks> = vec![Marks::new(); chars.len()];
    for mark in value.get("marks").map_or(&[][..], Value::items) {
        let from = usize_of(mark.get("from").map_or(0.0, Value::number));
        let to = usize_of(mark.get("to").map_or(0.0, Value::number)).min(chars.len());
        let key = mark.get("key").map_or("", Value::text).to_owned();
        let held = mark.get("value").cloned().unwrap_or(Value::Null);
        for marked in marks.iter_mut().take(to).skip(from) {
            marked.insert(key.clone(), held.clone());
        }
    }
    let len = chars.len();
    match params[0] % 3 {
        2 if len > 0 => {
            let keys = ["b", "i", "c"];
            let key = keys[params[1] as usize % keys.len()];
            let from = params[2] as usize % len;
            let to = (from + 1 + params[3] as usize % 6).min(len);
            let clear = (params[1] / 3).is_multiple_of(3);
            let held = if key == "c" {
                Value::str(["red", "blue"][(params[1] / 9) as usize % 2])
            } else {
                Value::Bool(true)
            };
            for marked in &mut marks[from..to] {
                if clear {
                    marked.remove(key);
                } else {
                    marked.insert(key.to_owned(), held.clone());
                }
            }
        }
        1 if len > 0 => {
            let at = params[2] as usize % len;
            let end = (at + 1 + params[3] as usize % 3).min(len);
            chars.drain(at..end);
            marks.drain(at..end);
        }
        _ => {
            let at = params[2] as usize % (len + 1);
            let word: Vec<char> = WORDS[params[1] as usize % WORDS.len()].chars().collect();
            // An editor carries the formatting both sides of the caret share, unless the
            // user turned it off.
            let carried: Marks = match (at.checked_sub(1), marks.get(at)) {
                (Some(before), Some(after)) if !params[3].is_multiple_of(4) => marks[before]
                    .iter()
                    .filter(|(key, held)| after.get(*key) == Some(*held))
                    .map(|(key, held)| (key.clone(), held.clone()))
                    .collect(),
                _ => Marks::new(),
            };
            let count = word.len();
            chars.splice(at..at, word);
            marks.splice(at..at, std::iter::repeat_n(carried, count));
        }
    }
    rich_value(&chars, &marks)
}

fn rich_value(chars: &[char], marks: &[Marks]) -> Value {
    let mut runs: Vec<(usize, String, usize, Value)> = Vec::new();
    let keys: std::collections::BTreeSet<&String> = marks.iter().flat_map(BTreeMap::keys).collect();
    for key in keys {
        let mut open: Option<(usize, &Value)> = None;
        for (at, marked) in marks.iter().enumerate() {
            let here = marked.get(key);
            match (open, here) {
                (Some((_, held)), Some(next)) if held == next => {}
                (Some((from, held)), _) => {
                    runs.push((from, key.clone(), at, held.clone()));
                    open = here.map(|next| (at, next));
                }
                (None, Some(next)) => open = Some((at, next)),
                (None, None) => {}
            }
        }
        if let Some((from, held)) = open {
            runs.push((from, key.clone(), marks.len(), held.clone()));
        }
    }
    runs.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let marks = runs
        .into_iter()
        .map(|(from, key, to, held)| {
            obj(vec![
                (
                    "from",
                    Value::Num(f64::from(u32::try_from(from).unwrap_or(u32::MAX))),
                ),
                ("key", Value::Str(key)),
                (
                    "to",
                    Value::Num(f64::from(u32::try_from(to).unwrap_or(u32::MAX))),
                ),
                ("value", held),
            ])
        })
        .collect();
    obj(vec![
        ("marks", Value::Arr(marks)),
        ("text", Value::Str(chars.iter().collect())),
    ])
}

fn list(value: &Value, params: [u32; 4]) -> Value {
    let mut items = value.items().to_vec();
    let len = items.len();
    let op = if len == 0 { 0 } else { params[0] % 5 };
    match op {
        1 => {
            items.remove(params[2] as usize % len);
        }
        2 => {
            let item = items.remove(params[2] as usize % len);
            items.insert(params[3] as usize % len, item);
        }
        3 => {
            let at = params[2] as usize % len;
            items[at] = set(&items[at], "v", num(params[1] % 100));
        }
        4 => {
            let at = params[2] as usize % len;
            let held = items[at].get("n").map_or(0.0, Value::number);
            items[at] = set(
                &items[at],
                "n",
                Value::Num(held + f64::from(params[1] % 5) - 2.0),
            );
        }
        _ => {
            let at = params[2] as usize % (len + 1);
            items.insert(
                at,
                obj(vec![("n", Value::Num(0.0)), ("v", num(params[1] % 100))]),
            );
        }
    }
    Value::Arr(items)
}

/// A tree as nodes in pre-order, each with its fields and its children's indices.
struct Forest {
    nodes: Vec<(Value, Vec<usize>)>,
    roots: Vec<usize>,
}

impl Forest {
    fn read(value: &Value) -> Self {
        let mut forest = Self {
            nodes: Vec::new(),
            roots: Vec::new(),
        };
        for node in value.items() {
            let at = forest.add(node);
            forest.roots.push(at);
        }
        forest
    }

    fn add(&mut self, node: &Value) -> usize {
        let at = self.nodes.len();
        let mut fields = node.clone();
        if let Value::Obj(held) = &mut fields {
            held.remove("children");
        }
        self.nodes.push((fields, Vec::new()));
        for child in node.get("children").map_or(&[][..], Value::items) {
            let index = self.add(child);
            self.nodes[at].1.push(index);
        }
        at
    }

    fn write(&self, list: &[usize]) -> Value {
        Value::Arr(
            list.iter()
                .map(|at| {
                    let (fields, children) = &self.nodes[*at];
                    set(fields, "children", self.write(children))
                })
                .collect(),
        )
    }

    /// The list holding `node`: the roots or its parent's children.
    fn holder(&mut self, node: usize) -> &mut Vec<usize> {
        let parent = (0..self.nodes.len()).find(|at| self.nodes[*at].1.contains(&node));
        match parent {
            Some(parent) => &mut self.nodes[parent].1,
            None => &mut self.roots,
        }
    }

    /// The nodes reachable from the roots, in pre-order.
    fn order(&self) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack: Vec<usize> = self.roots.iter().rev().copied().collect();
        while let Some(at) = stack.pop() {
            out.push(at);
            stack.extend(self.nodes[at].1.iter().rev());
        }
        out
    }

    fn within(&self, node: usize, ancestor: usize) -> bool {
        if node == ancestor {
            return true;
        }
        self.nodes[ancestor]
            .1
            .iter()
            .any(|child| self.within(node, *child))
    }
}

type Fresh<'a> = &'a dyn Fn([u32; 4]) -> Value;
type Edit<'a> = &'a dyn Fn(&Value, [u32; 4]) -> Value;

fn tree(value: &Value, params: [u32; 4], fresh: Fresh<'_>, edit: Edit<'_>) -> Value {
    let mut forest = Forest::read(value);
    let order = forest.order();
    let count = order.len();
    let op = if count == 0 { 0 } else { params[0] % 4 };
    match op {
        1 => {
            let node = order[params[2] as usize % count];
            forest.holder(node).retain(|held| *held != node);
        }
        2 => {
            let node = order[params[2] as usize % count];
            let target = params[3] as usize % (count + 1);
            let under = order.get(target).copied();
            if under.is_some_and(|under| forest.within(under, node)) {
                return value.clone();
            }
            forest.holder(node).retain(|held| *held != node);
            let list = match under {
                Some(under) => &mut forest.nodes[under].1,
                None => &mut forest.roots,
            };
            let at = params[1] as usize % (list.len() + 1);
            list.insert(at, node);
        }
        3 => {
            let node = order[params[2] as usize % count];
            forest.nodes[node].0 = edit(&forest.nodes[node].0, params);
        }
        _ => {
            let target = params[2] as usize % (count + 1);
            let at = forest.nodes.len();
            forest.nodes.push((fresh(params), Vec::new()));
            let list = match order.get(target) {
                Some(under) => &mut forest.nodes[*under].1,
                None => &mut forest.roots,
            };
            let place = params[3] as usize % (list.len() + 1);
            list.insert(place, at);
        }
    }
    forest.write(&forest.roots.clone())
}

fn toggle(value: &Value, member: u32) -> Value {
    let mut members = value.items().to_vec();
    let member = num(member);
    if let Some(at) = members.iter().position(|held| *held == member) {
        members.remove(at);
    } else {
        members.push(member);
    }
    Value::Arr(members)
}

fn map(value: &Value, params: [u32; 4]) -> Value {
    let keys = ["a", "b", "c", "d", "e"];
    let key = keys[params[1] as usize % keys.len()];
    let mut out = value.clone();
    let Value::Obj(fields) = &mut out else {
        return out;
    };
    match params[0] % 4 {
        0 => {
            fields.insert(key.to_owned(), num(params[2] % 100));
        }
        1 => {
            fields.remove(key);
        }
        2 => {
            let tags = toggle(
                fields.get("tags").unwrap_or(&Value::Arr(Vec::new())),
                params[2] % 10,
            );
            fields.insert("tags".to_owned(), tags);
        }
        _ => {
            let held = fields.get("score").map_or(0.0, Value::number);
            fields.insert(
                "score".to_owned(),
                Value::Num(held + f64::from(params[2] % 5) - 2.0),
            );
        }
    }
    out
}

fn doc(value: &Value, params: [u32; 4]) -> Value {
    let blocks = value
        .get("blocks")
        .cloned()
        .unwrap_or(Value::Arr(Vec::new()));
    let op = params[0] % 8;
    let sub = [params[3] % 3, params[1], params[2] / 7, params[3] / 3];
    match op {
        0..=3 => {
            let fresh = |params: [u32; 4]| {
                obj(vec![
                    ("content", rich_value(&[], &[])),
                    (
                        "type",
                        Value::str(["p", "h1", "li"][params[1] as usize % 3]),
                    ),
                ])
            };
            let edit = |node: &Value, params: [u32; 4]| {
                set(
                    node,
                    "type",
                    Value::str(["p", "h1", "li"][params[1] as usize % 3]),
                )
            };
            let tree = tree(
                &blocks,
                [op, params[1], params[2], params[3]],
                &fresh,
                &edit,
            );
            set(value, "blocks", tree)
        }
        7 => {
            let title = value
                .get("title")
                .cloned()
                .unwrap_or_else(|| rich_value(&[], &[]));
            set(value, "title", rich(&title, sub))
        }
        _ => {
            let edit = |node: &Value, _: [u32; 4]| {
                let content = node
                    .get("content")
                    .cloned()
                    .unwrap_or_else(|| rich_value(&[], &[]));
                set(node, "content", rich(&content, sub))
            };
            let fresh = |_: [u32; 4]| Value::Null;
            let tree = tree(&blocks, [3, params[1], params[2], params[3]], &fresh, &edit);
            set(value, "blocks", tree)
        }
    }
}
