/**
 * Physical reclamation: when a superseded version of a logical node may actually be deleted.
 *
 * A content-addressed node is not a shared refcounted singleton. A physical row is one lineage's
 * version of one logical key over one interval of commit time, and two logical positions may carry
 * byte-identical content while being different rows. That is why reclamation is driven by the
 * logical keys a write already changed, never by a content lookup: deleting "the row with these
 * bytes" would delete somebody else's row that happens to agree (`law:crdt-logical-node-key-derivation`).
 *
 * The rule for one key is small. A replacement may delete its predecessor exactly when no retained
 * cut — a revision, a checkpoint, an active restore origin — falls inside that predecessor's
 * interval. If one does, the predecessor is closed and kept, because something still restores
 * through it.
 */

export type Version = {
  /** Inclusive: the commit at which this version became current. */
  readonly fromCommitTs: string;
  /** Exclusive, or `null` while this version is still current. */
  readonly throughCommitTs: string | null;
};

export type RetentionCut = { readonly cutCommitTs: string; readonly kind: string };

const covers = (version: Version, cut: string): boolean => {
  const at = BigInt(cut);
  if (at < BigInt(version.fromCommitTs)) return false;
  return version.throughCommitTs === null || at < BigInt(version.throughCommitTs);
};

/**
 * Which of a logical key's versions survive, given the cuts something still restores through.
 *
 * The current version always survives — it is the state. A closed version survives only while a cut
 * lies inside it. Nothing here consults content, a reference count, or a global head: a version's
 * fate is decided by its own interval and the cuts, which is what keeps one hot key's history from
 * pinning an unrelated one.
 */
export const retained = (
  versions: readonly Version[],
  cuts: readonly RetentionCut[],
): readonly Version[] =>
  versions.filter(
    (version) =>
      version.throughCommitTs === null || cuts.some((cut) => covers(version, cut.cutCommitTs)),
  );

/**
 * Remove one retention owner and reclaim what it alone was keeping.
 *
 * The remaining cuts are re-evaluated rather than assumed: a version covered by two cuts survives
 * the removal of one, and collapsing a key's history to a single retained interval would delete a
 * version another owner still needs. The reads are counted because the bound matters — this is the
 * work a removal page must do per key, and a scan of the key's whole history would not be bounded.
 */
export const removeCut = (
  versions: readonly Version[],
  cuts: readonly RetentionCut[],
  removing: string,
): {
  readonly versions: readonly Version[];
  readonly deleted: number;
  readonly versionReads: number;
} => {
  const remaining = cuts.filter((cut) => cut.cutCommitTs !== removing);
  const survivors = retained(versions, remaining);
  return {
    versions: survivors,
    deleted: versions.length - survivors.length,
    // Every version of the key is examined against the remaining cuts, and none twice.
    versionReads: versions.length,
  };
};

export type Frame = {
  readonly logicalKeyHex: string;
  readonly nodeRefHex: string;
  nextChild: number;
};

export type TraversalMeters = {
  nodeVersionReads: number;
  currentVersionReads: number;
  checkpointPinReads: number;
  rootPinReads: number;
  cursorReads: number;
  documentsRead: number;
  documentsWritten: number;
  deletes: number;
  reopens: number;
  maximumFrames: number;
};

/**
 * One bounded page of a removal traversal.
 *
 * The order is postorder: a parent is visited only after every one of its decoded children has
 * been. A preorder walk would delete a parent while its children were still reachable only through
 * it, and a crash mid-page would strand them — unreferenced, undeletable, and invisible to the next
 * traversal because the path to them is gone.
 *
 * The cursor is a stack of frames rather than a position, and each frame carries the logical key
 * alongside the node reference. On reopen the child keys are re-derived from the parent's decoded
 * bytes rather than looked up by reference, because a reference is not unique: another lineage may
 * hold a byte-identical node, and following it would walk out of this removal's own subtree.
 */
export const traversalPage = (
  stack: readonly Frame[],
  limit: number,
  decode: (frame: Frame) => readonly Frame[],
  meters: TraversalMeters,
): {
  readonly stack: readonly Frame[];
  /** The logical keys this page deleted, in the order it deleted them. */
  readonly deleted: readonly string[];
  readonly done: boolean;
} => {
  const working = stack.map((frame) => ({ ...frame }));
  const deleted: string[] = [];
  meters.cursorReads += 1;
  meters.documentsRead += 1;

  while (deleted.length < limit && working.length > 0) {
    const top = working[working.length - 1]!;
    const children = decode(top);
    if (top.nextChild < children.length) {
      const child = children[top.nextChild]!;
      top.nextChild += 1;
      working.push({ ...child });
      meters.maximumFrames = Math.max(meters.maximumFrames, working.length);
      continue;
    }
    // Every decoded child has been visited, so this node is now unreachable and may go.
    meters.nodeVersionReads += 1;
    meters.currentVersionReads += 1;
    meters.rootPinReads += 1;
    meters.documentsRead += 3;
    deleted.push(working.pop()!.logicalKeyHex);
    meters.deletes += 1;
  }

  meters.documentsWritten += 1;
  return { stack: working, deleted, done: working.length === 0 };
};

export const emptyMeters = (): TraversalMeters => ({
  nodeVersionReads: 0,
  currentVersionReads: 0,
  checkpointPinReads: 0,
  rootPinReads: 0,
  cursorReads: 0,
  documentsRead: 0,
  documentsWritten: 0,
  deletes: 0,
  reopens: 0,
  maximumFrames: 0,
});
