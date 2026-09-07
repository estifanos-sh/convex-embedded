import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { Compactor, type FoldAttempt, type FoldState } from "../../../src/kernel/compaction.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/durability.json", import.meta.url),
    "utf8",
  ),
) as {
  feedFoldCases: {
    name: string;
    initial: FoldState;
    attempts: (FoldAttempt & { expected: Record<string, unknown> })[];
    expectedFinal: Record<string, unknown>;
  }[];
};

describe("folding a feed forward inside a push", () => {
  for (const scenario of corpus.feedFoldCases) {
    it(scenario.name, () => {
      const compactor = new Compactor(scenario.initial);
      for (const [index, attempt] of scenario.attempts.entries()) {
        expect(compactor.attempt(attempt), `attempt ${index}`).toEqual(attempt.expected);
      }
      expect(compactor.final()).toEqual(scenario.expectedFinal);
    });
  }

  it("removes exactly one record and never a settlement", () => {
    const scenario = corpus.feedFoldCases[0]!;
    const compactor = new Compactor(scenario.initial);
    let deleted = 0;
    for (const attempt of scenario.attempts) deleted += compactor.attempt(attempt).documentsDeleted;
    expect(deleted).toBe(1);
    // The settlements the removed entry delivered outlive it: the entry is a delivery record and
    // the settlement is the fact.
    expect(compactor.final().settlementIds).toEqual(scenario.initial.settlementIds);
    expect(scenario.initial.feed.flatMap((entry) => entry.settlementIds)).toEqual(
      scenario.initial.settlementIds,
    );
  });

  it("publishes the base and the deletion together", () => {
    const scenario = corpus.feedFoldCases[0]!;
    const crashing = scenario.attempts.find((each) => each.fault === "beforePublication")!;
    const compactor = new Compactor(scenario.initial);
    const result = compactor.attempt(crashing);
    // A crash before the transaction commits leaves the feed row standing and nothing published.
    expect(result.documentsWritten).toBe(0);
    expect(result.documentsDeleted).toBe(0);
    expect(compactor.final().feedIds).toEqual(scenario.initial.feed.map((entry) => entry.id));
    expect(compactor.final().checkpointIds).toEqual(
      scenario.initial.checkpoints.map((checkpoint) => checkpoint.id),
    );
  });

  it("does no work at all on an exact retry", () => {
    const scenario = corpus.feedFoldCases[0]!;
    const retry = scenario.attempts.find((each) => each.kind === "exactRetry")!;
    const compactor = new Compactor(scenario.initial);
    const result = compactor.attempt(retry);
    // Not even the point read: the base is already published and the row already gone, so
    // confirming that would be a duplicate scan in miniature.
    expect(result.readFeedIds).toEqual([]);
    expect(result).toMatchObject({ documentsWritten: 0, documentsDeleted: 0 });
  });

  it("keeps a base a revision still restores through", () => {
    const scenario = corpus.feedFoldCases[0]!;
    const compactor = new Compactor(scenario.initial);
    for (const attempt of scenario.attempts) compactor.attempt(attempt);
    const final = compactor.final();
    // The retained revision's base survives, and a lagging replica installs the newer one instead
    // of walking a feed with a hole in it — which is what makes removing the row safe.
    for (const retained of scenario.initial.retainedRevisionBaseIds) {
      expect(final.checkpointIds).toContain(retained);
    }
    expect(final.laggingInstallBaseId).not.toBe(scenario.initial.retainedRevisionBaseIds[0]);
  });

  it("skips rather than refuses when the base cannot dominate", () => {
    const scenario = corpus.feedFoldCases[0]!;
    const ordinary = scenario.attempts.find(
      (each) => each.fault === "afterPublicationResponseLost",
    )!;
    for (const broken of [
      // A root the base names that nothing holds: a replica installing it would be pointed at
      // bytes nobody has.
      {
        ...scenario.initial,
        availableRootHashes: scenario.initial.availableRootHashes.slice(0, 4),
      },
      // A settlement the entry delivered that is already gone: removing the record would lose it.
      { ...scenario.initial, settlementIds: [] },
    ]) {
      const result = new Compactor(broken).attempt(ordinary);
      expect(result.documentsDeleted).toBe(0);
      expect(result.removedRecordKinds).toEqual([]);
    }

    // Members ahead of the cut mean the entry is not actually below the base.
    const ahead = { ...ordinary, checkpoint: { ...ordinary.checkpoint, aheadMembers: 1 } };
    expect(new Compactor(scenario.initial).attempt(ahead).documentsDeleted).toBe(0);
  });

  it("refuses to remove an entry the base does not cover", () => {
    // The fixture only ever folds the entry below its cut, so nothing there tries the entry above
    // it. That entry is not dominated: a replica installing the base would still need it, and
    // removing it would leave a gap no base could fill.
    const scenario = corpus.feedFoldCases[0]!;
    const ordinary = scenario.attempts.find(
      (each) => each.fault === "afterPublicationResponseLost",
    )!;
    const newest = scenario.initial.feed.reduce((latest, entry) =>
      BigInt(entry.committedAt) > BigInt(latest.committedAt) ? entry : latest,
    );
    const older = scenario.initial.checkpoints[0]!;
    expect(BigInt(newest.committedAt)).toBeGreaterThan(BigInt(older.throughCommitTs));

    const compactor = new Compactor(scenario.initial);
    const result = compactor.attempt({
      ...ordinary,
      checkpoint: older,
      removeFeedId: newest.id,
    });
    expect(result.documentsDeleted).toBe(0);
    expect(compactor.final().feedIds).toContain(newest.id);
  });
});
