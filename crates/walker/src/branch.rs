//! A document at a version: what a replica holds, and what a replay's output is applied to.

use crate::graph::Lv;
use crate::log::Edit;
use crate::source::Source;
use crate::walker::{Length, Out, Walker};

/// What a branch's content is: text as a rope, or a list's items.
pub trait Sequence<C> {
    fn insert(&mut self, pos: usize, content: &[C]);
    fn remove(&mut self, pos: usize, len: usize);
    fn len(&self) -> usize;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Sequence<char> for jumprope::JumpRope {
    fn insert(&mut self, pos: usize, content: &[char]) {
        let text: String = content.iter().collect();
        jumprope::JumpRope::insert(self, pos, &text);
    }

    fn remove(&mut self, pos: usize, len: usize) {
        jumprope::JumpRope::remove(self, pos..pos + len);
    }

    fn len(&self) -> usize {
        self.len_chars()
    }
}

impl<C: Clone> Sequence<C> for Vec<C> {
    fn insert(&mut self, pos: usize, content: &[C]) {
        self.splice(pos..pos, content.iter().cloned());
    }

    fn remove(&mut self, pos: usize, len: usize) {
        self.drain(pos..pos + len);
    }

    fn len(&self) -> usize {
        Vec::len(self)
    }
}

/// A document's content at `version`, and the replay its merges continue: every event the branch
/// holds past the replay's base, placed, so a merge replays only the events it brings. The replay
/// is dropped where the branch's version is one event, a critical version among the events it
/// holds; an event standing behind the replay's base rebuilds it from the common version.
pub struct Branch<S> {
    pub content: S,
    pub version: Vec<Lv>,
    /// The items the log's empty version holds: a snapshot's, where the replica installed one.
    root: u32,
    walker: Option<Walker>,
    /// The version the kept replay stands at. Its owner moves `version` by its own edits, which
    /// the replay never placed: a merge places them first.
    held: Vec<Lv>,
}

impl<S> Branch<S> {
    #[must_use]
    pub const fn new(content: S, version: Vec<Lv>) -> Self {
        Self::rooted(content, version, 0)
    }

    #[must_use]
    pub const fn rooted(content: S, version: Vec<Lv>, root: u32) -> Self {
        Self {
            content,
            version,
            root,
            walker: None,
            held: Vec::new(),
        }
    }

    pub fn apply<C>(&mut self, outs: &[Out<C>])
    where
        S: Sequence<C>,
    {
        for out in outs {
            match out {
                Out::Insert { pos, content } => self.content.insert(*pos as usize, content),
                Out::Delete { pos, len } => self.content.remove(*pos as usize, *len as usize),
            }
        }
    }

    /// Merge every event of `version` this branch lacks; answers what changed, in order.
    pub fn merge<C: Clone>(&mut self, log: &dyn Source<C>, version: &[Lv]) -> Vec<Out<C>>
    where
        S: Sequence<C>,
    {
        let mut outs = Vec::new();
        let length = u32::try_from(self.content.len()).unwrap_or(u32::MAX);
        let mut walker = self
            .walker
            .take()
            .and_then(|walker| self.caught_up(log, walker))
            .unwrap_or_else(|| Walker::new(self.version.clone(), length));
        if !walker.advance(log, &self.version, version, &mut outs) {
            outs.clear();
            walker = Walker::build(
                log,
                &self.version,
                Length::Rooted {
                    shown: self.content.len(),
                    root: self.root,
                },
                version,
                &mut outs,
            );
        }
        let mut both = self.version.clone();
        both.extend_from_slice(version);
        self.version = log.history().dominators(&both);
        self.apply(&outs);
        if self.version.len() > 1 {
            self.held.clone_from(&self.version);
            self.walker = Some(walker);
        }
        outs
    }

    /// The kept replay, having placed the events the branch moved past it by (its owner's own
    /// edits, already in `content`), emitting nothing: none when the branch did not move forward
    /// from it, or one of those events stands behind its base.
    fn caught_up<C: Clone>(&self, log: &dyn Source<C>, mut walker: Walker) -> Option<Walker> {
        if self.held == self.version {
            return Some(walker);
        }
        let (behind, _) = log.history().diff(&self.held, &self.version);
        let mut placed = Vec::new();
        (behind.is_empty() && walker.advance(log, &self.held, &self.version, &mut placed))
            .then_some(walker)
    }

    /// The document at the log's every event, replayed from nothing. Wherever every event so far
    /// is behind one and every later event stands on it (a critical version, Eg-walker §3.5), the
    /// replay's state is dropped, and a run of events each standing on the one before applies
    /// directly to the content: only events concurrent with others build items.
    pub fn checkout<C: Clone>(log: &dyn Source<C>, content: S, outs: &mut Vec<Out<C>>) -> Self
    where
        S: Sequence<C>,
    {
        let entries: Vec<(Lv, Lv, Vec<Lv>)> = log
            .history()
            .all()
            .map(|entry| (entry.start, entry.end, entry.parents.clone()))
            .collect();
        // The least parent of any entry after each one: none below an event means every later
        // event stands on it.
        let mut least = vec![i64::MAX; entries.len()];
        let mut running = i64::MAX;
        for (at, (_, _, parents)) in entries.iter().enumerate().rev() {
            least[at] = running;
            let floor = parents
                .iter()
                .map(|parent| i64::from(*parent))
                .min()
                .unwrap_or(-1);
            running = running.min(floor);
        }
        let mut branch = Self::new(content, Vec::new());
        let mut walker: Option<Walker> = None;
        for (at, (start, end, parents)) in entries.iter().enumerate() {
            let newest = end - 1;
            let before = branch.version.clone();
            branch.version.retain(|head| !parents.contains(head));
            let sequential = branch.version.is_empty();
            branch.version.push(newest);
            branch.version.sort_unstable();
            let critical = branch.version.len() == 1 && least[at] >= i64::from(newest);
            if sequential && critical {
                let start_out = outs.len();
                log.pieces(*start, *end, |run, from, to| {
                    outs.push(direct(&run.edit, from, to));
                });
                branch.apply(&outs[start_out..]);
                walker = None;
                continue;
            }
            let state = walker.get_or_insert_with(|| {
                Walker::new(
                    before,
                    u32::try_from(branch.content.len()).unwrap_or(u32::MAX),
                )
            });
            let start_out = outs.len();
            state.traverse(log, *start, *end, Some(outs));
            branch.apply(&outs[start_out..]);
            if critical {
                walker = None;
            }
        }
        branch
    }
}

/// An event run's piece `from..to` as the operation it is, standing on the one before it.
fn direct<C: Clone>(edit: &Edit<C>, from: u32, to: u32) -> Out<C> {
    match edit {
        Edit::Insert { pos, content } => Out::Insert {
            pos: pos + from,
            content: content[from as usize..to as usize].to_vec(),
        },
        Edit::Delete { pos, forward, .. } => Out::Delete {
            pos: if *forward { *pos } else { pos - (to - 1) },
            len: to - from,
        },
    }
}
