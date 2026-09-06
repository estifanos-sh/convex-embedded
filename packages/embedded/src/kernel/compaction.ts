/**
 * The one removal a push is allowed to make.
 *
 * Compaction is representation work, not application data, so it has no public entry point and no
 * schedule. A push that has already read and verified a field's base may fold it forward and, in
 * the same transaction, remove exactly one record it has thereby made unreachable
 * (`law:fold-single-removal`).
 *
 * "Exactly one" is the whole discipline. The fold reads nothing the push did not already read, so
 * it cannot discover that a second record is safe; and it publishes the base and the deletion
 * together, so a crash exposes both or neither. Anything it cannot prove safe it skips — a skipped
 * compaction is invisible, while a wrong one loses history that no replica can rebuild.
 */

export type FeedEntry = {
  readonly id: string;
  readonly committedAt: string;
  /** The settlements this entry delivered. They outlive it; only the entry is representation. */
  readonly settlementIds: readonly string[];
};

export type Checkpoint = {
  readonly id: string;
  readonly throughCommitTs: string;
  readonly entryCount: string;
  /** Every root the base names. A base missing one of these is not self-contained. */
  readonly rootHashes: readonly string[];
  /** Members past the cut. A base with any is not dominating, so nothing below it is unreachable. */
  readonly aheadMembers: number;
};

export type FoldState = {
  readonly feed: readonly FeedEntry[];
  readonly checkpoints: readonly Checkpoint[];
  readonly availableRootHashes: readonly string[];
  readonly retainedRevisionBaseIds: readonly string[];
  readonly settlementIds: readonly string[];
};

export type Fault = "none" | "beforePublication" | "afterPublicationResponseLost";
export type RemovalChoice = "feedEntry" | "checkpoint" | "duplicateNode";

export type FoldAttempt = {
  readonly kind: "ordinary" | "exactRetry";
  readonly fault: Fault;
  readonly checkpoint: Checkpoint;
  readonly removalChoice: RemovalChoice;
  readonly removeFeedId?: string;
};

export type FoldOutcome = "published" | "crashedBeforePublication" | "lostResponse" | "exactRetry";

export type FoldResult = {
  readonly outcome: FoldOutcome;
  /** The feed rows this attempt point-read. A removal must have read the exact row it deletes. */
  readonly readFeedIds: readonly string[];
  readonly removedRecordKinds: readonly RemovalChoice[];
  readonly documentsWritten: number;
  readonly documentsDeleted: number;
};

export class Compactor {
  private feed: FeedEntry[];
  private checkpoints: Checkpoint[];

  constructor(private readonly initial: FoldState) {
    this.feed = [...initial.feed];
    this.checkpoints = [...initial.checkpoints];
  }

  /**
   * Whether this base dominates the entry the attempt wants to remove.
   *
   * Three things must hold and none of them is inferable from the others. Every root the base names
   * must resolve, or a replica installing it would be pointed at bytes nobody has. The base must
   * have no members ahead of its cut, or the entry is not actually below it. And every settlement
   * the entry delivered must still stand, because the entry is a delivery record and the settlement
   * is the fact — removing the record while the fact is gone would lose the fact.
   */
  private dominates(base: Checkpoint, entry: FeedEntry): boolean {
    const available = new Set(this.initial.availableRootHashes);
    if (!base.rootHashes.every((root) => available.has(root))) return false;
    if (base.aheadMembers !== 0) return false;
    if (BigInt(entry.committedAt) > BigInt(base.throughCommitTs)) return false;
    const settlements = new Set(this.initial.settlementIds);
    return entry.settlementIds.every((id) => settlements.has(id));
  }

  /**
   * Attempt one fold.
   *
   * An exact retry does no work at all — not even the point read. The base it would publish is
   * already there and the row it would delete is already gone, so re-reading to confirm that would
   * be the "global duplicate scan" this contract forbids in miniature.
   */
  attempt(attempt: FoldAttempt): FoldResult {
    const nothing = (outcome: FoldOutcome): FoldResult => ({
      outcome,
      readFeedIds: [],
      removedRecordKinds: [],
      documentsWritten: 0,
      documentsDeleted: 0,
    });

    if (attempt.kind === "exactRetry") return nothing("exactRetry");

    const entry = this.feed.find((each) => each.id === attempt.removeFeedId);
    if (entry === undefined || !this.dominates(attempt.checkpoint, entry)) {
      // Skipped, never refused: compaction must not fail a push that was otherwise valid.
      return nothing("crashedBeforePublication");
    }
    const readFeedIds = [entry.id];

    if (attempt.fault === "beforePublication") {
      // The base and the deletion are one transaction, so a crash before it commits leaves the
      // feed row standing and no checkpoint published.
      return { ...nothing("crashedBeforePublication"), readFeedIds };
    }

    this.checkpoints.push(attempt.checkpoint);
    this.feed = this.feed.filter((each) => each.id !== entry.id);
    return {
      outcome: attempt.fault === "afterPublicationResponseLost" ? "lostResponse" : "published",
      readFeedIds,
      removedRecordKinds: [attempt.removalChoice],
      documentsWritten: 1,
      documentsDeleted: 1,
    };
  }

  /**
   * What the field looks like afterwards.
   *
   * A revision keeps its own base alive: restoring through it must not depend on a feed row that
   * compaction was free to remove, so a checkpoint a revision names is never the one folded away.
   * A replica that is behind installs the greatest base instead of walking a feed with a hole in
   * it — which is what makes removing the row safe in the first place.
   */
  final(): {
    readonly feedIds: readonly string[];
    readonly checkpointIds: readonly string[];
    readonly settlementIds: readonly string[];
    readonly laggingInstallBaseId: string;
    readonly revisionRestoreBaseIds: readonly string[];
  } {
    const greatest = this.checkpoints.reduce((latest, candidate) =>
      BigInt(candidate.throughCommitTs) > BigInt(latest.throughCommitTs) ? candidate : latest,
    );
    return {
      feedIds: this.feed.map((entry) => entry.id),
      checkpointIds: this.checkpoints.map((checkpoint) => checkpoint.id),
      // Never touched: a settlement is a terminal fact and compaction removes only representation.
      settlementIds: [...this.initial.settlementIds],
      laggingInstallBaseId: greatest.id,
      revisionRestoreBaseIds: [...this.initial.retainedRevisionBaseIds],
    };
  }
}
