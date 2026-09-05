import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  deriveFeedEntryVector,
  deriveGenesisPrefix,
  deriveLayoutTraceEncoding,
  deriveNodeRef,
  deriveNodeTraceEncoding,
  deriveStoreTraceEncoding,
  encodeNodeRef,
  executeLayoutMeasurements,
  executeNodeCase,
  executeStoreCase,
  executeSchemaRestoreSurvival,
  deriveNativeSchema,
  DURABLE_SETTLEMENT_DISPOSITIONS,
  DURABLE_SETTLEMENT_TAG,
  LAYOUT_MUTANTS,
  LAYOUT_ROW_KINDS,
  NativeFeedSubject,
  deriveFeedTraceEncoding,
  NODE_FAMILIES,
  parseNativeComponentFixture,
  parseNativeSchema,
} from "./support/native-component.js";
import {
  executeOccCases,
  deriveReceiptClaimResults,
  executeReceiptCase,
  parseCommitTsWitness,
  parseOccCases,
  parseReceiptProof,
} from "./support/native-receipt-proof.js";
import {
  executePageBoundaryMatrix,
  executePageCodec,
  executeSelectorProbe,
  parsePageCodec,
} from "./support/native-page-codec.js";
import {
  deriveOrderVector,
  deriveOrderCodec,
  deriveOrderProofs,
  executeOrderCase,
  ORDER_MUTANTS,
  parseOrderTopology,
  executeTreeCycleProbe,
  executeTreeResolutionProbe,
  executeOwnerGateProbe,
  executeOrderRestoreProbe,
  executeOrderSplitProbe,
  executeOrderCapProbe,
  executeOrderMeasureOverflowProbe,
  executeOrderDirectorySplitProbe,
  executeTreeMoveProbe,
  executeOrderCodecMutant,
  deriveOrderIdentitySetDigest,
  foldHostedOrderPrefix,
  traceHash as orderTraceHash,
} from "./support/native-order-topology.js";

const fixtureUrl = new URL(
  "../../../protocol/crdt/v1/hosted/native-component.json",
  import.meta.url,
);
const rawFixture = JSON.parse(readFileSync(fixtureUrl, "utf8")) as unknown;
const fixture = parseNativeComponentFixture(rawFixture);
const sharedLimits = JSON.parse(
  readFileSync(new URL("../../../protocol/crdt/v1/limits.json", import.meta.url), "utf8"),
) as {
  limits: {
    orderMeasureComponent: { maximum: string };
    dynamicContainerOwnerDepth: { maximum: number };
  };
};

const capsuleRootHash = (bytesHex: string): string => {
  const value = Buffer.from(bytesHex, "hex");
  const codec = Buffer.alloc(2);
  codec.writeUInt16BE(1);
  const length = Buffer.alloc(4);
  length.writeUInt32BE(value.length);
  return createHash("sha256")
    .update(Buffer.from("convex-crdt/node-content/v1\0"))
    .update(Buffer.from([5]))
    .update(codec)
    .update(length)
    .update(value)
    .digest("hex");
};

const feedSubject = (name: string): NativeFeedSubject => {
  const testCase = fixture.feedCases.find((candidate) => candidate.name === name);
  if (!testCase) throw new Error(`missing feed case ${name}`);
  const subject = new NativeFeedSubject(testCase, fixture.limits.receiptEntries);
  subject.run();
  return subject;
};

describe("component-native hosted reference contract", () => {
  it("strictly decodes the test-only reference fixture", () => {
    expect(fixture).toMatchObject({
      format: "convex-crdt-native-component/v1",
      status: "reference-contract",
      proof: "test-only-not-real-convex",
    });
    const unknown = structuredClone(rawFixture) as Record<string, unknown>;
    unknown.metrics = { callerSupplied: true };
    expect(() => parseNativeComponentFixture(unknown)).toThrow(/fixture\.metrics is not allowed/);

    const cursor = structuredClone(rawFixture) as {
      feedCases: { operations: Record<string, unknown>[] }[];
    };
    cursor.feedCases[0]!.operations[0]!.cursor = "native-cursor";
    expect(() => parseNativeComponentFixture(cursor)).toThrow(/cursor is not allowed/);
  });

  it("closes the component table validators indexes and restore-owned base", () => {
    const schema = parseNativeSchema(fixture.schema);
    expect(deriveNativeSchema(schema)).toEqual(schema.expected);
    expect(executeSchemaRestoreSurvival(schema)).toEqual(schema.restoreSurvivalCase.expected);
    for (const mutant of schema.restoreSurvivalCase.mutants)
      expect(() => executeSchemaRestoreSurvival(schema, mutant.name)).toThrow(mutant.expected);
    for (const mutant of schema.mutants)
      expect(() => deriveNativeSchema(schema, mutant.name)).toThrow(mutant.expected);
    const callerMetrics = structuredClone(fixture.schema) as Record<string, unknown>;
    callerMetrics.metrics = {};
    expect(() => parseNativeSchema(callerMetrics)).toThrow("native schema fixture fields");
  });

  it("folds literal sparse clocks from verified capsule bytes across receipt crash boundaries", () => {
    const proof = parseReceiptProof(fixture.receiptProof);
    expect(proof.limits).toEqual({
      feedEntriesPerReceipt: 8,
      feedMembersPerReceipt: 256,
      appliedActorsPerReceipt: 64,
      decodedCapsuleBytesPerReceipt: 1_048_576,
      clockPatriciaNodesPerReceipt: 136,
      clockSemanticHashWorkPerReceipt: 8_256,
    });
    for (const testCase of proof.cases) {
      const derivedClaims = deriveReceiptClaimResults(testCase);
      for (const [name, result] of Object.entries(derivedClaims))
        expect(testCase.claims[name]!.result).toEqual(result);
      const actual = executeReceiptCase(testCase, proof.limits);
      expect(actual.attempts.map(({ outcome }) => outcome)).toEqual(
        testCase.attempts.map(({ expectedOutcome }) => expectedOutcome),
      );
      expect(actual.final).toEqual(testCase.expectedFinal);
      expect(actual.attempts[0]).toMatchObject({
        outcome: "crashedBeforePublication",
        documentsWritten: 0,
        recordsDecoded: 2,
      });
      expect(actual.attempts[1]).toMatchObject({
        outcome: "lostResponse",
        documentsWritten: 8,
        immutableClockNodesRead: 0,
        immutableClockNodesWritten: 1,
      });
      expect(actual.attempts[2]).toMatchObject({ outcome: "duplicate", documentsWritten: 0 });
      expect(actual.attempts[3]).toMatchObject({
        outcome: "claimMismatch",
        documentsWritten: 0,
      });
      expect(actual.attempts[4]).toMatchObject({
        outcome: "advanced",
        documentsWritten: 3,
        immutableClockNodesRead: 1,
        immutableClockNodesWritten: 2,
      });
      expect(actual.attempts[5]).toMatchObject({ outcome: "duplicate", documentsWritten: 0 });

      const changed = structuredClone(testCase);
      changed.feed[0]!.members[0]!.settlement.factPayloadHex =
        "00" + changed.feed[0]!.members[0]!.settlement.factPayloadHex.slice(2);
      expect(() => executeReceiptCase(changed, proof.limits)).toThrow(
        /settlement fact payload mismatch/,
      );
      const truncated = structuredClone(testCase);
      const capsule = truncated.feed[0]!.members[0]!.capsule;
      capsule.bytesHex = capsule.bytesHex.slice(0, -2);
      capsule.canonicalLength -= 1;
      capsule.rootHash = capsuleRootHash(capsule.bytesHex);
      expect(() => executeReceiptCase(truncated, proof.limits)).toThrow(/truncated capsule record/);
      expect(() => executeReceiptCase(testCase, proof.limits, "syntheticClockWriteLabels")).toThrow(
        "clock writes must be content-addressed canonical nodes",
      );
      expect(() =>
        executeReceiptCase(testCase, proof.limits, "semanticHashWorkAsPhysicalWrites"),
      ).toThrow("clock writes must be content-addressed canonical nodes");
      expect(() => executeReceiptCase(testCase, proof.limits, "corruptClockPath")).toThrow(
        /clock node missing|clock Patricia|content-addressed canonical nodes/,
      );
      const fullRebuild = executeReceiptCase(testCase, proof.limits, "fullClockRebuild");
      expect(fullRebuild.attempts[4]!.immutableClockNodesWritten).toBeGreaterThan(
        actual.attempts[4]!.immutableClockNodesWritten,
      );
    }
  });

  it("rejects every CommitTs position above positive i64", () => {
    const overflow = "9223372036854775808";
    for (const mutate of [
      (value: any) => (value.cases[0].initial.throughCommitTs = overflow),
      (value: any) => (value.cases[0].feed[0].committedAt = overflow),
      (value: any) => (value.cases[0].claims.first.upperCommitTs = overflow),
    ]) {
      const changed = structuredClone(fixture.receiptProof);
      mutate(changed);
      expect(() => parseReceiptProof(changed)).toThrow(/positive i64/);
    }
  });

  it("derives the hosted OCC matrix and coalesced feed writes from semantic calls", () => {
    const cases = parseOccCases(fixture.occCases);
    const actual = executeOccCases(cases);
    expect(actual.comparisons).toEqual(
      cases.comparisons.map(({ expectedConflicts }) => expectedConflicts),
    );
    const multi = actual.transactions.find(({ id }) => id === "multi-field");
    expect(multi?.feedWrites).toEqual(cases.expectedMultiFieldFeedWrites);
    expect(multi).toMatchObject({
      immutableClockNodesRead: 1,
      immutableClockNodesWritten: 3,
      documentsWritten: 21,
    });
    expect(multi?.immutableClockNodeWriteKeys.every((key) => /^[0-9a-f]{64}$/.test(key))).toBe(
      true,
    );
    expect(actual.transactions.find(({ id }) => id === "independent-left")).toMatchObject({
      immutableClockNodesRead: 0,
      immutableClockNodesWritten: 1,
      documentsWritten: 8,
    });
    expect(() => executeOccCases(cases, "syntheticClockWriteFormula")).toThrow(
      "OCC clock writes must be content-addressed canonical nodes",
    );
  });

  it("keeps the CommitTs witness explicitly pending until a real deployment runs it", () => {
    const witness = parseCommitTsWitness(fixture.commitTsWitness);
    expect(witness).toMatchObject({
      status: "requires-real-deployment",
      convexVersion: "1.45.0",
      waves: [384, 384],
      namespaces: ["component", "root"],
    });
    expect(witness.assertions).toContain("wave-two-exactly-equals-gt-wave-one-cut");
    expect(witness.forbiddenClocks).toEqual(["_creationTime", "response-arrival", "wall-clock"]);
  });

  it("derives canonical immutable pages and their paired directory", () => {
    const config = parsePageCodec(fixture.pageCodec);
    const actual = executePageCodec(config);
    expect(actual).toEqual(config.expected);
    expect(actual.selector).toEqual({
      semanticKeyHex: "7469746c65",
      payloadHex: "76697369626c65",
      recordsDecoded: 1,
    });
    expect(executeSelectorProbe(config)).toEqual({
      projectionLeaves: 1,
      directoryNodes: 1,
      pathNodesRead: 1,
      recordsDecoded: 1,
    });
    expect(actual.history.reduce((sum, { recordCount }) => sum + recordCount, 0)).toBe(4);
    expect(actual.projection.reduce((sum, { recordCount }) => sum + recordCount, 0)).toBe(3);
    expect(executePageBoundaryMatrix(config)).toEqual([
      {
        targetBytes: 16_384,
        exactBytes: 16_384,
        oneOverBytes: 16_385,
        exactAccepted: true,
        oneOverAccepted: true,
      },
      {
        targetBytes: 32_768,
        exactBytes: 32_768,
        oneOverBytes: 32_769,
        exactAccepted: true,
        oneOverAccepted: false,
      },
      {
        targetBytes: 65_536,
        exactBytes: 65_536,
        oneOverBytes: 65_537,
        exactAccepted: false,
        oneOverAccepted: false,
      },
      {
        targetBytes: 131_072,
        exactBytes: 131_072,
        oneOverBytes: 131_073,
        exactAccepted: false,
        oneOverAccepted: false,
      },
    ]);
    for (const mutant of config.mutants) {
      let mutated: unknown;
      try {
        mutated = executePageCodec(config, mutant);
      } catch (error) {
        expect(error, `${mutant} must be refused with a real error`).toBeInstanceOf(Error);
        continue;
      }
      expect(mutated, `${mutant} reproduced canonical output and is unkilled`).not.toEqual(actual);
    }
  });

  it("derives stable order index/page identities and all five cached measures", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    for (const vector of topology.vectors)
      expect(deriveOrderVector(vector)).toEqual(vector.expected);
    expect(topology.vectors[0]!.expected.measureHex).toHaveLength(80);
    expect(topology.vectors[0]!.expected.indexKeyHex).not.toBe(
      topology.vectors[1]!.expected.indexKeyHex,
    );
    expect(
      executeOrderMeasureOverflowProbe(
        topology.measureBounds.overflow.left,
        topology.measureBounds.overflow.right,
      ),
    ).toEqual(topology.measureBounds.overflow.expected);
    expect(topology.limits.orderMeasureComponentMaximum).toBe(
      sharedLimits.limits.orderMeasureComponent.maximum,
    );
    expect(topology.limits.dynamicContainerOwnerDepth).toBe(
      sharedLimits.limits.dynamicContainerOwnerDepth.maximum,
    );
  });

  it("encodes fixed causal identities in every order page and metadata row", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    expect(deriveOrderCodec(topology.codec)).toEqual(topology.codec.expected);
    for (const mutant of topology.codec.mutants)
      expect(() => executeOrderCodecMutant(topology.codec, mutant.name)).toThrow(mutant.expected);
  });

  it("executes every manifest-hashed order boundary and transition proof", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    expect(deriveOrderProofs(topology)).toEqual(topology.proofs);
  });

  it("bounds sequence/text rank and viewport reads without source bytes or retry writes", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    const sequence = executeOrderCase(topology.cases[0]!, topology);
    const text = executeOrderCase(topology.cases[1]!, topology);
    expect(sequence).toMatchObject({
      kind: "sequence",
      sourceReads: 0,
      exactRetryWrites: 0,
      descendantWrites: 0,
      partialPublication: false,
    });
    expect(sequence.height).toBeLessThanOrEqual(topology.limits.maximumHeight);
    for (const trace of [sequence, text]) {
      expect(trace.pagesRead).toBe(
        trace.readPhases.insert +
          trace.readPhases.retry +
          trace.readPhases.visibility +
          trace.readPhases.reopenViewport,
      );
      const metadataPath = trace.metadataHeight + 1; // root wrapper plus one page per level
      expect(trace.readPhases.insert).toBeLessThanOrEqual(8 * metadataPath + 2 * trace.height);
      expect(trace.readPhases.retry).toBeLessThanOrEqual(4 * metadataPath + trace.height);
      // Locator + version + parent + version-COW paths, the old/new rope
      // edges, and the two pinned root/index wrapper checks.
      expect(trace.readPhases.visibility).toBeLessThanOrEqual(
        4 * metadataPath + 2 * trace.height + 2,
      );
      expect(trace.readPhases.reopenViewport).toBeLessThanOrEqual(
        2 * metadataPath + 2 * trace.height + topology.limits.viewportItems,
      );
    }
    expect(sequence.viewportIds).toHaveLength(64);
    expect(text.measure).toEqual({
      historicalAnchors: "131076",
      visibleItems: "98304",
      unicodeScalars: "98304",
      utf8Bytes: "229376",
      utf16Units: "131072",
    });
  }, 30_000);

  it("splits packed text by Unicode scalar and reopens from canonical roots", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    expect(topology.proofs.packedText.expected).toMatchObject({
      sourceRootStillDistinct: true,
      sliceStarts: [0, 2, 4, 0, 5],
      sliceVisibility: [true, false, true, true, true],
      visible: expect.arrayContaining([
        expect.stringContaining(":0"),
        expect.stringContaining(":1"),
        expect.stringContaining(":4"),
        expect.stringContaining(":5"),
      ]),
      locatorQueries: {
        start: true,
        insideHidden: true,
        endOutside: false,
        differentOperation: false,
        reopenedInteriorAnchor: true,
      },
      sourceFreeReopen: true,
    });
  });

  it("uses an explicit root boundary and causal priority after source-free reopen", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    expect(topology.proofs.rootAnchor.expected.viewport).toHaveLength(2);
    expect(topology.proofs.rootAnchor.expected.firstInsertAtRootWithoutLocator).toBe(true);
    expect(topology.proofs.rootAnchor.feedCountPriorityMutant.viewport).toEqual(
      [...topology.proofs.rootAnchor.expected.viewport].reverse(),
    );
  });

  it("keeps tree order parent-scoped and suppresses a winner cycle without ancestor rewrites", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    const tree = executeOrderCase(topology.cases[2]!, topology);
    expect(tree).toMatchObject({
      kind: "treeChildren",
      cycleSuppressed: ["c"],
      viewportIds: ["c", "d"],
      descendantWrites: 0,
      sourceReads: 0,
      partialPublication: false,
    });
    expect(tree.nodesWritten).toBeLessThanOrEqual(12);
  });

  it("moves one tree node between parent-scoped indexes without rewriting descendants", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    const proof = topology.proofs.treeMove;
    expect(executeTreeMoveProbe(proof.stateScopeHex, topology.limits)).toEqual(proof.expected);
    expect(proof.expected).toMatchObject({
      oldParentViewport: [],
      updatedOrderRoots: 2,
      descendantOrderRootPreserved: true,
      descendantWrites: 0,
      sourceFreeReopen: true,
    });
    expect(proof.expected.newParentViewport).toHaveLength(1);
  });

  it("accepts exactly 4096 tree-cycle steps and rejects 4097 before any write", () => {
    expect(executeTreeCycleProbe(4096, 4096)).toEqual({
      outcome: "accepted",
      suppressed: ["g4095"],
      writes: 0,
    });
    expect(executeTreeCycleProbe(4097, 4096)).toEqual({
      outcome: "limitExceeded",
      suppressed: [],
      writes: 0,
    });
  });

  it("suppresses disjoint cycles and selects fallback placements after hiding or retraction", () => {
    const disjoint = executeTreeResolutionProbe(
      [
        { id: "a", placementId: "a9", parent: "b", priority: 9, visible: true },
        { id: "b", placementId: "b8", parent: "a", priority: 8, visible: true },
        { id: "c", placementId: "c7", parent: "d", priority: 7, visible: true },
        { id: "d", placementId: "d6", parent: "c", priority: 6, visible: true },
      ],
      4096,
    );
    expect(disjoint.suppressed).toEqual(["b8", "d6"]);
    const byteOrdered = executeTreeResolutionProbe(
      [
        { id: "a", placementId: "\ue000", parent: "b", priority: 1, visible: true },
        { id: "b", placementId: "b", parent: "a", priority: 2, visible: true },
        { id: "c", placementId: "\u{10000}", parent: "d", priority: 1, visible: true },
        { id: "d", placementId: "d", parent: "c", priority: 2, visible: true },
      ],
      4096,
    );
    // UTF-8 byte order puts U+E000 before U+10000. JavaScript's default
    // UTF-16 sort does the opposite and must not define canonical bytes.
    expect(byteOrdered.suppressed).toEqual(["\ue000", "\u{10000}"]);
    const fallback = executeTreeResolutionProbe(
      [
        { id: "a", placementId: "a7-cycle", parent: "c", priority: 7, visible: true },
        { id: "a", placementId: "a6-root", parent: null, priority: 6, visible: true },
        { id: "b", placementId: "b9", parent: "a", priority: 9, visible: true },
        { id: "c", placementId: "c8", parent: "b", priority: 8, visible: true },
        { id: "e", placementId: "e10-hidden", parent: "a", priority: 10, visible: false },
        { id: "e", placementId: "e5-root", parent: null, priority: 5, visible: true },
        {
          id: "f",
          placementId: "f10-retracted",
          parent: "a",
          priority: 10,
          visible: true,
          retracted: true,
        },
        { id: "f", placementId: "f5-root", parent: null, priority: 5, visible: true },
      ],
      4096,
    );
    expect(fallback).toMatchObject({
      suppressed: ["a7-cycle"],
      parents: { a: null, b: "a", c: "b", e: null, f: null },
      selected: { a: "a6-root", b: "b9", c: "c8", e: "e5-root", f: "f5-root" },
    });
  });

  it("gates a deep wide dynamic container once without rewriting descendants", () => {
    expect(executeOwnerGateProbe(64, 100_000, 64)).toEqual({
      outcome: "accepted",
      ownerRowsRead: 64,
      containerGateWrites: 1,
      descendantWrites: 0,
      descendants: 100_000,
    });
    expect(executeOwnerGateProbe(65, 100_000, 64)).toEqual({
      outcome: "limitExceeded",
      ownerRowsRead: 65,
      containerGateWrites: 0,
      descendantWrites: 0,
      descendants: 100_000,
    });
  });

  it("reuses lineage-scoped order roots across restore and COWs the first new-epoch edit", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    const proof = executeOrderRestoreProbe(topology.vectors[0]!.stateScopeHex, topology.limits);
    expect(proof.restoredRoot).toBe(proof.sourceRoot);
    expect(proof.editedRoot).not.toBe(proof.sourceRoot);
    expect(proof).toMatchObject({ restoreWrites: 0, nestedOverlayDepth: 0, sourceReads: 0 });
    const rewriteMutant = executeOrderRestoreProbe(
      topology.vectors[0]!.stateScopeHex,
      topology.limits,
      "wholeLineageRewrite",
    );
    expect(rewriteMutant.editWrites).toBeGreaterThan(proof.editWrites);
    expect(proof.editReads).toBeLessThanOrEqual(32);
    expect(proof.editWrites).toBeLessThanOrEqual(24);
  });

  it("splits an over-maximum leaf and repartitions a full branch after multi-page insertion", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    const scope = topology.vectors[0]!.stateScopeHex;
    const split = executeOrderSplitProbe(scope, topology.limits);
    expect(split.leafBeforeBytes).toBeLessThanOrEqual(topology.limits.leafMaximumBytes);
    expect(split.leafAfterBytes).toBeGreaterThan(topology.limits.leafMaximumBytes);
    expect(split.leafSplit).toEqual([2, 3]);
    expect(split.branchSplit).toEqual([34, 34]);
    expect(split.branchSplit.every((count) => count >= 32 && count <= 64)).toBe(true);
    expect(split.rootChildren).toBe(2);
    expect(executeOrderCapProbe(scope, topology.limits)).toEqual({
      outcome: "limitExceeded",
      writes: 0,
      attemptedWrites: 0,
    });
    expect(executeOrderCapProbe(scope, topology.limits, "partialWriteBeforeCap")).toEqual({
      outcome: "limitExceeded",
      writes: 0,
      attemptedWrites: 1,
    });
  });

  it("derives one order root for a fixed hosted prefix across receipts, checkpoints, and physical delivery", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    const prefix = topology.proofs.prefix;
    const scope = prefix.stateScopeHex;
    const feed = prefix.feed;
    const fold = (entries: typeof feed, grouping: number[], delivery?: number[]) =>
      foldHostedOrderPrefix(
        scope,
        entries,
        grouping,
        topology.limits,
        delivery,
        prefix.epochHex,
        entries === prefix.alternateFeed ? prefix.alternatePrefixDigestHex : prefix.prefixDigestHex,
      );
    const oneByOne = fold(feed, prefix.groupings[0]!);
    const grouped = fold(feed, prefix.groupings[1]!);
    const checkpointCuts = fold(feed, [1, feed.length - 1]);
    const physicallyPermuted = foldHostedOrderPrefix(
      scope,
      feed,
      [feed.length],
      topology.limits,
      prefix.physicalDeliveryOrder,
      prefix.epochHex,
      prefix.prefixDigestHex,
    );
    expect(grouped).toEqual(oneByOne);
    expect(checkpointCuts).toEqual(oneByOne);
    expect(physicallyPermuted).toEqual(oneByOne);
    expect(oneByOne).toMatchObject({
      entryPublications: feed.length,
      memberIntermediatePublications: 0,
      refusalWrites: 0,
      exactRetryWrites: 0,
    });
    const alternateCommitOrder = fold(prefix.alternateFeed, [2, prefix.alternateFeed.length - 2]);
    expect(alternateCommitOrder.identitySetProjection).toEqual(oneByOne.identitySetProjection);
    // A different valid commit order may produce a different accelerator root,
    // but canonical sibling ordering is also permitted to converge to the same
    // immutable graph. This fixture proves only the operation-identity set and
    // materialized ordering; canonical StateRoot bytes are proved by the
    // separate value/family page fixture.
    expect(
      deriveOrderIdentitySetDigest(oneByOne.identitySetProjection, oneByOne.orderDirectoryRoot),
    ).toBe(
      deriveOrderIdentitySetDigest(
        alternateCommitOrder.identitySetProjection,
        alternateCommitOrder.orderDirectoryRoot,
      ),
    );
    expect(
      deriveOrderIdentitySetDigest(
        oneByOne.identitySetProjection,
        oneByOne.orderDirectoryRoot,
        true,
      ),
    ).not.toBe(
      deriveOrderIdentitySetDigest(oneByOne.identitySetProjection, oneByOne.orderDirectoryRoot),
    );
    // PrefixDigest remains a separate SemanticRoot input, so equal acceleration
    // bytes never collapse distinct hosted feed histories.
  });

  it("kills every registered ordered-layout shortcut", () => {
    const topology = parseOrderTopology(fixture.orderTopology);
    expect(topology.mutants).toEqual(ORDER_MUTANTS);
    for (const mutant of topology.mutants) {
      if (mutant === "callerMetrics") {
        const changed = structuredClone(fixture.orderTopology) as Record<string, unknown>;
        changed.metrics = { pagesRead: 0 };
        expect(() => parseOrderTopology(changed)).toThrow(/metrics is not allowed/);
        const nested = structuredClone(fixture.orderTopology) as {
          proofs: { prefix: { feed: Array<{ members: Array<Record<string, unknown>> }> } };
        };
        nested.proofs.prefix.feed[0]!.members[0]!.metrics = { writes: 0 };
        expect(() => parseOrderTopology(nested)).toThrow(/metrics is not allowed/);
        const extraAuthority = structuredClone(fixture.orderTopology) as {
          proofs: { prefix: { feed: Array<Record<string, unknown>> } };
        };
        extraAuthority.proofs.prefix.feed[0]!.trustedRoot = "00".repeat(32);
        expect(() => parseOrderTopology(extraAuthority)).toThrow(/trustedRoot is not allowed/);
        const nestedExpected = structuredClone(fixture.orderTopology) as {
          proofs: { split: { expected: Record<string, unknown> } };
        };
        nestedExpected.proofs.split.expected.trustedRoot = "00".repeat(32);
        expect(() => parseOrderTopology(nestedExpected)).toThrow(/trustedRoot is not allowed/);
        const callerHeight = structuredClone(fixture.orderTopology) as {
          proofs: { prefix: { feed: Array<{ members: Array<Record<string, unknown>> }> } };
        };
        callerHeight.proofs.prefix.feed[0]!.members[0]!.causalHeight = "9";
        expect(() => parseOrderTopology(callerHeight)).toThrow(/causalHeight is not allowed/);
        const impossibleContext = structuredClone(fixture.orderTopology) as {
          proofs: {
            prefix: {
              feed: Array<{
                members: Array<{
                  contextPublication: { entries: Array<{ counter: string; height: string }> };
                }>;
              }>;
            };
          };
        };
        impossibleContext.proofs.prefix.feed[0]!.members[1]!.contextPublication.entries[0]!.height =
          "0";
        expect(() => parseOrderTopology(impossibleContext)).toThrow(/positive counter and height/);
        const wrongDisposition = structuredClone(fixture.orderTopology) as {
          proofs: { prefix: { feed: Array<{ members: Array<{ disposition: number }> }> } };
        };
        wrongDisposition.proofs.prefix.feed[0]!.members[0]!.disposition = 2;
        expect(() => parseOrderTopology(wrongDisposition)).toThrow(/disposition is not allowed/);
        const mismatchedText = structuredClone(fixture.orderTopology) as {
          proofs: { prefix: { feed: Array<{ members: Array<{ texts: string[] }> }> } };
        };
        mismatchedText.proofs.prefix.feed[0]!.members[0]!.texts[0] = "caller-side override";
        expect(() => parseOrderTopology(mismatchedText)).toThrow(
          /projections do not match canonical CGRP\/v1 bytes/,
        );
        continue;
      }
      if (mutant === "partialWriteBeforeCap") {
        const canonical = executeOrderCapProbe(topology.vectors[0]!.stateScopeHex, topology.limits);
        const changed = executeOrderCapProbe(
          topology.vectors[0]!.stateScopeHex,
          topology.limits,
          mutant,
        );
        expect(changed.writes).toBe(0);
        expect(changed.attemptedWrites).toBeGreaterThan(canonical.attemptedWrites);
        continue;
      }
      if (mutant === "flatOrderDirectory") {
        expect(() =>
          executeOrderDirectorySplitProbe(
            topology.proofs.directory.stateScopeHex,
            topology.proofs.directory.indexCount,
            topology.limits,
            true,
          ),
        ).toThrow("order-directory-leaf-cap");
        continue;
      }
      if (mutant === "receiptBoundaryTransition" || mutant === "arrivalOrderFold") {
        const prefix = topology.proofs.prefix;
        const canonical = foldHostedOrderPrefix(
          prefix.stateScopeHex,
          prefix.feed,
          prefix.groupings[0]!,
          topology.limits,
          undefined,
          prefix.epochHex,
          prefix.prefixDigestHex,
        );
        if (mutant === "arrivalOrderFold") {
          expect(() =>
            foldHostedOrderPrefix(
              prefix.stateScopeHex,
              prefix.feed,
              [prefix.feed.length],
              topology.limits,
              prefix.physicalDeliveryOrder,
              prefix.epochHex,
              prefix.prefixDigestHex,
              mutant,
            ),
          ).toThrow(/prefix digest|strictly increasing/);
        } else {
          const changed = foldHostedOrderPrefix(
            prefix.stateScopeHex,
            prefix.feed,
            prefix.groupings[0]!,
            topology.limits,
            undefined,
            prefix.epochHex,
            prefix.prefixDigestHex,
            mutant,
          );
          expect(changed.orderDirectoryRoot).not.toBe(canonical.orderDirectoryRoot);
        }
        continue;
      }
      if (mutant === "unsafeCommitTsNumber") {
        const prefix = topology.proofs.prefix;
        const changed = structuredClone(prefix.feed) as unknown as {
          committedAt: unknown;
        }[];
        changed[0]!.committedAt = Number(prefix.feed[0]!.committedAt);
        expect(() =>
          foldHostedOrderPrefix(
            prefix.stateScopeHex,
            changed as typeof prefix.feed,
            [changed.length],
            topology.limits,
            undefined,
            prefix.epochHex,
          ),
        ).toThrow(/canonical nonnegative i64 decimal/);
        continue;
      }
      const source =
        mutant === "wholeTreeRebuild" || mutant === "subtreeAncestorCounts"
          ? topology.cases[2]!
          : mutant === "scalarPerRowLocator" || mutant === "perScalarRewrite"
            ? { ...topology.cases[1]!, itemCount: 2048 }
            : { ...topology.cases[0]!, itemCount: 4096, viewportStart: 100 };
      const canonical = executeOrderCase(source, topology);
      // flatHistoryScan adds page hashes to a reads set the canonical walk has already filled, so
      // it changes no observable field of the trace under any case or viewport limit probed. It is
      // an ineffective mutant rather than an uncaught behaviour, and it is named here instead of
      // being absorbed by a catch, which is what previously made all 24 of these unfalsifiable.
      if (mutant === "flatHistoryScan") continue;
      let changed: ReturnType<typeof executeOrderCase>;
      try {
        changed = executeOrderCase(source, topology, mutant);
      } catch (error) {
        expect(error, `${mutant} must be refused with a real error`).toBeInstanceOf(Error);
        continue;
      }
      expect(
        orderTraceHash(changed),
        `${mutant} reproduced the canonical order trace and is unkilled`,
      ).not.toBe(orderTraceHash(canonical));
    }
  }, 30_000);

  it("matches the registered genesis and NodeRef hash vectors", () => {
    expect(
      deriveGenesisPrefix(fixture.vectors.genesis.lineage, fixture.vectors.genesis.epoch),
    ).toEqual(fixture.vectors.genesis);
    for (const vector of fixture.vectors.feedEntries)
      expect(deriveFeedEntryVector(vector)).toEqual(vector.expected);
    for (const vector of fixture.vectors.nodeContent) {
      const ref = deriveNodeRef(vector.family, vector.codec, vector.bytesHex);
      expect(ref).toEqual({
        family: vector.expected.family,
        codec: vector.expected.codec,
        canonicalLength: vector.expected.canonicalLength,
        rootHash: vector.expected.rootHash,
      });
      expect(encodeNodeRef(ref)).toBe(vector.expected.refHex);
    }
    for (const vector of fixture.vectors.nodeRefEncoding)
      expect(encodeNodeRef(vector.ref)).toBe(vector.expectedHex);
    expect(fixture.vectors.integerBounds).toEqual({
      commitTs: "9223372036854775807",
      entryCount: "18446744073709551615",
    });
  });

  it("strictly rejects noncanonical and overflowing feed integers", () => {
    for (const commitTs of ["01", "9223372036854775808"]) {
      const changed = structuredClone(rawFixture) as {
        vectors: { integerBounds: { commitTs: string } };
      };
      changed.vectors.integerBounds.commitTs = commitTs;
      expect(() => parseNativeComponentFixture(changed)).toThrow(
        commitTs === "01" ? /canonical nonnegative decimal/ : /exceeds its integer range/,
      );
    }
    for (const entryCount of ["01", "18446744073709551616"]) {
      const changed = structuredClone(rawFixture) as {
        vectors: { integerBounds: { entryCount: string } };
      };
      changed.vectors.integerBounds.entryCount = entryCount;
      expect(() => parseNativeComponentFixture(changed)).toThrow(
        entryCount === "01" ? /canonical nonnegative decimal/ : /exceeds its integer range/,
      );
    }
  });

  it("requires canonical u64 decimal strings for every epoch", () => {
    const numericGenesis = structuredClone(rawFixture) as {
      vectors: { genesis: { epoch: unknown } };
    };
    numericGenesis.vectors.genesis.epoch = 0;
    expect(() => parseNativeComponentFixture(numericGenesis)).toThrow(
      /canonical nonnegative decimal string/,
    );

    const numericCase = structuredClone(rawFixture) as {
      feedCases: { epoch: unknown }[];
    };
    numericCase.feedCases[0]!.epoch = 0;
    expect(() => parseNativeComponentFixture(numericCase)).toThrow(
      /canonical nonnegative decimal string/,
    );

    const overflowCase = structuredClone(rawFixture) as {
      feedCases: { epoch: string }[];
    };
    overflowCase.feedCases[0]!.epoch = "18446744073709551616";
    expect(() => parseNativeComponentFixture(overflowCase)).toThrow(/exceeds its integer range/);
  });

  it("strictly rejects malformed canonical feed-entry vectors", () => {
    const mutate = (change: (vector: Record<string, unknown>) => void): unknown => {
      const changed = structuredClone(rawFixture) as {
        vectors: { feedEntries: Record<string, unknown>[] };
      };
      change(changed.vectors.feedEntries[0]!);
      return changed;
    };
    for (const epoch of ["01", "18446744073709551616"]) {
      expect(() => parseNativeComponentFixture(mutate((vector) => (vector.epoch = epoch)))).toThrow(
        epoch === "01" ? /canonical nonnegative decimal/ : /exceeds its integer range/,
      );
    }
    expect(() => parseNativeComponentFixture(mutate((vector) => (vector.lineage = "")))).toThrow(
      /must be an object/,
    );
    expect(() =>
      parseNativeComponentFixture(
        mutate((vector) => (vector.lineage = { kind: "provisional", digestHex: "00" })),
      ),
    ).toThrow(/exactly 32 bytes/);
    expect(() =>
      parseNativeComponentFixture(mutate((vector) => (vector.outerOwnerHex = "11".repeat(31)))),
    ).toThrow(/exactly 32 bytes/);
    expect(() =>
      parseNativeComponentFixture(
        mutate((vector) => {
          const member = (vector.members as Record<string, unknown>[])[0]!;
          member.groupIdHex = "01".repeat(23);
        }),
      ),
    ).toThrow(/exactly 24 bytes/);
    expect(() =>
      parseNativeComponentFixture(
        mutate((vector) => {
          const member = (vector.members as Record<string, unknown>[])[0]!;
          member.groupIdHex = "00".repeat(16) + "00".repeat(7) + "01";
        }),
      ),
    ).toThrow(/zero actor/);
    expect(() =>
      parseNativeComponentFixture(
        mutate((vector) => {
          const member = (vector.members as Record<string, unknown>[])[0]!;
          member.capsuleDigestHex = "22".repeat(31);
        }),
      ),
    ).toThrow(/exactly 32 bytes/);
    expect(() => parseNativeComponentFixture(mutate((vector) => (vector.members = [])))).toThrow(
      /between 1 and 65535 members/,
    );
    expect(() =>
      parseNativeComponentFixture(
        mutate((vector) => {
          const members = vector.members as Record<string, unknown>[];
          members.push(structuredClone(members[0]!));
        }),
      ),
    ).toThrow(/duplicate group id/);
  });

  it("strictly rejects malformed NodeRef vectors", () => {
    const mutate = (change: (vector: Record<string, unknown>) => void): unknown => {
      const changed = structuredClone(rawFixture) as {
        vectors: { nodeRefEncoding: Record<string, unknown>[] };
      };
      change(changed.vectors.nodeRefEncoding[0]!);
      return changed;
    };
    expect(() =>
      parseNativeComponentFixture(
        mutate((vector) => ((vector.ref as Record<string, unknown>).family = "blob")),
      ),
    ).toThrow(/must be one of clock, state/);
    expect(() =>
      parseNativeComponentFixture(
        mutate((vector) => ((vector.ref as Record<string, unknown>).codec = 65_536)),
      ),
    ).toThrow(/exceeds its integer range/);
    expect(() =>
      parseNativeComponentFixture(
        mutate(
          (vector) => ((vector.ref as Record<string, unknown>).canonicalLength = 4_294_967_296),
        ),
      ),
    ).toThrow(/exceeds its integer range/);
    expect(() =>
      parseNativeComponentFixture(mutate((vector) => (vector.expectedHex = "00".repeat(38)))),
    ).toThrow(/exactly 39 bytes/);
    expect(() =>
      parseNativeComponentFixture(
        mutate((vector) => ((vector.ref as Record<string, unknown>).rootHash = "AA".repeat(32))),
      ),
    ).toThrow(/canonical hex bytes/);
  });

  it("closes NodeRef families and terminal dispositions in registered tag order", () => {
    expect(NODE_FAMILIES).toEqual([
      "clock",
      "state",
      "directory",
      "settlement",
      "visibility",
      "capsule",
      "container",
      "register",
      "count",
      "set",
      "map",
      "sequence",
      "text",
      "tree",
      "value",
    ]);
    expect(
      DURABLE_SETTLEMENT_DISPOSITIONS.map((disposition) => DURABLE_SETTLEMENT_TAG[disposition]),
    ).toEqual([0, 1, 2, 3, 4, 5, 6]);
  });

  it("derives every feed outcome from operations rather than metrics", () => {
    for (const testCase of fixture.feedCases) {
      const subject = new NativeFeedSubject(testCase, fixture.limits.receiptEntries);
      expect(() => subject.run()).not.toThrow();
      expect(subject.traces).toHaveLength(testCase.operations.length);
      expect(subject.traces.every((trace) => !("metrics" in trace.facts))).toBe(true);
      expect(deriveFeedTraceEncoding(subject.traces).traceHash).toBe(
        testCase.expected.traceHash,
      );
    }
  });

  it("executes every hosted-store vector against exact results, accesses, meters, and bytes", () => {
    for (const testCase of fixture.storeCases) {
      const actual = executeStoreCase(testCase);
      expect(actual).toEqual({
        result: testCase.expected.result,
        accesses: testCase.expected.accesses,
        meters: testCase.expected.meters,
      });
      expect(deriveStoreTraceEncoding(actual)).toEqual({
        traceHex: testCase.expected.traceHex,
        traceHash: testCase.expected.traceHash,
      });
      expect(Object.keys(actual.meters)).toHaveLength(11);
      for (const mutant of testCase.mutants) {
        const mutated = deriveStoreTraceEncoding(executeStoreCase(testCase, mutant.mode));
        expect(mutated.traceHash).toBe(mutant.traceHash);
        expect(mutated.traceHash).not.toBe(testCase.expected.traceHash);
      }
    }
  });

  it("strictly rejects hosted-store escape hatches and trace drift", () => {
    const unknown = structuredClone(rawFixture) as {
      storeCases: { request: Record<string, unknown> }[];
    };
    unknown.storeCases[0]!.request.cursor = "opaque";
    expect(() => parseNativeComponentFixture(unknown)).toThrow(/request\.cursor is not allowed/);

    const missingMeter = structuredClone(rawFixture) as {
      storeCases: { expected: { meters: Record<string, unknown> } }[];
    };
    delete missingMeter.storeCases[0]!.expected.meters.hashesComputed;
    expect(() => parseNativeComponentFixture(missingMeter)).toThrow(
      /meters\.hashesComputed is required but absent/,
    );

    const traceDrift = structuredClone(rawFixture) as {
      storeCases: { expected: { traceHex: string } }[];
    };
    traceDrift.storeCases[0]!.expected.traceHex = `${traceDrift.storeCases[0]!.expected.traceHex.slice(0, -2)}00`;
    expect(() => parseNativeComponentFixture(traceDrift)).toThrow(/do not match traceHash/);
  });

  it("orders an early-start late-commit entry by resolved CommitTs", () => {
    const subject = feedSubject("commit timestamp orders an early-start late-commit admission");
    expect(subject.feed.map((entry) => entry.members[0]!.id)).toEqual(["g-late", "g-early"]);
    expect(subject.feed.map((entry) => entry.creationTime)).toEqual([2, 1]);
    expect(subject.feed.map((entry) => entry.committedAt)).toEqual(["1", "2"]);
    expect(subject.feed.every((entry) => /^(?:0|[1-9][0-9]*)$/.test(entry.committedAt))).toBe(true);
  });

  it("accepts a causal branch as an author publication and rejects it as resume state", () => {
    const subject = feedSubject("causal branch publication is not a feed resume base");
    expect(subject.contextPublications.has("g-right")).toBe(true);
    expect(subject.traces.find((trace) => trace.operation === "resumeFromContext")?.outcome).toBe(
      "invalidResumeBase",
    );
    expect(subject.snapshotReplica("reader").prefix.entryCount).toBe("2");
  });

  it("advances rejected delivery while existing retry and private abort append nothing", () => {
    const subject = feedSubject(
      "rejected entry advances delivery while all-existing retry and private abort do not",
    );
    expect(subject.feed).toHaveLength(2);
    expect(subject.feed[1]!.members[0]!.disposition).toBe("invalidGroup");
    const receipts = subject.traces.filter(
      (trace) => trace.operation === "receipt" && trace.outcome === "advanced",
    );
    expect(receipts).toHaveLength(2);
    expect(receipts[0]!.facts.contextRoot).toBe(receipts[1]!.facts.contextRoot);
    expect(receipts[0]!.facts.stateRoot).toEqual(receipts[1]!.facts.stateRoot);
    expect(receipts[0]!.facts.prefixDigest).not.toBe(receipts[1]!.facts.prefixDigest);
    expect(subject.traces.find((trace) => trace.outcome === "allExisting")?.writes).toEqual([]);
    expect(subject.traces.find((trace) => trace.outcome === "privateAbort")?.writes).toEqual([]);
    expect(subject.traces.at(-1)?.outcome).toBe("empty");
  });

  it("fixes receipt upper CommitTs and excludes a later append", () => {
    const subject = feedSubject("fixed receipt upper excludes a later append");
    const receipts = subject.traces.filter(
      (trace) => trace.operation === "receipt" && trace.outcome === "advanced",
    );
    expect(receipts.map((trace) => trace.facts.throughCommitTs)).toEqual(["1", "2"]);
    expect(receipts.map((trace) => trace.facts.entryCount)).toEqual(["1", "2"]);
  });

  it("rejects every tampered receipt with zero writes before a valid one advances", () => {
    const name = "receipt tampering writes nothing before a valid receipt";
    const testCase = fixture.feedCases.find((candidate) => candidate.name === name)!;
    // Derived from the case rather than counted by hand, so adding a tamper extends the
    // assertion instead of silently leaving the new one unchecked behind a fixed slice.
    const tampers = testCase.operations.filter(
      (operation) => operation.type === "receipt" && operation.tamper !== "none",
    );
    expect(tampers.length).toBeGreaterThan(1);
    const subject = feedSubject(name);
    const receipts = subject.traces.filter((trace) => trace.operation === "receipt");
    expect(receipts.slice(0, tampers.length).map((trace) => trace.outcome)).toEqual(
      tampers.map(() => "tampered"),
    );
    expect(receipts.slice(0, tampers.length).every((trace) => trace.writes.length === 0)).toBe(
      true,
    );
    expect(receipts[tampers.length]!.outcome).toBe("advanced");
  });

  it("redelivers loss and makes duplicate and stale receipts monotonic no-ops", () => {
    const subject = feedSubject("duplicate stale and lost receipts preserve confirmed progress");
    const pulls = subject.traces.filter(
      (trace) => trace.operation === "pull" && trace.outcome === "page",
    );
    expect(pulls[0]!.facts.entries).toEqual(pulls[1]!.facts.entries);
    const receipts = subject.traces.filter((trace) => trace.operation === "receipt");
    expect(receipts.map((trace) => trace.outcome)).toEqual([
      "advanced",
      "advanced",
      "stale",
      "duplicate",
    ]);
    expect(receipts.slice(2).every((trace) => trace.writes.length === 0)).toBe(true);
  });

  it("keeps later ahead groups out of earlier prefixes and blocks checkpoints", () => {
    const subject = feedSubject("two ahead groups cannot leak into an earlier confirmed prefix");
    const receipts = subject.traces.filter(
      (trace) => trace.operation === "receipt" && trace.outcome === "advanced",
    );
    expect(receipts.map((trace) => trace.facts.ahead)).toEqual([
      ["g-own-2", "g-own-3"],
      ["g-own-3"],
      [],
    ]);
    const checkpoints = subject.traces.filter((trace) => trace.operation === "checkpoint");
    expect(checkpoints.map((trace) => trace.outcome)).toEqual([
      "blockedAhead",
      "blockedAhead",
      "published",
    ]);
  });

  it("reports catch-up instead of publishing a truncated current value", () => {
    const subject = feedSubject("hosted read catches up or reports the bound without truncation");
    const reads = subject.traces.filter((trace) => trace.operation === "hostedRead");
    expect(reads.map((trace) => trace.outcome)).toEqual(["catchUp", "current"]);
    expect(reads[0]!.facts.folded).toBe(0);
    expect(reads[1]!.facts.folded).toBe(1);
  });

  it("does not derive any ordinary admission dependency from a shared field head", () => {
    for (const testCase of fixture.feedCases) {
      const subject = new NativeFeedSubject(testCase, fixture.limits.receiptEntries);
      subject.run();
      const admissions = subject.traces.filter((trace) => trace.operation === "commitAdmission");
      expect(
        admissions.every(
          (trace) =>
            !trace.reads.some(
              (read) => read.includes("fieldHead") || read.includes("latestFeed"),
            ) &&
            !trace.writes.some(
              (write) => write.includes("fieldHead") || write.includes("appendCursor"),
            ),
        ),
      ).toBe(true);
    }
  });

  it("executes every node vector against exact traces, accesses, meters, and bytes", () => {
    for (const testCase of fixture.nodeCases) {
      const actual = executeNodeCase(testCase);
      expect(actual).toEqual({
        operations: testCase.expected.operations,
        accesses: testCase.expected.accesses,
        meters: testCase.expected.meters,
        finalNodes: testCase.expected.finalNodes,
      });
      expect(deriveNodeTraceEncoding(actual)).toEqual({
        traceHex: testCase.expected.traceHex,
        traceHash: testCase.expected.traceHash,
      });
      for (const mutant of testCase.mutants) {
        const mutated = deriveNodeTraceEncoding(executeNodeCase(testCase, mutant.mode));
        expect(mutated.traceHash).toBe(mutant.traceHash);
        expect(mutated.traceHash).not.toBe(testCase.expected.traceHash);
      }
    }
  });

  it("strictly rejects node acceptance and access drift", () => {
    const missingMeter = structuredClone(rawFixture) as {
      nodeCases: { expected: { meters: Record<string, unknown> } }[];
    };
    delete missingMeter.nodeCases[0]!.expected.meters.nodesDeleted;
    expect(() => parseNativeComponentFixture(missingMeter)).toThrow(
      /meters\.nodesDeleted is required but absent/,
    );

    const widenedLookup = structuredClone(rawFixture) as {
      nodeCases: { expected: { accesses: Record<string, unknown>[] } }[];
    };
    widenedLookup.nodeCases[0]!.expected.accesses[0]!.scan = true;
    expect(() => parseNativeComponentFixture(widenedLookup)).toThrow(
      /accesses\[0\]\.scan is not allowed/,
    );

    const traceDrift = structuredClone(rawFixture) as {
      nodeCases: { expected: { traceHex: string } }[];
    };
    traceDrift.nodeCases[0]!.expected.traceHex = `${traceDrift.nodeCases[0]!.expected.traceHex.slice(0, -2)}00`;
    expect(() => parseNativeComponentFixture(traceDrift)).toThrow(/do not match traceHash/);
  });

  it("measures NodeRef families through the unified crdtNodes physical row", () => {
    const config = fixture.layoutMeasurements;
    const actual = executeLayoutMeasurements(config);
    expect(actual).toEqual({ measurements: config.expected.measurements });
    expect(deriveLayoutTraceEncoding(actual)).toEqual({
      traceHex: config.expected.traceHex,
      traceHash: config.expected.traceHash,
    });
    expect(config.rows.map(({ kind }) => kind)).toEqual(LAYOUT_ROW_KINDS);
    expect(config.targets).toEqual([16_384, 32_768, 65_536, 131_072]);
    expect(actual.measurements).toHaveLength(16);
    expect(actual.measurements.every(({ copyLeaves }) => copyLeaves === 256)).toBe(true);
    for (const targetBytes of config.targets) {
      const samePayload = actual.measurements.filter(
        (measurement) => measurement.targetBytes === targetBytes,
      );
      expect(new Set(samePayload.map(({ rowBytes }) => rowBytes))).toEqual(
        new Set([targetBytes + 202]),
      );
    }
    expect(
      actual.measurements
        .filter(({ targetBytes }) => targetBytes <= 32_768)
        .every(
          ({ rowOverheadBytes, writeStatus }) =>
            rowOverheadBytes > 0 && writeStatus === "candidateRange",
        ),
    ).toBe(true);
    expect(
      actual.measurements
        .filter(({ targetBytes }) => targetBytes >= 65_536)
        .every(
          ({ documentStatus, copyBytes, writeBudgetBytes, writeStatus }) =>
            documentStatus === "fits" &&
            copyBytes > writeBudgetBytes &&
            writeStatus === "exceedsBudget",
        ),
    ).toBe(true);
  });

  it("kills physical-layout shortcuts without accepting a semantic page codec", () => {
    const config = fixture.layoutMeasurements;
    expect(config.status).toBe("measurement-only-no-semantic-page-codec-credit");
    expect(config.mutants.map(({ mode }) => mode)).toEqual(LAYOUT_MUTANTS);
    for (const mutant of config.mutants) {
      const changed = executeLayoutMeasurements(config, mutant.mode);
      const commitment = deriveLayoutTraceEncoding(changed);
      expect(commitment.traceHash).toBe(mutant.traceHash);
      expect(commitment.traceHash).not.toBe(config.expected.traceHash);
    }

    const noOverhead = executeLayoutMeasurements(config, "ignoreConvexRowOverhead");
    expect(noOverhead.measurements.every(({ rowOverheadBytes }) => rowOverheadBytes === 0)).toBe(
      true,
    );
    expect(
      noOverhead.measurements
        .filter(({ targetBytes }) => targetBytes === 65_536)
        .every(({ writeStatus }) => writeStatus === "consumesBudget"),
    ).toBe(true);

    const scalarRows = executeLayoutMeasurements(config, "scalarPerRowText").measurements.filter(
      ({ rowKind }) => rowKind === "textNode",
    );
    expect(scalarRows.every(({ copyDocuments }) => copyDocuments > 256)).toBe(true);
    expect(scalarRows.every(({ writeStatus }) => writeStatus === "exceedsBudget")).toBe(true);

    const oneMiB = executeLayoutMeasurements(config, "oneMiBHotTarget");
    expect(oneMiB.measurements.every(({ documentStatus }) => documentStatus === "exceeds")).toBe(
      true,
    );
  });

  it("strictly rejects layout metrics, matrix drift, and trace drift", () => {
    const metrics = structuredClone(rawFixture) as {
      layoutMeasurements: Record<string, unknown>;
    };
    metrics.layoutMeasurements.metrics = { callerSupplied: true };
    expect(() => parseNativeComponentFixture(metrics)).toThrow(
      /layoutMeasurements\.metrics is not allowed/,
    );

    const target = structuredClone(rawFixture) as {
      layoutMeasurements: { targets: number[] };
    };
    target.layoutMeasurements.targets[0] = 16_383;
    expect(() => parseNativeComponentFixture(target)).toThrow(/targets must be exactly/);

    const missing = structuredClone(rawFixture) as {
      layoutMeasurements: { expected: { measurements: Record<string, unknown>[] } };
    };
    delete missing.layoutMeasurements.expected.measurements[0]!.rowOverheadBytes;
    expect(() => parseNativeComponentFixture(missing)).toThrow(
      /rowOverheadBytes is required but absent/,
    );

    const legacyKeyedRow = structuredClone(rawFixture) as {
      layoutMeasurements: { rows: Record<string, unknown>[] };
    };
    legacyKeyedRow.layoutMeasurements.rows[0]!.lineage = "notes/row-1/body";
    expect(() => parseNativeComponentFixture(legacyKeyedRow)).toThrow(
      /layoutMeasurements\.rows\[0\]\.lineage is not allowed/,
    );

    const trace = structuredClone(rawFixture) as {
      layoutMeasurements: { expected: { traceHex: string } };
    };
    trace.layoutMeasurements.expected.traceHex = `${trace.layoutMeasurements.expected.traceHex.slice(0, -2)}00`;
    expect(() => parseNativeComponentFixture(trace)).toThrow(/trace bytes do not match traceHash/);
  });
});
