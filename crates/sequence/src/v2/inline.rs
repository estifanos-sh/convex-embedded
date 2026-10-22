//! A container's pages held in its directory entry (docs/laws/component.md): while a container's
//! level-0 pages hold at most `BUDGET` bytes, its trees persist into the entry that files its
//! tops, and the directory's own grouping packs those entries into its rows, so a field of many
//! small containers is as many rows as its bytes fill, not one a container. Past it, the
//! container's trees take rows of their own. An entry holds every page its trees reach, written
//! whole each time the container changes, so its pages stand on nothing a clone of the field
//! shares: `count (key lp(page))*` in key order.
//! `packages/embedded/src/sequence/v2/inline.ts` is the same.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use crate::error::Error;

use super::order::OrderPage;
use super::store::{Key, Nodes, Page, Tree, BUDGET};
use super::view::ViewPage;

/// A container's trees, as [`Inline::persist`] measures and releases them.
pub trait Trees {
    /// The bytes its level-0 pages encode to, counted until they pass `limit`.
    fn content(&mut self, limit: u64) -> Result<u64, Error>;
    /// Forget every row its pages stand in, retiring each in `into` when given, its pages remade
    /// apart from any a clone shares: the next persist writes every page.
    fn forget(&mut self, into: Option<&mut dyn Nodes>) -> Result<(), Error>;
}

/// A held page: its tree, its bytes, and the page, decoded once a walk reads it.
struct Held {
    tree: Tree,
    page: OnceLock<Arc<Page>>,
    bytes: Vec<u8>,
}

/// A container's pages by their key's bytes.
#[derive(Default)]
pub struct Inline {
    pages: BTreeMap<Vec<u8>, Held>,
}

impl std::fmt::Debug for Inline {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Inline")
            .field("pages", &self.pages.len())
            .finish()
    }
}

fn name(key: &Key) -> Vec<u8> {
    let mut out = value::Writer::new();
    key.write(&mut out);
    out.finish()
}

impl Inline {
    /// Persist `trees` through `persist`: into an entry of their own, every page written, while
    /// their level-0 pages hold at most `BUDGET` bytes, else into `nodes`. `held` says whether
    /// the container's pages were its entry's; one whose pages were rows retires them in `nodes`
    /// as it moves into its entry.
    pub fn persist<T: Trees + ?Sized, R>(
        nodes: &mut dyn Nodes,
        held: bool,
        trees: &mut T,
        persist: &mut dyn FnMut(&mut T, &mut dyn Nodes) -> Result<R, Error>,
    ) -> Result<(R, Option<Self>), Error> {
        if trees.content(BUDGET)? <= BUDGET {
            trees.forget(if held { None } else { Some(nodes) })?;
            let mut into = Self::default();
            let out = persist(trees, &mut into)?;
            return Ok((out, Some(into)));
        }
        if held {
            trees.forget(None)?;
        }
        Ok((persist(trees, nodes)?, None))
    }

    /// `count (key lp(page))*`, in key order: none for a container whose pages are rows.
    pub fn write(out: &mut value::Writer, inline: Option<&Self>) {
        let Some(inline) = inline else {
            out.count(0);
            return;
        };
        out.count(inline.pages.len());
        for (name, held) in &inline.pages {
            out.raw(name);
            out.bytes(&held.bytes);
        }
    }

    /// Whether an entry holds pages, its count read and the pages left unread.
    pub fn holds(reader: &mut value::Reader<'_>) -> Result<bool, value::Refusal> {
        Ok(reader.count()? > 0)
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Option<Self>, value::Refusal> {
        let count = reader.count()?;
        if count == 0 {
            return Ok(None);
        }
        let mut pages = BTreeMap::new();
        for _ in 0..count {
            let start = reader.rest();
            let tree = Key::read(reader)?.position.tree;
            let named = start
                .get(..start.len() - reader.rest().len())
                .unwrap_or_default()
                .to_vec();
            let bytes = reader.bytes()?;
            pages.insert(
                named,
                Held {
                    tree,
                    page: OnceLock::new(),
                    bytes,
                },
            );
        }
        Ok(Some(Self { pages }))
    }

    /// Keeps only the pages of `tree`: those a walk may still read once the rest are decoded.
    pub fn keep(&mut self, tree: Tree) {
        self.pages.retain(|_, held| held.tree == tree);
    }
}

impl Nodes for Inline {
    fn read(&self, key: &Key) -> Result<Arc<Page>, Error> {
        let held = self
            .pages
            .get(&name(key))
            .ok_or_else(|| Error::Store(format!("an entry holds no page at {key:?}")))?;
        if let Some(page) = held.page.get() {
            return Ok(Arc::clone(page));
        }
        let page = Arc::new(match key.position.tree {
            Tree::Order => Page::Order(OrderPage::decode(&held.bytes)?),
            Tree::View | Tree::Marks | Tree::Directory | Tree::Starts => {
                Page::View(ViewPage::decode(&held.bytes)?)
            }
        });
        Ok(Arc::clone(held.page.get_or_init(|| page)))
    }

    fn write(&mut self, page: Page) -> Result<Key, Error> {
        let key = Key {
            position: page.position().clone(),
            version: 0,
        };
        let bytes = page.encode();
        self.pages.insert(
            name(&key),
            Held {
                tree: key.position.tree,
                page: OnceLock::from(Arc::new(page)),
                bytes,
            },
        );
        Ok(key)
    }

    fn retire(&mut self, key: &Key) -> Result<(), Error> {
        self.pages.remove(&name(key));
        Ok(())
    }
}
