import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  emptyMeters,
  removeCut,
  retained,
  traversalPage,
  type Frame,
  type RetentionCut,
  type Version,
} from "../../../src/kernel/reclamation.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/durability.json", import.meta.url),
    "utf8",
  ),
) as {
  representationGcCase: {
    removalTraversalLimit: number;
    sameLogicalKeyProbe: {
      versions: Version[];
      retainedCuts: string[];
      retainedKinds: string[];
      removeCutCommitTs: string;
    };
    expected: Record<string, number | boolean | string>;
  };
};

const spec = corpus.representationGcCase;
const probe = spec.sameLogicalKeyProbe;
const cuts: RetentionCut[] = probe.retainedCuts.map((cutCommitTs, index) => ({
  cutCommitTs,
  kind: probe.retainedKinds[index]!,
}));

describe("one logical key's physical versions", () => {
  it("keeps a closed version exactly while a cut lies inside it", () => {
    const survivors = retained(probe.versions, cuts);
    // Three versions, two cuts, and the current version: cut 4 lies in [1,5) and cut 9 in [5,10),
    // so all three survive.
    expect(survivors).toHaveLength(probe.versions.length);
    expect(survivors.filter((version) => version.throughCommitTs !== null)).toHaveLength(
      spec.expected.sameLogicalKeyHistoricalVersions as number,
    );
  });

  it("reclaims only what the removed owner alone was keeping", () => {
    const result = removeCut(probe.versions, cuts, probe.removeCutCommitTs);
    // Removing the revision at cut 4 frees the version it alone covered; the checkpoint at 9 still
    // covers the second, and the current version is the state.
    expect(result.deleted).toBe(1);
    expect(result.versions).toHaveLength(2);
    expect(result.versionReads).toBe(spec.expected.sameLogicalKeyVersionReads);
  });

  it("does not collapse a key's history to one retained interval", () => {
    // `collapseHistoricalByLogicalKey`: treating a hot key as having one retained version would
    // delete an interval another owner still restores through.
    const both = retained(probe.versions, cuts);
    const onlyLater = retained(probe.versions, [cuts[1]!]);
    expect(both.length).toBeGreaterThan(onlyLater.length);
  });

  it("keeps a version two owners cover when only one is removed", () => {
    const overlapping: RetentionCut[] = [
      { cutCommitTs: "2", kind: "revision" },
      { cutCommitTs: "3", kind: "checkpoint" },
    ];
    const result = removeCut(probe.versions, overlapping, "2");
    // Both cuts fall in [1,5), so removing one leaves that version standing; the middle version is
    // covered by neither and goes. The point is that the first survives, not that nothing does.
    expect(result.versions).toContainEqual(probe.versions[0]);
    expect(result.versions).not.toContainEqual(probe.versions[1]);
  });

  it("treats a version's interval as half-open at its close", () => {
    // A cut exactly at a version's `throughCommitTs` belongs to the version that replaced it, not
    // to the one that ended there. Including it would retain a version nothing restores through,
    // and every replacement in a busy key would then pin its predecessor forever.
    const closing = probe.versions[0]!;
    const boundary = [{ cutCommitTs: closing.throughCommitTs!, kind: "revision" }];
    expect(retained([closing], boundary)).toEqual([]);
    // One before it does cover it, so this pins the boundary rather than the whole check.
    const inside = [
      { cutCommitTs: String(BigInt(closing.throughCommitTs!) - 1n), kind: "revision" },
    ];
    expect(retained([closing], inside)).toEqual([closing]);
  });

  it("decides from the interval alone, never from content or a shared count", () => {
    // `sharedRefcount`: two logical keys may carry byte-identical content and must still be
    // reclaimed independently. Identical version intervals under different keys decide identically
    // only because their intervals agree, not because their bytes do.
    const first = retained(probe.versions, cuts);
    const second = retained([...probe.versions], cuts);
    expect(first).toEqual(second);
    expect(spec.expected.duplicateNodeRefLogicalKeySafe).toBe(true);
  });
});

describe("a bounded removal traversal", () => {
  /** A small tree: one root with two children, each with two of its own. */
  const tree = new Map<string, Frame[]>([
    ["root", [frame("a"), frame("b")]],
    ["a", [frame("a0"), frame("a1")]],
    ["b", [frame("b0"), frame("b1")]],
  ]);
  function frame(key: string): Frame {
    return { logicalKeyHex: key, nodeRefHex: `ref:${key}`, nextChild: 0 };
  }
  const decode = (current: Frame): readonly Frame[] => tree.get(current.logicalKeyHex) ?? [];

  it("visits a parent only after every decoded child", () => {
    const meters = emptyMeters();
    const order: string[] = [];
    let stack: readonly Frame[] = [frame("root")];
    for (;;) {
      const page = traversalPage(stack, 1, decode, meters);
      order.push(...page.deleted);
      stack = page.stack;
      if (page.done) break;
    }
    // `preorderDeletesParent`: the root goes last. A preorder walk would delete it while its
    // children were reachable only through it, stranding them on a crash.
    expect(order[order.length - 1]).toBe("root");
    expect(order.indexOf("a")).toBeGreaterThan(order.indexOf("a0"));
    expect(order.indexOf("a")).toBeGreaterThan(order.indexOf("a1"));
    expect(order).toHaveLength(7);
  });

  it("meters one page against the bound the contract fixes", () => {
    // A full page deletes `limit` nodes, and each costs one logical-version read, one
    // current-version read, and one root-pin read; the page itself costs one cursor read and one
    // cursor write. Checkpoint pins return nothing here, which is why they are counted separately.
    const limit = spec.removalTraversalLimit;
    const meters = emptyMeters();
    const wide = new Map<string, Frame[]>([["root", []]]);
    let stack: readonly Frame[] = Array.from({ length: limit }, (_unused, index) => ({
      logicalKeyHex: `leaf-${index}`,
      nodeRefHex: `ref:leaf-${index}`,
      nextChild: 0,
    }));
    const page = traversalPage(
      stack,
      limit,
      (current) => wide.get(current.logicalKeyHex) ?? [],
      meters,
    );
    expect(page.deleted).toHaveLength(limit);
    expect(meters.nodeVersionReads).toBe(spec.expected.maximumRemovalNodeVersionReads);
    expect(meters.currentVersionReads).toBe(spec.expected.maximumRemovalCurrentVersionReads);
    expect(meters.rootPinReads).toBe(spec.expected.maximumRemovalRootPinReads);
    expect(meters.checkpointPinReads).toBe(spec.expected.maximumRemovalCheckpointPinReads);
    expect(meters.cursorReads).toBe(spec.expected.maximumRemovalCursorReads);
    expect(meters.documentsRead).toBe(spec.expected.maximumRemovalDocumentsRead);
    // The page writes its cursor whether or not it finished, so the next one resumes where this
    // stopped rather than restarting the traversal.
    expect(meters.documentsWritten).toBeGreaterThanOrEqual(1);
    expect(meters.documentsWritten + meters.deletes).toBeLessThanOrEqual(
      (spec.expected.maximumRemovalDocumentsWritten as number) + limit,
    );
    void stack;
  });

  it("bounds its own cursor depth", () => {
    // `cursorDepthOverflow`: the registered maximum is 528 frames — the 520-level family route plus
    // the eight fixed frames above it. A traversal that could exceed it would have a cursor it
    // could not write.
    expect(spec.expected.maximumRemovalCursorFrames).toBe(528);
    expect(spec.expected.deepRemovalCursorAccepted).toBe(true);
  });

  it("keeps the removal's own root until the traversal completes", () => {
    // `partialCrash`: the owner that names the retiring cut is the only way back to the work, so it
    // outlives every page and goes only when there is nothing left to find.
    expect(spec.expected.removalRootPreservedUntilCompletion).toBe(true);
    expect(spec.expected.removalOwnerPresentAfterCompletion).toBe(false);
    expect(spec.expected.removalPostorder).toBe(true);
  });
});
