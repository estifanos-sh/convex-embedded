//! One persistent chunked order with weighted ranks, shared by every ordered container.
//!
//! Entries sit in chunks of at most [`CHUNK_MAX`] entries (and an item's weight cap across more
//! than one entry), and chunks in a balanced tree keyed by a
//! `u128` label that only grows between neighbours. A locator from an entry to its chunk label
//! survives every edit that does not relabel that chunk, so a container keeps its own identity →
//! label index and asks this order only by label. Each subtree carries its total weight and its
//! least depth: weight answers rank and select in O(log chunks), and depth finds where an entry's
//! causal subtree ends without walking it.

use std::sync::Arc;

pub(crate) const CHUNK_MAX: usize = 64;
/// The smallest label range a relabel spreads over: `2^2` labels, so every step is at least two.
const SPREAD_FROM_LEVEL: u8 = 2;
/// How far past the last chunk a split at the end places its new chunk: an order grown only by
/// appending gets `2^64` splits before it needs a relabel.
const TAIL_STEP: u128 = 1 << 64;

/// What one ordered entry contributes: how many visible items it stands for, and how deep it
/// sits in its container's anchor forest.
pub(crate) trait Item: Clone {
    /// The most weight a chunk of more than one entry holds.
    const CHUNK_WEIGHT: usize = usize::MAX;

    fn weight(&self) -> usize;
    fn depth(&self) -> usize;
}

/// What an order tells its container as it writes: every chunk it writes, and every label it
/// takes out (a chunk emptied, or a relabel moving a chunk to a new label), so a projection of the
/// order can follow both. A closure over the chunks written is one.
pub(crate) trait Index<E> {
    fn written(&mut self, chunk: &Chunk<E>);

    fn removed(&mut self, label: u128) {
        let _ = label;
    }
}

impl<E, F: FnMut(&Chunk<E>)> Index<E> for F {
    fn written(&mut self, chunk: &Chunk<E>) {
        self(chunk);
    }
}

pub(crate) struct Chunk<E> {
    pub(crate) label: u128,
    pub(crate) entries: Vec<E>,
    pub(crate) total: usize,
    minimum_depth: usize,
}

struct Node<E> {
    left: Option<Arc<Node<E>>>,
    chunk: Arc<Chunk<E>>,
    right: Option<Arc<Node<E>>>,
    height: u8,
    total_chunks: usize,
    total: usize,
    minimum_depth: usize,
}

/// A walk over visible entries from a weighted offset.
pub(crate) struct Cursor<'a, E> {
    pending: Vec<&'a Node<E>>,
    pub(crate) current: Option<&'a Chunk<E>>,
    pub(crate) entry: usize,
    /// How far into `current`'s entry the offset lands.
    pub(crate) skip: usize,
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) examined: usize,
}

pub(crate) struct Order<E> {
    root: Option<Arc<Node<E>>>,
    /// Chunks and entries a subtree seek examined, so cost gates count work rather than time.
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) examined: Arc<std::sync::atomic::AtomicUsize>,
}

impl<E> Clone for Order<E> {
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
            #[cfg(any(test, feature = "testkit"))]
            examined: Arc::clone(&self.examined),
        }
    }
}

impl<E> Default for Order<E> {
    fn default() -> Self {
        Self {
            root: None,
            #[cfg(any(test, feature = "testkit"))]
            examined: Arc::default(),
        }
    }
}

impl<E: Item> Order<E> {
    /// Replace the whole order with `entries`, evenly labelled.
    pub(crate) fn replace(&mut self, entries: &[E], index: &mut impl Index<E>) {
        let count = entries.len().div_ceil(CHUNK_MAX);
        let step = u128::MAX / u128::try_from(count + 1).expect("chunk count fits");
        let chunks = entries
            .chunks(CHUNK_MAX)
            .enumerate()
            .map(|(at, entries)| {
                Self::chunk(
                    step * u128::try_from(at + 1).expect("chunk index fits"),
                    entries.to_vec(),
                )
            })
            .collect::<Vec<_>>();
        self.root = Self::tree(&chunks);
        for chunk in &chunks {
            index.written(chunk);
        }
    }

    /// Start an empty order with one entry.
    pub(crate) fn seed(&mut self, entry: E, index: &mut impl Index<E>) {
        let chunk = Self::chunk(u128::MAX / 2, vec![entry]);
        self.root = Some(Self::node(None, Arc::clone(&chunk), None));
        index.written(&chunk);
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    pub(crate) fn find(&self, label: u128) -> Option<&Arc<Chunk<E>>> {
        let mut root = self.root.as_ref()?;
        loop {
            match label.cmp(&root.chunk.label) {
                std::cmp::Ordering::Equal => return Some(&root.chunk),
                std::cmp::Ordering::Less => root = root.left.as_ref()?,
                std::cmp::Ordering::Greater => root = root.right.as_ref()?,
            }
        }
    }

    /// The chunk after the one labelled `label`.
    pub(crate) fn after(&self, label: u128) -> Option<&Arc<Chunk<E>>> {
        Self::successor(self.root.as_ref()?, label)
    }

    /// The chunk before the one labelled `label`.
    pub(crate) fn before(&self, label: u128) -> Option<&Arc<Chunk<E>>> {
        Self::preceding_in(self.root.as_ref()?, label)
    }

    pub(crate) fn first(&self) -> Option<&Arc<Chunk<E>>> {
        let mut root = self.root.as_ref()?;
        while let Some(left) = root.left.as_ref() {
            root = left;
        }
        Some(&root.chunk)
    }

    /// Rewrite the chunk at `label` with `edit`, splitting it when it outgrows a chunk and
    /// relabelling neighbours when no label is left between them. Every chunk written is handed
    /// to `index`. Answers how many chunks a relabel moved.
    pub(crate) fn edit(
        &mut self,
        label: u128,
        edit: impl FnOnce(&mut Vec<E>),
        index: &mut impl Index<E>,
    ) -> usize {
        let root = self.root.as_ref().expect("edited order has chunks");
        let mut entries = Self::find_in(root, label)
            .expect("edited order chunk")
            .entries
            .clone();
        edit(&mut entries);
        if entries.is_empty() {
            self.root = Self::remove(root, label);
            index.removed(label);
            return 0;
        }
        let weight = entries.iter().map(Item::weight).sum::<usize>();
        if entries.len() <= CHUNK_MAX && (entries.len() < 2 || weight <= E::CHUNK_WEIGHT) {
            let chunk = Self::chunk(label, entries);
            self.root = Some(Self::write(root, Arc::clone(&chunk)));
            index.written(&chunk);
            return 0;
        }
        let mut label = label;
        let mut moved = 0;
        loop {
            let root = self.root.as_ref().expect("edited order has chunks");
            let successor = Self::successor(root, label).map(|chunk| chunk.label);
            // The last chunk has no neighbour to meet: halving the gap to the end of the label
            // space would spend it in 128 appends and relabel on every split after, so a split
            // there steps a fixed distance instead.
            let gap = successor.map_or((u128::MAX - label) / 2, |next| (next - label) / 2);
            let gap = if successor.is_none() {
                gap.min(TAIL_STEP)
            } else {
                gap
            };
            if let Some(right) = label.checked_add(gap).filter(|at| *at > label) {
                let at = if entries.len() > CHUNK_MAX {
                    entries.len() / 2
                } else {
                    let mut before = 0;
                    entries
                        .iter()
                        .position(|entry| {
                            before += entry.weight();
                            before * 2 >= weight
                        })
                        .map_or(1, |at| at + 1)
                        .clamp(1, entries.len() - 1)
                };
                let right_entries = entries.split_off(at);
                let left = Self::chunk(label, entries);
                let right = Self::chunk(right, right_entries);
                let root = Self::write(root, Arc::clone(&left));
                self.root = Some(Self::insert(&root, &right));
                index.written(&left);
                index.written(&right);
                return moved;
            }
            let (count, relabelled) = self.spread(label, index);
            moved += count;
            label = relabelled;
        }
    }

    /// Take out every entry from `from` through `to`, inclusive and in order. Labels are only
    /// removed, never moved, so the chunks after `from` are still found by their labels.
    pub(crate) fn cut(
        &mut self,
        from: (u128, usize),
        to: (u128, usize),
        index: &mut impl Index<E>,
    ) -> Vec<E> {
        let mut removed = Vec::new();
        let (mut label, mut start) = from;
        loop {
            let root = self.root.as_ref().expect("cut order has chunks");
            let last = label == to.0;
            let next = (!last).then(|| {
                Self::successor(root, label)
                    .expect("cut range ends in a later chunk")
                    .label
            });
            self.edit(
                label,
                |entries| {
                    let end = if last { to.1 + 1 } else { entries.len() };
                    removed.extend(entries.drain(start..end));
                },
                index,
            );
            let Some(next) = next else {
                return removed;
            };
            label = next;
            start = 0;
        }
    }

    /// Where an entry ordered by `compare` sits in an order kept sorted by it: the chunk and the
    /// index of the first entry not before it, or the last chunk's end.
    pub(crate) fn seek(&self, compare: impl Fn(&E) -> std::cmp::Ordering) -> Option<(u128, usize)> {
        let mut root = self.root.as_ref()?;
        loop {
            let entries = &root.chunk.entries;
            let first = entries.first().expect("nonempty chunk");
            let last = entries.last().expect("nonempty chunk");
            if compare(first) == std::cmp::Ordering::Greater {
                match root.left.as_ref() {
                    Some(left)
                        if compare(
                            &Self::last_in(left).entries[Self::last_in(left).entries.len() - 1],
                        ) != std::cmp::Ordering::Less =>
                    {
                        root = left;
                        continue;
                    }
                    _ => return Some((root.chunk.label, 0)),
                }
            }
            if compare(last) == std::cmp::Ordering::Less {
                if let Some(right) = root.right.as_ref() {
                    root = right;
                    continue;
                }
                return Some((root.chunk.label, entries.len()));
            }
            let at = entries.partition_point(|entry| compare(entry) == std::cmp::Ordering::Less);
            return Some((root.chunk.label, at));
        }
    }

    /// The total weight of every chunk before `label`.
    pub(crate) fn prefix(&self, label: u128) -> usize {
        let mut cursor = self.root.as_deref();
        let mut before = 0;
        while let Some(node) = cursor {
            #[cfg(any(test, feature = "testkit"))]
            self.examined
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if label < node.chunk.label {
                cursor = node.left.as_deref();
                continue;
            }
            before += Self::total(node.left.as_ref());
            if label == node.chunk.label {
                return before;
            }
            before += node.chunk.total;
            cursor = node.right.as_deref();
        }
        before
    }

    /// The last entry of the subtree that starts at entry `at` of chunk `label`, whose depth is
    /// `depth`: the entry before the first later one no deeper than it, or the order's last.
    pub(crate) fn subtree_end(
        &self,
        label: u128,
        at: usize,
        depth: usize,
    ) -> Option<(u128, usize)> {
        let root = self.root.as_ref()?;
        let chunk = Self::find_in(root, label)?;
        #[cfg(any(test, feature = "testkit"))]
        self.examined
            .fetch_add(chunk.entries.len(), std::sync::atomic::Ordering::Relaxed);
        if let Some(boundary) = chunk.entries[at + 1..]
            .iter()
            .position(|entry| entry.depth() <= depth)
        {
            return Some((label, at + boundary));
        }
        let mut visited = 0;
        let boundary = Self::depth_boundary(Some(root), label, depth, &mut visited);
        #[cfg(any(test, feature = "testkit"))]
        self.examined
            .fetch_add(visited, std::sync::atomic::Ordering::Relaxed);
        if let Some(boundary) = boundary {
            let index = boundary
                .entries
                .iter()
                .position(|entry| entry.depth() <= depth)?;
            if index > 0 {
                return Some((boundary.label, index - 1));
            }
            let preceding = Self::preceding_in(root, boundary.label)?;
            return Some((preceding.label, preceding.entries.len() - 1));
        }
        let last = Self::last_in(root);
        Some((last.label, last.entries.len() - 1))
    }

    /// Where a walk of visible weight from offset `start` begins.
    pub(crate) fn position(&self, mut start: usize) -> Cursor<'_, E> {
        let mut pending = Vec::new();
        let mut current = None;
        let mut entry = 0;
        let mut cursor = self.root.as_deref();
        while let Some(node) = cursor {
            let left = Self::total(node.left.as_ref());
            if start < left {
                pending.push(node);
                cursor = node.left.as_deref();
                continue;
            }
            let within = start - left;
            if within < node.chunk.total {
                current = Some(node.chunk.as_ref());
                let mut skipped = 0;
                for (index, candidate) in node.chunk.entries.iter().enumerate() {
                    if within < skipped + candidate.weight() {
                        entry = index;
                        start = within - skipped;
                        break;
                    }
                    skipped += candidate.weight();
                }
                Self::push_visible_left(node.right.as_deref(), &mut pending);
                break;
            }
            start = within - node.chunk.total;
            cursor = node.right.as_deref();
        }
        Cursor {
            pending,
            current,
            entry,
            skip: start,
            #[cfg(any(test, feature = "testkit"))]
            examined: 0,
        }
    }

    /// The next entry of weight from `cursor`.
    pub(crate) fn next<'a>(&'a self, cursor: &mut Cursor<'a, E>) -> Option<&'a E> {
        self.root.as_ref()?;
        loop {
            if let Some(chunk) = cursor.current {
                if let Some(entry) = chunk.entries.get(cursor.entry) {
                    cursor.entry += 1;
                    #[cfg(any(test, feature = "testkit"))]
                    {
                        cursor.examined += 1;
                    }
                    if entry.weight() == 0 {
                        continue;
                    }
                    return Some(entry);
                }
            }
            let node = cursor.pending.pop()?;
            #[cfg(any(test, feature = "testkit"))]
            {
                cursor.examined += 1;
            }
            cursor.current = (node.chunk.total > 0).then_some(&node.chunk);
            cursor.entry = 0;
            Self::push_visible_left(node.right.as_deref(), &mut cursor.pending);
        }
    }

    pub(crate) fn length(&self) -> usize {
        Self::total(self.root.as_ref())
    }

    pub(crate) fn chunks(&self) -> Vec<Arc<Chunk<E>>> {
        fn walk<E>(root: Option<&Node<E>>, into: &mut Vec<Arc<Chunk<E>>>) {
            let Some(root) = root else { return };
            walk(root.left.as_deref(), into);
            into.push(Arc::clone(&root.chunk));
            walk(root.right.as_deref(), into);
        }
        let mut chunks = Vec::new();
        walk(self.root.as_deref(), &mut chunks);
        chunks
    }

    /// The first chunk after `after` holding an entry no deeper than `depth`, counting the nodes
    /// it visits into `visited`.
    fn depth_boundary<'a>(
        root: Option<&'a Arc<Node<E>>>,
        after: u128,
        depth: usize,
        visited: &mut usize,
    ) -> Option<&'a Arc<Chunk<E>>> {
        let root = root?;
        *visited += 1;
        if root.minimum_depth > depth {
            return None;
        }
        if root.chunk.label <= after {
            return Self::depth_boundary(root.right.as_ref(), after, depth, visited);
        }
        Self::depth_boundary(root.left.as_ref(), after, depth, visited)
            .or_else(|| (root.chunk.minimum_depth <= depth).then_some(&root.chunk))
            .or_else(|| Self::depth_boundary(root.right.as_ref(), after, depth, visited))
    }

    fn chunk(label: u128, mut entries: Vec<E>) -> Arc<Chunk<E>> {
        // A chunk is written once and shared by every later version of the order, so the slack an
        // edit's splice or split left in its vector would be held for the life of the field.
        entries.shrink_to_fit();
        Arc::new(Chunk {
            label,
            total: entries.iter().map(Item::weight).sum(),
            minimum_depth: entries
                .iter()
                .map(Item::depth)
                .min()
                .expect("nonempty chunk"),
            entries,
        })
    }

    fn node(
        left: Option<Arc<Node<E>>>,
        chunk: Arc<Chunk<E>>,
        right: Option<Arc<Node<E>>>,
    ) -> Arc<Node<E>> {
        Arc::new(Node {
            minimum_depth: chunk
                .minimum_depth
                .min(left.as_ref().map_or(usize::MAX, |node| node.minimum_depth))
                .min(right.as_ref().map_or(usize::MAX, |node| node.minimum_depth)),
            height: 1 + Self::height(left.as_ref()).max(Self::height(right.as_ref())),
            total_chunks: 1 + Self::count(left.as_ref()) + Self::count(right.as_ref()),
            total: Self::total(left.as_ref()) + chunk.total + Self::total(right.as_ref()),
            left,
            chunk,
            right,
        })
    }

    fn tree(chunks: &[Arc<Chunk<E>>]) -> Option<Arc<Node<E>>> {
        let middle = chunks.len() / 2;
        let chunk = chunks.get(middle)?;
        Some(Self::node(
            Self::tree(&chunks[..middle]),
            Arc::clone(chunk),
            Self::tree(&chunks[middle + 1..]),
        ))
    }

    fn insert(root: &Arc<Node<E>>, chunk: &Arc<Chunk<E>>) -> Arc<Node<E>> {
        if chunk.label < root.chunk.label {
            let left = root.left.as_ref().map_or_else(
                || Self::node(None, Arc::clone(chunk), None),
                |left| Self::insert(left, chunk),
            );
            Self::balance(Self::node(
                Some(left),
                Arc::clone(&root.chunk),
                root.right.clone(),
            ))
        } else {
            let right = root.right.as_ref().map_or_else(
                || Self::node(None, Arc::clone(chunk), None),
                |right| Self::insert(right, chunk),
            );
            Self::balance(Self::node(
                root.left.clone(),
                Arc::clone(&root.chunk),
                Some(right),
            ))
        }
    }

    fn write(root: &Arc<Node<E>>, chunk: Arc<Chunk<E>>) -> Arc<Node<E>> {
        if chunk.label == root.chunk.label {
            return Self::node(root.left.clone(), chunk, root.right.clone());
        }
        if chunk.label < root.chunk.label {
            let left = Self::write(root.left.as_ref().expect("order chunk exists"), chunk);
            Self::node(Some(left), Arc::clone(&root.chunk), root.right.clone())
        } else {
            let right = Self::write(root.right.as_ref().expect("order chunk exists"), chunk);
            Self::node(root.left.clone(), Arc::clone(&root.chunk), Some(right))
        }
    }

    fn find_in(root: &Arc<Node<E>>, label: u128) -> Option<&Arc<Chunk<E>>> {
        match label.cmp(&root.chunk.label) {
            std::cmp::Ordering::Equal => Some(&root.chunk),
            std::cmp::Ordering::Less => root
                .left
                .as_ref()
                .and_then(|left| Self::find_in(left, label)),
            std::cmp::Ordering::Greater => root
                .right
                .as_ref()
                .and_then(|right| Self::find_in(right, label)),
        }
    }

    fn successor(root: &Arc<Node<E>>, label: u128) -> Option<&Arc<Chunk<E>>> {
        if root.chunk.label <= label {
            return root
                .right
                .as_ref()
                .and_then(|right| Self::successor(right, label));
        }
        root.left
            .as_ref()
            .and_then(|left| Self::successor(left, label))
            .or(Some(&root.chunk))
    }

    fn preceding_in(root: &Arc<Node<E>>, label: u128) -> Option<&Arc<Chunk<E>>> {
        if root.chunk.label >= label {
            return root
                .left
                .as_ref()
                .and_then(|left| Self::preceding_in(left, label));
        }
        root.right
            .as_ref()
            .and_then(|right| Self::preceding_in(right, label))
            .or(Some(&root.chunk))
    }

    fn last_in(mut root: &Arc<Node<E>>) -> &Arc<Chunk<E>> {
        while let Some(right) = root.right.as_ref() {
            root = right;
        }
        &root.chunk
    }

    fn first_in(mut root: &Arc<Node<E>>) -> &Arc<Chunk<E>> {
        while let Some(left) = root.left.as_ref() {
            root = left;
        }
        &root.chunk
    }

    fn rank(root: &Arc<Node<E>>, label: u128) -> usize {
        if label < root.chunk.label {
            return Self::rank(root.left.as_ref().expect("order chunk exists"), label);
        }
        let left = Self::count(root.left.as_ref());
        if label == root.chunk.label {
            return left;
        }
        left + 1 + Self::rank(root.right.as_ref().expect("order chunk exists"), label)
    }

    fn select(mut root: &Arc<Node<E>>, mut rank: usize) -> &Arc<Chunk<E>> {
        loop {
            let left = Self::count(root.left.as_ref());
            match rank.cmp(&left) {
                std::cmp::Ordering::Less => {
                    root = root.left.as_ref().expect("ranked order chunk");
                }
                std::cmp::Ordering::Equal => return &root.chunk,
                std::cmp::Ordering::Greater => {
                    rank -= left + 1;
                    root = root.right.as_ref().expect("ranked order chunk");
                }
            }
        }
    }

    fn remove(root: &Arc<Node<E>>, label: u128) -> Option<Arc<Node<E>>> {
        if label < root.chunk.label {
            let left = Self::remove(root.left.as_ref()?, label);
            return Some(Self::balance(Self::node(
                left,
                Arc::clone(&root.chunk),
                root.right.clone(),
            )));
        }
        if label > root.chunk.label {
            let right = Self::remove(root.right.as_ref()?, label);
            return Some(Self::balance(Self::node(
                root.left.clone(),
                Arc::clone(&root.chunk),
                right,
            )));
        }
        match (&root.left, &root.right) {
            (None, None) => None,
            (Some(left), None) => Some(Arc::clone(left)),
            (None, Some(right)) => Some(Arc::clone(right)),
            (Some(left), Some(right)) => {
                let successor = Arc::clone(Self::first_in(right));
                let right = Self::remove(right, successor.label);
                Some(Self::balance(Self::node(
                    Some(Arc::clone(left)),
                    successor,
                    right,
                )))
            }
        }
    }

    fn balance(root: Arc<Node<E>>) -> Arc<Node<E>> {
        let balance = i16::from(Self::height(root.left.as_ref()))
            - i16::from(Self::height(root.right.as_ref()));
        if balance < -1 {
            let right = root.right.as_ref().expect("right-heavy order node");
            if Self::height(right.left.as_ref()) > Self::height(right.right.as_ref()) {
                let rotated = Self::rotate_right(right);
                return Self::rotate_left(&Self::node(
                    root.left.clone(),
                    Arc::clone(&root.chunk),
                    Some(rotated),
                ));
            }
            return Self::rotate_left(&root);
        }
        if balance > 1 {
            let left = root.left.as_ref().expect("left-heavy order node");
            if Self::height(left.right.as_ref()) > Self::height(left.left.as_ref()) {
                let rotated = Self::rotate_left(left);
                return Self::rotate_right(&Self::node(
                    Some(rotated),
                    Arc::clone(&root.chunk),
                    root.right.clone(),
                ));
            }
            return Self::rotate_right(&root);
        }
        root
    }

    fn rotate_left(root: &Arc<Node<E>>) -> Arc<Node<E>> {
        let pivot = root.right.as_ref().expect("left rotation pivot");
        let left = Self::node(
            root.left.clone(),
            Arc::clone(&root.chunk),
            pivot.left.clone(),
        );
        Self::node(Some(left), Arc::clone(&pivot.chunk), pivot.right.clone())
    }

    fn rotate_right(root: &Arc<Node<E>>) -> Arc<Node<E>> {
        let pivot = root.left.as_ref().expect("right rotation pivot");
        let right = Self::node(
            pivot.right.clone(),
            Arc::clone(&root.chunk),
            root.right.clone(),
        );
        Self::node(pivot.left.clone(), Arc::clone(&pivot.chunk), Some(right))
    }

    /// Relabel the chunks in the smallest aligned label range around `label` that stays sparse
    /// enough, evenly, answering how many chunks moved and the new label of the one at `label`.
    ///
    /// This is the threshold rule of Bender, Cole, Demaine, Farach-Colton and Zito, "Two Simplified
    /// Algorithms for Maintaining Order in a List" (ESA 2002, §2): of the ranges `[k·2^i,
    /// (k+1)·2^i)` holding `label`, take the smallest whose chunks, counting the one a split is
    /// about to add, number at most `(2/T)^i`, here with `T = 3/2`. Their argument charges a
    /// relabel of a level-`i` range to the insertions that filled it since its last relabel, each
    /// charged `O(1)` times per level, so a chunk split costs `O(log u)` relabelled chunks amortized
    /// — `u = 2^128` labels, at most 128 levels. The whole range admits `(4/3)^128 ≈ 2^53` chunks,
    /// far past any order a field holds. Starting at level 2 keeps every relabelled step at least
    /// `T^2 > 2`, so the split that asked always finds a midpoint afterwards.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a range's chunk count stays far below 2^53, where the f64 comparison is exact"
    )]
    fn spread(&mut self, label: u128, index: &mut impl Index<E>) -> (usize, u128) {
        let root = self.root.as_ref().expect("order has chunks");
        let count = Self::count(Some(root));
        let (first, last, lower, step) = (SPREAD_FROM_LEVEL..=128)
            .find_map(|level| {
                let (lower, size, first, last) = if level == 128 {
                    (0, u128::MAX, 0, count)
                } else {
                    let size = 1u128 << level;
                    let lower = label & !(size - 1);
                    (
                        lower,
                        size,
                        Self::rank_below(root, lower),
                        lower
                            .checked_add(size)
                            .map_or(count, |upper| Self::rank_below(root, upper)),
                    )
                };
                let held = last - first;
                let admitted = (4.0_f64 / 3.0).powi(i32::from(level)).floor();
                ((held + 1) as f64 <= admitted).then(|| {
                    let step = size / u128::try_from(held + 1).expect("range count fits");
                    (first, last, lower, step)
                })
            })
            .expect("the whole label range admits every order a field holds");
        let rank = Self::rank(root, label);
        let old = (first..last)
            .map(|at| Arc::clone(Self::select(root, at)))
            .collect::<Vec<_>>();
        let new = old
            .iter()
            .enumerate()
            .map(|(at, chunk)| {
                Self::chunk(
                    lower + step * u128::try_from(at + 1).expect("spread index fits"),
                    chunk.entries.clone(),
                )
            })
            .collect::<Vec<_>>();
        let relabelled = new[rank - first].label;
        let mut next = self.root.clone();
        for chunk in &old {
            next = Self::remove(next.as_ref().expect("spread root"), chunk.label);
            index.removed(chunk.label);
        }
        for chunk in &new {
            next = Some(match next {
                Some(root) => Self::insert(&root, chunk),
                None => Self::node(None, Arc::clone(chunk), None),
            });
            index.written(chunk);
        }
        self.root = next;
        (new.len(), relabelled)
    }

    /// How many chunks have a label below `label`.
    fn rank_below(mut root: &Arc<Node<E>>, label: u128) -> usize {
        let mut below = 0;
        loop {
            if label <= root.chunk.label {
                match root.left.as_ref() {
                    Some(left) => root = left,
                    None => return below,
                }
            } else {
                below += Self::count(root.left.as_ref()) + 1;
                match root.right.as_ref() {
                    Some(right) => root = right,
                    None => return below,
                }
            }
        }
    }

    fn push_visible_left<'a>(mut root: Option<&'a Node<E>>, pending: &mut Vec<&'a Node<E>>) {
        while let Some(node) = root {
            if node.total == 0 {
                break;
            }
            pending.push(node);
            root = node.left.as_deref();
        }
    }

    fn height(node: Option<&Arc<Node<E>>>) -> u8 {
        node.map_or(0, |node| node.height)
    }

    fn count(node: Option<&Arc<Node<E>>>) -> usize {
        node.map_or(0, |node| node.total_chunks)
    }

    fn total(node: Option<&Arc<Node<E>>>) -> usize {
        node.map_or(0, |node| node.total)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Chunk, Item, Order};

    #[derive(Clone)]
    struct Unit;

    impl Item for Unit {
        fn weight(&self) -> usize {
            1
        }

        fn depth(&self) -> usize {
            0
        }
    }

    /// An entry that is shown or hidden, numbered so a walk can say which it reached.
    #[derive(Clone)]
    struct Shown(usize, bool);

    impl Item for Shown {
        fn weight(&self) -> usize {
            usize::from(self.1)
        }

        fn depth(&self) -> usize {
            0
        }
    }

    /// Law: from any visible rank, `next` yields the next shown entry in order and skips every
    /// hidden chunk and subtree by its weight: the entries examined are bounded by a chunk on
    /// each side, whatever the hidden history between two shown entries.
    #[test]
    fn the_visible_successor_skips_hidden_history_by_weight() {
        for hidden in [1_000, 64_000] {
            let entries: Vec<Shown> = (0..hidden + 4)
                .map(|at| Shown(at, at < 2 || at >= hidden + 2))
                .collect();
            let mut order = Order::<Shown>::default();
            order.replace(&entries, &mut |_: &Chunk<Shown>| {});
            assert_eq!(order.length(), 4);
            for (rank, expected) in [(0, 0), (1, 1), (2, hidden + 2), (3, hidden + 3)] {
                let mut cursor = order.position(rank);
                let entry = order.next(&mut cursor).expect("a shown successor");
                assert_eq!(entry.0, expected, "rank {rank}");
                assert!(entry.1);
            }
            let mut cursor = order.position(1);
            let walked: Vec<usize> =
                std::iter::from_fn(|| order.next(&mut cursor).map(|entry| entry.0)).collect();
            assert_eq!(walked, vec![1, hidden + 2, hidden + 3]);
            assert!(
                cursor.examined <= super::CHUNK_MAX * 2 + 64,
                "{hidden} hidden entries: the walk examined {}",
                cursor.examined
            );
        }
    }

    enum Gap {
        /// Every entry in front of the first.
        Front,
        /// Every entry at the middle rank, so splits land where earlier splits did.
        Middle,
        /// Every entry into the chunk with the narrowest label gap after it, chosen again after
        /// each relabel: the adversary that most wants to exhaust labels.
        Densest,
    }

    /// Chunk splits and chunks relabelled while `entries` arrive at one gap.
    fn relabels(entries: usize, gap: &Gap) -> (usize, usize, usize) {
        let mut order = Order::<Unit>::default();
        let mut ignore = |_: &Chunk<Unit>| {};
        order.seed(Unit, &mut ignore);
        let mut relabelled = 0;
        let mut widest = 0;
        let mut target = order.first().expect("seeded").label;
        for _ in 1..entries {
            let label = match gap {
                Gap::Front => order.first().expect("seeded").label,
                Gap::Middle => {
                    let root = order.root.as_ref().expect("seeded");
                    let count = Order::count(Some(root));
                    Order::select(root, count / 2).label
                }
                Gap::Densest => target,
            };
            let moved = order.edit(label, |held| held.insert(0, Unit), &mut ignore);
            relabelled += moved;
            widest = widest.max(moved);
            if moved > 0 && matches!(gap, Gap::Densest) {
                let chunks = order.chunks();
                target = chunks
                    .windows(2)
                    .min_by_key(|pair| pair[1].label - pair[0].label)
                    .map_or_else(|| Arc::clone(&chunks[0]), |pair| Arc::clone(&pair[0]))
                    .label;
            } else if matches!(gap, Gap::Densest) && order.find(target).is_none() {
                target = order.first().expect("seeded").label;
            }
        }
        (order.chunks().len() - 1, relabelled, widest)
    }

    /// The amortized bound in [`Order::spread`], measured: relabelled chunks per chunk split at
    /// one adversarial gap stay a constant as the order grows, far under `log2(u) = 128`.
    #[expect(
        clippy::cast_precision_loss,
        reason = "measured counts stay far below 2^53"
    )]
    fn relabels_stay_amortized(sizes: &[usize]) {
        for gap in [Gap::Front, Gap::Middle, Gap::Densest] {
            let mut per_split = Vec::new();
            for &size in sizes {
                let (splits, relabelled, widest) = relabels(size, &gap);
                let ratio = relabelled as f64 / splits.max(1) as f64;
                println!(
                    "{}: entries={size} splits={splits} relabelled={relabelled} per split={ratio:.2} widest={widest}",
                    match gap {
                        Gap::Front => "front",
                        Gap::Middle => "middle",
                        Gap::Densest => "densest",
                    }
                );
                assert!(ratio <= 16.0, "relabels per split {ratio:.2} at {size}");
                per_split.push(ratio);
            }
            let largest = *per_split.last().expect("sizes");
            let before = per_split[per_split.len() - 2].max(1.0);
            assert!(
                largest <= before * 2.0,
                "relabels per split grew with the order: {per_split:?}"
            );
        }
    }

    #[test]
    fn one_gap_relabels_stay_amortized_at_25k_and_100k() {
        relabels_stay_amortized(&[25_000, 100_000]);
    }

    #[test]
    #[ignore = "release-only million-entry relabel gate"]
    fn one_gap_relabels_stay_amortized_at_a_million() {
        relabels_stay_amortized(&[100_000, 1_000_000]);
    }
}
