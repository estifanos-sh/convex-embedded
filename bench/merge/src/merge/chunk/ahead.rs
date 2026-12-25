//! A session's return folded by hand in each content (docs/spec/sync/peers.yaml, Ahead): ahead
//! deletes, drops and moves that fold before the rows that place what they name, a re-key between,
//! and the inserts and puts that meet them. Each line carries what the field rendered, its kept
//! and met counts and a digest of its bytes.

use std::rc::Rc;

use sequence::chunk::codec::Chunk;
use sequence::chunk::directory::Directory;
use sequence::chunk::fold::{Bound, Content, Fold};
use sequence::chunk::items::{Index, Item, ItemId, Items, Node, Placed};
use sequence::chunk::key::{Author, El, Inc, Minter, Run, Tie, Who};
use sequence::chunk::keyed::Edit;
use sequence::chunk::list;
use sequence::chunk::map::Maps;
use sequence::chunk::op::Op;
use sequence::chunk::rank::{PRINCIPAL, Rank};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Chars, Seg, Span, Text};
use sequence::chunk::tree;
use sequence::{Kind, room};
use serde_json::json;
use value::Value;

use super::lists::Store;
use super::world::{Out, fault};

const OWN: u32 = 1000;
const MEMBER: u32 = 2000;

/// The tie of `writer`, one of [`OWN`] and [`MEMBER`], whichever place names it in a record.
const fn tied(writer: u32) -> Tie {
    0x5eed_0000_0000_0000 | writer as Tie
}

fn named(place: u32) -> Author {
    Author::new(Who::Named(place), Minter::Device)
}

fn under(off: i64, position: u32, (place, writer): (u32, u32)) -> Run {
    Rc::from(
        [
            El::inc(1),
            El::off(off),
            El::at(position, named(place), tied(writer)),
        ]
        .as_slice(),
    )
}

fn below(run: &Run, off: i64, position: u32, (place, writer): (u32, u32)) -> Run {
    let mut elements = run.to_vec();
    elements.push(El::off(off));
    elements.push(El::at(position, named(place), tied(writer)));
    Rc::from(elements)
}

fn span(run: Run, off: i64, len: usize) -> Span {
    Span { run, off, len }
}

fn member(place: u32, counter: i64) -> ItemId {
    ItemId {
        author: named(place),
        counter,
    }
}

fn seeded(counter: i64) -> ItemId {
    ItemId {
        author: Author::deployment(Who::Index(0)),
        counter,
    }
}

fn item(id: ItemId) -> Item {
    Item {
        id,
        value: Value::Float64(0.0),
        keyed: None,
    }
}

fn label(id: ItemId) -> String {
    match id.author.who() {
        Who::Index(0) => format!("S{}", id.counter),
        _ => format!("M{}", id.counter),
    }
}

/// The kinds an item declares.
fn housed() -> Kind {
    Kind::Map(vec![
        ("n".to_owned(), Kind::Count),
        ("tags".to_owned(), Kind::Set),
    ])
}

const fn ranked(principal: u8, depth: u64) -> Rank {
    Rank::room(
        [principal; PRINCIPAL],
        room::Rank {
            era: room::Era {
                successions: 0,
                removals: 0,
            },
            depth,
            author: room::Author {
                account: 0,
                device: 0,
            },
            turn: 0,
            op: 0,
        },
    )
}

struct Field {
    content: Content,
    router: Router,
    store: Store,
    maps: Maps,
    index: Index,
    next: Inc,
    version: u32,
    bound: Bound,
    kept: usize,
    met: usize,
    /// Whether each record took effect whole (docs/spec/fields/log.yaml, Follow).
    whole: Vec<bool>,
    /// The next fold's records' ranks, each by its place among them, and whether each was kept with
    /// its record.
    ranks: Vec<Option<Rank>>,
    floored: Vec<bool>,
    kind: Kind,
}

impl Field {
    fn new(content: Content, chars: usize) -> Out<Self> {
        let bound = Bound {
            bytes: usize::MAX,
            chars,
            runs: usize::MAX,
        };
        let run: Run = Rc::from([El::inc(1)].as_slice());
        let mut store = Store::default();
        let mut next = 1;
        let mut index = Index::default();
        let chunk = if content == Content::Text {
            Chunk::new(
                1,
                Text::new(vec![Seg {
                    run,
                    off: 0,
                    len: 5,
                    text: Chars::from("abcde"),
                }]),
            )
        } else {
            let keys = Text::new(vec![Seg {
                run: Rc::clone(&run),
                off: 0,
                len: 4,
                text: Chars::default(),
            }]);
            let entries = (0..4)
                .map(|at| Placed {
                    id: seeded(at),
                    run: Rc::clone(&run),
                    off: at,
                    node: (content == Content::Tree).then_some(Node { parent: None }),
                    floor: None,
                })
                .collect();
            let (made, ids) =
                list::index(entries, &bound, &mut next, 0, seeded(0)).map_err(fault)?;
            index = made;
            for each in ids {
                store.ids.insert(each.number, each);
            }
            let items = (0..4).map(|at| item(seeded(at))).collect();
            Chunk::list(1, keys, Items { list: items })
        };
        let router = Router::new(vec![Entry {
            inc: 1,
            version: 0,
            chars: u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX),
        }]);
        store.chunks.insert(1, chunk);
        Ok(Self {
            content,
            router,
            store,
            maps: Maps::default(),
            index,
            next,
            version: 1,
            bound,
            kept: 0,
            met: 0,
            whole: Vec::new(),
            ranks: Vec::new(),
            floored: Vec::new(),
            kind: match content {
                Content::Text => Kind::Text,
                Content::Tree => Kind::Tree(Box::new(housed())),
                _ => Kind::List(Box::new(housed())),
            },
        })
    }

    fn fold(&mut self, records: &[(&[u32], Vec<Op>)]) -> Out<()> {
        let mut fold = Fold::new(
            self.content,
            self.router.clone(),
            &self.maps,
            &mut self.store,
        )
        .indexed(self.index.clone())
        .keyed(Directory::default(), &self.kind);
        fold.following();
        for (at, (names, ops)) in records.iter().enumerate() {
            fold.ranked(self.ranks.get(at).copied().flatten());
            if let Some(refused) = fold.record(ops, names).map_err(fault)? {
                return Err(refused.to_string());
            }
            self.whole
                .push(fold.applied().is_some_and(|applied| applied.whole));
            self.floored
                .push(fold.applied().is_some_and(|applied| applied.floored));
        }
        let folded = fold
            .finish(&self.bound, &mut self.next, self.version)
            .map_err(fault)?;
        self.kept += folded.kept;
        self.met += folded.met;
        for chunk in folded.chunks {
            self.store.chunks.insert(chunk.inc, chunk);
        }
        for map in folded.maps {
            self.store.chunks.remove(&map.inc);
            self.maps.insert(map);
        }
        for ids in folded.ids {
            self.store.ids.insert(ids.number, ids);
        }
        self.index = folded.index;
        self.router = folded.router;
        self.version += 1;
        Ok(())
    }

    fn chunks(&self) -> Vec<&Chunk> {
        self.router
            .entries()
            .iter()
            .filter_map(|entry| self.store.chunks.get(&entry.inc))
            .collect()
    }

    fn view(&self) -> Out<Vec<String>> {
        let chunks = self.chunks();
        match self.content {
            Content::Text => Ok(vec![
                chunks.iter().map(|chunk| chunk.text.render()).collect(),
            ]),
            Content::Tree => {
                let shelves: Vec<_> = self
                    .index
                    .shelves()
                    .iter()
                    .filter_map(|shelf| self.store.ids.get(&shelf.number))
                    .collect();
                Ok(tree::render(&chunks, &shelves)
                    .map_err(fault)?
                    .iter()
                    .map(|node| {
                        let parent = node.parent.map_or_else(String::new, label);
                        format!("{}>{parent}", label(node.item.id))
                    })
                    .collect())
            }
            _ => Ok(list::render(&chunks)
                .iter()
                .map(|item| label(item.id))
                .collect()),
        }
    }

    fn hash(&self) -> Out<u32> {
        let mut out = value::Writer::new();
        self.router.write(&mut out);
        self.index.write(&mut out).map_err(fault)?;
        let mut all = out.finish();
        for chunk in self.chunks() {
            all.extend(chunk.encode().map_err(fault)?);
        }
        for shelf in self.index.shelves() {
            if let Some(ids) = self.store.ids.get(&shelf.number) {
                all.extend(ids.encode().map_err(fault)?);
            }
        }
        Ok(all.iter().fold(0x811c_9dc5_u32, |hash, byte| {
            (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
        }))
    }

    fn line(&self, name: &str, expected: &[&str], kept: usize, met: usize) -> Out<bool> {
        let view = self.view()?;
        let right = view == expected && self.kept == kept && self.met == met;
        println!(
            "{}",
            json!({
                "ahead": name,
                "view": view,
                "kept": self.kept,
                "met": self.met,
                "whole": self.whole,
                "floored": self.floored,
                "digest": format!("{:08x}", self.hash()?),
                "expected": right,
            })
        );
        Ok(right)
    }
}

fn text() -> Out<bool> {
    let mut field = Field::new(Content::Text, 4)?;
    let first = under(1, 7, (1, MEMBER));
    let second = under(3, 7, (1, MEMBER));
    field.fold(&[(
        &[OWN, MEMBER],
        vec![
            Op::Ahead(Box::new(Op::Delete {
                spans: vec![span(Rc::clone(&first), 1, 1)],
            })),
            Op::Insert {
                spans: vec![span(below(&first, 1, 5, (0, OWN)), 0, 1)],
                text: "k".to_owned(),
            },
            Op::Insert {
                spans: vec![span(below(&second, 1, 5, (0, OWN)), 0, 1)],
                text: "j".to_owned(),
            },
        ],
    )])?;
    field.fold(&[(
        &[MEMBER],
        vec![
            Op::Insert {
                spans: vec![span(under(1, 7, (0, MEMBER)), 0, 3)],
                text: "xyz".to_owned(),
            },
            Op::Insert {
                spans: vec![span(under(3, 7, (0, MEMBER)), 0, 3)],
                text: "pqr".to_owned(),
            },
        ],
    )])?;
    field.fold(&[(
        &[OWN, MEMBER],
        vec![Op::Ahead(Box::new(Op::Delete {
            spans: vec![span(first, 0, 1)],
        }))],
    )])?;
    field.line("text", &["abkzcdpqjre"], 1, 1)
}

fn items(content: Content, again: bool) -> Out<bool> {
    let tree = content == Content::Tree;
    let mut field = Field::new(content, 3)?;
    let moved = under(2, 9, (0, OWN));
    let mut ahead: Vec<Op> = Op::drops(&[member(1, 0)])
        .map(|op| Op::Ahead(Box::new(op)))
        .collect();
    ahead.push(Op::Ahead(Box::new(if tree {
        Op::Hang {
            id: member(1, 1),
            parent: Some(seeded(1)),
            span: span(moved, 0, 1),
        }
    } else {
        Op::Move {
            id: member(1, 1),
            span: span(moved, 0, 1),
        }
    })));
    if tree {
        ahead.push(Op::Ahead(Box::new(Op::Hang {
            id: member(1, 3),
            parent: Some(seeded(99)),
            span: span(under(3, 9, (0, OWN)), 0, 1),
        })));
    }
    field.fold(&[(&[OWN, MEMBER], ahead)])?;
    let len = if tree { 4 } else { 3 };
    let spans = vec![span(under(1, 7, (0, MEMBER)), 0, len)];
    let items = (0..i64::try_from(len).unwrap_or(0))
        .map(|at| item(member(0, at)))
        .collect();
    let put = if tree {
        Op::Nest {
            parent: None,
            spans,
            items,
        }
    } else {
        Op::Put { spans, items }
    };
    if again {
        field.fold(&[(&[MEMBER], vec![put.clone()])])?;
    }
    field.fold(&[(&[MEMBER], vec![put])])?;
    if tree {
        field.line(
            "tree",
            &["S0>", "S1>", "M1>S1", "M2>", "M3>", "S2>", "S3>"],
            3,
            3 + usize::from(again),
        )
    } else {
        field.line(
            "list",
            &["S0", "S1", "M2", "S2", "M1", "S3"],
            2,
            2 + usize::from(again),
        )
    }
}

/// Every way an op of a list or a tree takes effect whole or in part, one a record
/// (docs/spec/fields/log.yaml, Follow), each beside whether it did and whether its rank was kept.
fn partial(content: Content) -> Out<bool> {
    let tree = content == Content::Tree;
    let mut field = Field::new(content, usize::MAX)?;
    let key = |position: u32| span(under(1, position, (0, MEMBER)), 0, 1);
    let put = |counter: i64, position: u32, parent: Option<ItemId>| {
        let fields = std::iter::once(("k", Value::Float64(1.0))).collect();
        let items = vec![Item {
            value: Value::Object(fields),
            ..item(member(0, counter))
        }];
        let spans = vec![key(position)];
        if tree {
            Op::Nest {
                parent,
                spans,
                items,
            }
        } else {
            Op::Put { spans, items }
        }
    };
    let moved = |counter: i64, position: u32, parent: Option<ItemId>| {
        let (id, span) = (member(0, counter), key(position));
        if tree {
            Op::Hang { id, parent, span }
        } else {
            Op::Move { id, span }
        }
    };
    let set = |counter: i64, value: f64| Op::Set {
        id: member(0, counter),
        key: "k".to_owned(),
        value: Some(Value::Float64(value)),
    };
    let within = |path: &str, edit: Edit| Op::Keyed {
        item: Some(member(0, 0)),
        path: vec![path.to_owned()],
        edit,
    };
    let dropped = |counter: i64| Op::Drop {
        items: std::iter::once(member(0, counter)).collect(),
    };
    let tag = || Edit::Add(Value::Float64(7.0));
    let (low, high) = (Some(ranked(1, 1)), Some(ranked(1, 2)));
    let (top, other) = (Some(ranked(1, 3)), Some(ranked(2, 1)));
    // An item, and one put at the key it took.
    let mut steps = vec![
        (put(0, 7, None), None, true, false),
        (put(1, 7, None), None, false, false),
        // Its value: the same again, one its rank leaves as a floor, one that floor refuses, and
        // one of another principal, which it neither refuses nor is moved by.
        (set(0, 1.0), None, false, false),
        (set(0, 2.0), high, true, true),
        (set(0, 3.0), low, false, true),
        (set(0, 4.0), other, true, false),
        (set(9, 1.0), None, false, false),
        // Its entries.
        (within("n", Edit::Count(2)), high, true, false),
        (within("n", Edit::Count(0)), None, false, false),
        (within("tags", tag()), high, true, true),
        (within("tags", tag()), None, false, false),
        (within("tags", tag()), low, false, true),
        (within("tags", Edit::Unset), top, true, true),
        (within("tags", Edit::Unset), None, false, false),
        // Its place: moved, moved under a floor, and moved onto a key taken.
        (moved(0, 9, None), high, true, true),
        (moved(0, 11, None), low, false, true),
        (moved(0, 9, None), None, false, false),
        // Put again as it stands, dropped by an op sent as ahead of it, and dropped again.
        (put(0, 13, None), None, false, false),
        (Op::Ahead(Box::new(dropped(0))), None, true, false),
        (dropped(0), None, false, false),
        // Dropped ahead of its put, and that put.
        (Op::Ahead(Box::new(dropped(5))), None, false, false),
        (put(5, 15, None), None, false, false),
    ];
    if tree {
        steps.extend([
            (put(6, 17, None), None, true, false),
            (put(7, 19, Some(member(0, 6))), None, true, false),
            // Under a node that is gone, and under one below itself.
            (put(8, 21, Some(member(0, 5))), None, false, false),
            (moved(6, 23, Some(member(0, 7))), None, false, false),
            (dropped(6), None, true, false),
            // A node whose parent is dropped shows on no page.
            (set(7, 9.0), None, false, false),
            (moved(7, 25, None), None, false, false),
            (dropped(7), None, false, false),
        ]);
    }
    field.ranks = steps.iter().map(|(_, rank, ..)| *rank).collect();
    let records: Vec<_> = steps
        .iter()
        .map(|(op, ..)| ([MEMBER], vec![op.clone()]))
        .collect();
    let records: Vec<_> = records
        .iter()
        .map(|(names, ops)| (names.as_slice(), ops.clone()))
        .collect();
    field.fold(&records)?;
    let whole: Vec<_> = steps.iter().map(|(_, _, whole, _)| *whole).collect();
    let floored: Vec<_> = steps.iter().map(|(.., floored)| *floored).collect();
    let right = field.whole == whole && field.floored == floored;
    let name = if tree { "tree in part" } else { "list in part" };
    let view: &[&str] = if tree {
        &["S0>", "S1>", "S2>", "S3>"]
    } else {
        &["S0", "S1", "S2", "S3"]
    };
    Ok(field.line(name, view, 1, 1)? && right)
}

pub(super) fn run() -> Out<bool> {
    let text = text()?;
    let list = items(Content::List, false)?;
    let tree = items(Content::Tree, false)?;
    let list_again = items(Content::List, true)?;
    let tree_again = items(Content::Tree, true)?;
    let list_partial = partial(Content::List)?;
    let tree_partial = partial(Content::Tree)?;
    Ok(text && list && tree && list_again && tree_again && list_partial && tree_partial)
}
