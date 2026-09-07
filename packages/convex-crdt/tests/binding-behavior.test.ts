import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";
import { numberMaximum } from "./support/limits.js";

import { parseScenario, type Scenario } from "../src/conformance.js";
import {
  BINDING_MAX_CURSOR_BYTES,
  BINDING_MAX_PAGE_ITEMS,
  BINDING_SURFACE,
  buildEncodedReadPage,
  changeItemFromDerived,
  changeItemsTotaling,
  changeOverflowDisposition,
  changeRetentionFloor,
  encodeChangeItem,
  measureChangeVersion,
  smallChangeItem,
  copyIdentityWrapperBytes,
  consumeMvccChanges,
  decodeChangeCursorV1,
  decodeGroupTokenV1,
  decodeIdentityTokenV1,
  decodePositionTokenV1,
  deriveDeterministicListPages,
  deriveOwnerPath,
  deriveMaterializedChanges,
  encodeChangeCursorV1,
  encodeGroupTokenV1,
  encodeIdentityTokenV1,
  encodePositionTokenV1,
  GROUP_REJECTION_CODES,
  listViewportIndexes,
  locateHistoricalAnchor,
  parseBindingFixture,
  parseWriterIdentityFixture,
  groupTokenKey,
  identityTokenKey,
  positionTokenKey,
  scalarIdentityBytes,
  scalarIdentityKey,
  positionVectorValue,
  resolveSameTokenTwice,
  splitTextReadPage,
  TestBindingReadSubject,
  TestBindingRecoverySubject,
  TestChangeJournal,
  TestChangeMvcc,
  TestWriterIdentityStore,
  validateCaptureGap,
  validateGroupToken,
  validateIdentityToken,
  validateListContinuationSelector,
  validatePositionAnchor,
  validatePositionScope,
  useRestoredIdentity,
  wrapIdentityToken,
  wrapRestoredIdentity,
  type BindingFixture,
  type BindingSource,
  type TestPosition,
  type WriterIdentityFixture,
} from "./support/binding-behavior.js";
import { evaluateReference } from "./support/reference.js";

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const fixtureInput = JSON.parse(
  readFileSync(new URL("binding/behavior.json", protocol), "utf8"),
) as unknown;
const fixture: BindingFixture = parseBindingFixture(fixtureInput);
const writerIdentityInput = JSON.parse(
  readFileSync(new URL("binding/writer-identity.json", protocol), "utf8"),
) as unknown;
const writerIdentity: WriterIdentityFixture = parseWriterIdentityFixture(writerIdentityInput);

function scenario(source: BindingSource): Scenario {
  return parseScenario(JSON.parse(readFileSync(new URL(source.path, protocol), "utf8")) as unknown);
}

function subject(id: string): TestBindingReadSubject {
  const source = fixture.sources.find((candidate) => candidate.id === id)!;
  return new TestBindingReadSubject(
    source.field,
    source.epoch,
    scenario(source),
    source.containerId,
    source.delivery,
  );
}

describe("candidate test-only binding reads", () => {
  it("strictly decodes the shared fixture", () => {
    const invalid = structuredClone(fixtureInput) as Record<string, unknown>;
    invalid.escapeHatch = true;
    expect(() => parseBindingFixture(invalid)).toThrow("escapeHatch is not allowed");
    const nested = structuredClone(fixtureInput) as any;
    nested.expected.register.entry.value.escapeHatch = true;
    expect(() => parseBindingFixture(nested)).toThrow("escapeHatch is not allowed");
    const duplicate = structuredClone(fixtureInput) as any;
    duplicate.sources[1].id = duplicate.sources[0].id;
    expect(() => parseBindingFixture(duplicate)).toThrow("duplicate ids");
    const unknownGroupCode = structuredClone(fixtureInput) as any;
    unknownGroupCode.groupRejectionCodes[0] = "APPLICATION_REFUSED";
    expect(() => parseBindingFixture(unknownGroupCode)).toThrow("registered group rejection code");
    const incompleteVocabulary = structuredClone(fixtureInput) as any;
    incompleteVocabulary.groupRejectionCodes.pop();
    expect(() => parseBindingFixture(incompleteVocabulary)).toThrow("exact closed vocabulary");
    const conflatedCauseCode = structuredClone(fixtureInput) as any;
    conflatedCauseCode.recovery.terminalCodeSamples[0] =
      conflatedCauseCode.recovery.terminalCause.code;
    expect(() => parseBindingFixture(conflatedCauseCode)).toThrow(
      "registered group rejection code",
    );
    expect(fixture.groupRejectionCodes).toEqual(GROUP_REJECTION_CODES);
    expect(fixture.surface).toEqual(BINDING_SURFACE);
    const readAlias = structuredClone(fixtureInput) as any;
    readAlias.surface.sequence.push("read");
    expect(() => parseBindingFixture(readAlias)).toThrow("exact direct method set");
    const missingDirectGet = structuredClone(fixtureInput) as any;
    missingDirectGet.surface.map = ["assign", "retract", "list"];
    expect(() => parseBindingFixture(missingDirectGet)).toThrow("exact direct method set");
    expect(fixture.format).toBe("convex-crdt-binding/v5");
    expect(fixture.recovery.localWriteCause).toEqual({ message: "local commit failed" });
  });

  it("uses accepted semantic cases as its materialized source facts", () => {
    for (const source of fixture.sources) {
      const value = scenario(source);
      const delivery = source.delivery ?? value.deliveries[0]!;
      const prefix = value.prefixes.find(
        (candidate) =>
          candidate.delivery.length === delivery.length &&
          candidate.delivery.every((id, index) => id === delivery[index]),
      );
      expect(evaluateReference(value, delivery)).toEqual(prefix?.expected ?? value.expected);
    }
  });

  it("returns exact register, count, set, and map shapes", () => {
    expect(subject("register").registerGet()).toEqual(fixture.expected.register.entry);
    expect(subject("count").countGet()).toBe(BigInt(fixture.expected.count.value));
    const set = subject("set");
    expect(set.setPage({ numItems: 8, cursor: null }).page).toEqual(fixture.expected.set.values);
    expect(set.setHas(fixture.expected.set.values[0]!)).toBe(true);
    expect(set.setHas({ type: "string", value: "absent" })).toBe(false);
    const map = subject("map");
    expect(map.mapPage({ numItems: 8, cursor: null }).page).toEqual(fixture.expected.map.entries);
    expect(map.mapGet("color")).toEqual(fixture.expected.map.entries[0]);
    expect(map.mapGet("absent")).toBeNull();
  });

  it("pages sequence values and locates losing and retracted placement anchors", () => {
    const binding = subject("sequence");
    const expected = fixture.expected.sequence;
    expect(binding.sequencePage({ numItems: 1, cursor: null })).toEqual({
      page: expected.entries,
      isDone: true,
      continueCursor: "",
    });
    expect(
      expected.captures.map((id: string | null, index: number) => {
        expect(binding.sequenceCapture(BigInt(index)).id).toBe(id);
        return id;
      }),
    ).toEqual(expected.captures);
    for (const [id, index] of expected.locates as [string, number][]) {
      expect(binding.sequenceLocate(binding.position("sequence", id))).toBe(BigInt(index));
    }
    expect(binding.sequenceGet("alice:2:0")).toEqual(expected.entries[0]);
    expect(binding.sequenceGet("alice:1:0")).toBeNull();

    const hidden = subject("hidden-sequence");
    expect(hidden.sequencePage({ numItems: 8, cursor: null }).page).toEqual(
      fixture.expected.hiddenSequence.entries,
    );
    for (const [id, index] of fixture.expected.hiddenSequence.locates as [string, number][]) {
      expect(hidden.sequenceLocate(hidden.position("sequence", id))).toBe(BigInt(index));
    }
  });

  it("counts astral text as Unicode scalars and retains a retracted scalar anchor", () => {
    const binding = subject("text");
    const expected = fixture.expected.text;
    const first = binding.textPage({ numItems: 1, cursor: null });
    expect(first.page).toEqual([{ text: "A", scalarIds: ["alice:1:0/0"] }]);
    expect(first.isDone).toBe(false);
    const second = binding.textPage({ numItems: 1, cursor: first.continueCursor });
    expect(second.page).toEqual([{ text: "é", scalarIds: ["alice:1:0/2"] }]);
    expect(second.isDone).toBe(true);
    expect(binding.textPage({ numItems: 8, cursor: null }).page).toEqual(expected.runs);
    for (const scalar of expected.gets) expect(binding.textGet(scalar.id)).toEqual(scalar);
    expect(binding.textGet(expected.absent)).toBeNull();
    expected.captures.forEach((id: string | null, index: number) => {
      expect(binding.textCapture(BigInt(index)).id).toBe(id);
    });
    for (const [id, index] of expected.locates as [string, number][]) {
      expect(binding.textLocate(binding.position("text", id))).toBe(BigInt(index));
    }
    const marks = subject("marks");
    expect(
      marks.textMarkPage(fixture.expected.marks.scalarId, { numItems: 8, cursor: null }).page,
    ).toEqual(fixture.expected.marks.entries);
    expect(marks.textMarkGet(fixture.expected.marks.scalarId, "comment")).toEqual(
      fixture.expected.marks.entries[0],
    );
    expect(marks.textMarkGet(fixture.expected.marks.scalarId, "bold")).toBeNull();
  });

  it("locates losing tree placements under historical and hidden parents", () => {
    const tree = subject("tree");
    const expected = fixture.expected.tree;
    expect(tree.treePage({ parentNodeId: null, numItems: 8, cursor: null }).page).toEqual(
      expected.roots,
    );
    expect(
      tree.treePage({ parentNodeId: expected.parent, numItems: 8, cursor: null }).page,
    ).toEqual(expected.children);
    expect(tree.treeGet(expected.children[0]!.id)).toEqual(expected.children[0]);
    expect(tree.treeGet("absent:1:0")).toBeNull();
    expected.captures.forEach((id: string | null, index: number) => {
      expect(tree.treeCapture(expected.parent, BigInt(index)).id).toBe(id);
    });
    for (const [id, index] of expected.locates as [string, number][]) {
      expect(tree.treeLocate(tree.position("tree", id, expected.parent))).toEqual({
        parentNodeId: expected.parent,
        index: BigInt(index),
      });
    }

    // A placement the binding's own selection calls the winner, under a parent the engine's
    // cycle break moved it away from. It stays locatable at its historical rank and must
    // contribute no visible item, which is the only thing separating locate from a naive count.
    const cycle = subject("cycle-tree");
    const cycleExpected = fixture.expected.cycleTree;
    expect(
      cycle.treePage({ parentNodeId: cycleExpected.parent, numItems: 8, cursor: null }).page,
    ).toEqual([]);
    expect(
      cycle.treeLocate(
        cycle.position("tree", cycleExpected.suppressedPosition, cycleExpected.parent),
      ),
    ).toEqual({
      parentNodeId: cycleExpected.parent,
      index: BigInt(cycleExpected.locatedIndex),
    });

    const hidden = subject("hidden-tree");
    const hiddenExpected = fixture.expected.hiddenTree;
    expect(
      hidden.treePage({ parentNodeId: hiddenExpected.parent, numItems: 8, cursor: null }).page,
    ).toEqual([]);
    expect(
      hidden.treeLocate(
        hidden.position("tree", hiddenExpected.losingPosition, hiddenExpected.parent),
      ),
    ).toEqual({
      parentNodeId: hiddenExpected.parent,
      index: BigInt(hiddenExpected.locatedIndex),
    });
  });

  it("bounds pages and scopes cursors to one read, snapshot, and open handle", () => {
    const tree = subject("tree");
    expect(() =>
      tree.treePage({ parentNodeId: null, numItems: BINDING_MAX_PAGE_ITEMS + 1, cursor: null }),
    ).toThrow("1..64");
    expect(() =>
      tree.treePage({ parentNodeId: null, numItems: BINDING_MAX_PAGE_ITEMS, cursor: null }),
    ).not.toThrow();
    // The bound is a closed integer range, so both ends and the shape of the value are refused;
    // the guard existed but only its upper end was ever driven through a read.
    expect(() => tree.treePage({ parentNodeId: null, numItems: 0, cursor: null })).toThrow("1..64");
    expect(() => tree.treePage({ parentNodeId: null, numItems: -1, cursor: null })).toThrow(
      "1..64",
    );
    expect(() => tree.treePage({ parentNodeId: null, numItems: 1.5, cursor: null })).toThrow(
      "1..64",
    );
    expect(() => tree.treePage({ parentNodeId: null, numItems: Number.NaN, cursor: null })).toThrow(
      "1..64",
    );
    expect(() => tree.treePage({ parentNodeId: null, numItems: 1, cursor: null })).not.toThrow();
    expect(() =>
      tree.treePage({ parentNodeId: null, numItems: 1, cursor: "😀".repeat(64) }),
    ).toThrow("scope");
    expect(() =>
      tree.treePage({ parentNodeId: null, numItems: 1, cursor: "😀".repeat(65) }),
    ).toThrow(`${BINDING_MAX_CURSOR_BYTES}`);
    const first = tree.treePage({ parentNodeId: null, numItems: 1, cursor: null });
    expect(new TextEncoder().encode(first.continueCursor).byteLength).toBeLessThanOrEqual(
      BINDING_MAX_CURSOR_BYTES,
    );
    expect(() =>
      tree.treePage({
        parentNodeId: fixture.expected.tree.parent,
        numItems: 1,
        cursor: first.continueCursor,
      }),
    ).toThrow("scope");
    const reopened = tree.reopen();
    expect(() =>
      reopened.treePage({ parentNodeId: null, numItems: 1, cursor: first.continueCursor }),
    ).toThrow("scope");
    tree.invalidate();
    expect(() =>
      tree.treePage({ parentNodeId: null, numItems: 1, cursor: first.continueCursor }),
    ).toThrow("stale");
    const fresh = tree.treePage({ parentNodeId: null, numItems: 1, cursor: null });
    const continued = tree.treePage({
      parentNodeId: null,
      numItems: 1,
      cursor: fresh.continueCursor,
    });
    expect([...fresh.page, ...continued.page]).toEqual(fixture.expected.tree.roots);
    expect(continued).toMatchObject({ isDone: true, continueCursor: "" });
  });

  it("rejects wrong field, epoch, container, and identity kind at runtime", () => {
    const binding = subject("sequence");
    const peer = subject("sequence-peer");
    const valid = binding.position("sequence", "alice:2:0");
    expect(() => peer.sequenceLocate(valid)).toThrow("field");
    for (const candidate of [
      { ...valid, epoch: "2" },
      { ...valid, containerId: "other" },
      { ...valid, kind: "text" },
    ] as TestPosition[])
      expect(() => binding.sequenceLocate(candidate)).toThrow("field");
    const tree = subject("tree");
    expect(() => tree.treeCapture("unknown:1:0", 0n)).toThrow("unknown tree parent");
    expect(() => tree.treeLocate(tree.position("tree", null, "unknown:1:0"))).toThrow(
      "unknown tree parent",
    );
  });

  it("carries capture indexes and locate results across the whole u64 order-measure range", () => {
    const sequence = subject("sequence");
    const text = subject("text");
    const tree = subject("tree");
    const treeParent = fixture.expected.tree.parent;

    // A locate result is a bigint, not a number that happens to be small.
    expect(typeof sequence.sequenceLocate(sequence.position("sequence", null))).toBe("bigint");
    expect(typeof text.textLocate(text.position("text", null))).toBe("bigint");
    expect(typeof tree.treeLocate(tree.position("tree", null, treeParent)).index).toBe("bigint");

    // The law admits the u64 range, so an index past MAX_SAFE_INTEGER is a legal argument that
    // must be refused for being out of range. A number-typed surface could not express it at all,
    // and a Number()-narrowing guard would refuse it for the wrong reason or accept it wrongly.
    const beyondSafe = BigInt(Number.MAX_SAFE_INTEGER) + 1n;
    const u64Max = 2n ** 64n - 1n;
    for (const index of [beyondSafe, u64Max]) {
      expect(() => sequence.sequenceCapture(index)).toThrow(RangeError);
      expect(() => text.textCapture(index)).toThrow(RangeError);
      expect(() => tree.treeCapture(treeParent, index)).toThrow(RangeError);
    }

    // Two indexes that collide once narrowed through a double must stay distinguishable.
    const collidingPair = [beyondSafe, beyondSafe + 1n] as const;
    expect(Number(collidingPair[0])).toBe(Number(collidingPair[1]));
    expect(collidingPair[0]).not.toBe(collidingPair[1]);

    // Negative and non-integer inputs remain refused, and a bare number is not a bigint.
    expect(() => sequence.sequenceCapture(-1n)).toThrow(RangeError);
    expect(() => sequence.sequenceCapture(0 as unknown as bigint)).toThrow(RangeError);
  });

  it("returns active, dormant, and unknown dynamic-container results with provenance checks", () => {
    const binding = subject("container");
    const expected = fixture.expected.container;
    expect(
      binding.containerGet(binding.containerRef(expected.active.id, expected.active.kind)),
    ).toEqual({
      state: "active",
      id: expected.active.id,
      kind: expected.active.kind,
    });
    expect(
      binding.containerGet(binding.containerRef(expected.dormant.id, expected.dormant.kind)),
    ).toEqual({ state: "dormant" });
    expect(
      binding.containerGet(binding.containerRef(expected.unknown.id, expected.unknown.kind)),
    ).toBeNull();

    // The same fixture read at its prefix delivery, where the replacement has landed but the
    // control that undoes it has not. Both containers exist either way, so only reading the state
    // this delivery produces — rather than the whole scenario's — tells them apart, and the two
    // sources' active and dormant ids are exact inverses.
    const atPrefix = subject("prefix-container");
    const prefixExpected = fixture.expected.prefixContainer;
    expect(prefixExpected.active.id).toBe(expected.dormant.id);
    expect(prefixExpected.dormant.id).toBe(expected.active.id);
    expect(
      atPrefix.containerGet(
        atPrefix.containerRef(prefixExpected.active.id, prefixExpected.active.kind),
      ),
    ).toEqual({
      state: "active",
      id: prefixExpected.active.id,
      kind: prefixExpected.active.kind,
    });
    expect(
      atPrefix.containerGet(
        atPrefix.containerRef(prefixExpected.dormant.id, prefixExpected.dormant.kind),
      ),
    ).toEqual({ state: "dormant" });
    expect(() =>
      binding.containerGet({
        ...binding.containerRef(expected.active.id, expected.active.kind),
        field: "other",
      }),
    ).toThrow("another field");
    expect(() => binding.containerGet(binding.containerRef(expected.active.id, "map"))).toThrow(
      "kind mismatch",
    );
  });

  it("preserves semantic reads across reopen and rejects all work after close", () => {
    const binding = subject("text");
    const before = binding.textPage({ numItems: 8, cursor: null });
    const reopened = binding.reopen();
    expect(reopened.textPage({ numItems: 8, cursor: null })).toEqual(before);
    binding.close();
    expect(() => binding.textPage({ numItems: 1, cursor: null })).toThrow("closed");
    expect(() => binding.textCapture(0n)).toThrow("closed");
    expect(() => binding.reopen()).toThrow("closed");
  });
});

describe("binding v5 stable positions", () => {
  it("round-trips the exact copy-owned PositionToken vectors", () => {
    for (const vector of fixture.position.vectors) {
      const value = positionVectorValue(fixture.position, vector);
      const bytes = encodePositionTokenV1(value);
      expect(Buffer.from(bytes).toString("hex"), vector.name).toBe(vector.bytesHex);
      expect(decodePositionTokenV1(bytes), vector.name).toEqual(value);
      bytes.fill(0);
      expect(
        Buffer.from(
          encodePositionTokenV1(decodePositionTokenV1(Buffer.from(vector.bytesHex, "hex"))),
        ),
      ).toEqual(Buffer.from(vector.bytesHex, "hex"));
    }
  });

  it("captures both affinities at every empty and nonempty gap", () => {
    for (const length of fixture.position.gapLengths) {
      for (let gap = 0; gap <= length; gap += 1) {
        const left =
          gap === 0
            ? { type: "start" as const }
            : { type: "position" as const, idHex: fixture.position.operationA };
        const right =
          gap === length
            ? { type: "end" as const }
            : { type: "position" as const, idHex: fixture.position.operationB };
        expect(
          decodePositionTokenV1(
            encodePositionTokenV1({
              fieldLineageKeyHex: fixture.position.fieldLineageKeyHex,
              epoch: BigInt(fixture.position.epoch),
              container: { type: "root" },
              kind: "sequence",
              affinity: "left",
              anchor: left,
            }),
          ).affinity,
        ).toBe("left");
        expect(
          decodePositionTokenV1(
            encodePositionTokenV1({
              fieldLineageKeyHex: fixture.position.fieldLineageKeyHex,
              epoch: BigInt(fixture.position.epoch),
              container: { type: "root" },
              kind: "sequence",
              affinity: "right",
              anchor: right,
            }),
          ).affinity,
        ).toBe("right");
      }
    }
  });

  it("keeps hidden, retracted, losing, moved, and cycle-suppressed anchors at historical rank", () => {
    expect(
      fixture.position.historicalAnchors.map((anchor) => ({
        state: anchor.state,
        left: locateHistoricalAnchor({ affinity: "left", ...anchor }),
        right: locateHistoricalAnchor({ affinity: "right", ...anchor }),
      })),
    ).toEqual(
      fixture.position.historicalAnchors.map(({ state, left, right }) => ({ state, left, right })),
    );
    expect(fixture.position.persistence).toEqual(["checkpoint", "reopen", "futureSuffix"]);
  });

  it("resolves the same token twice against earlier ordinals", () => {
    const same = fixture.position.sameTokenTwice;
    const capturedLeft = fixture.position.operationA;
    const firstInserted = fixture.position.operationB;
    expect(resolveSameTokenTwice({ affinity: "left", capturedLeft, firstInserted })).toEqual(
      same.leftPredecessors.map((id) =>
        id === "operationA" ? capturedLeft : id === "operationB" ? firstInserted : id,
      ),
    );
    expect(resolveSameTokenTwice({ affinity: "right", capturedLeft, firstInserted })).toEqual(
      same.rightPredecessors.map((id) =>
        id === "operationA" ? capturedLeft : id === "operationB" ? firstInserted : id,
      ),
    );
  });

  it("starts bounded pages at a stable mid-document position with exact bigint indexes", () => {
    const viewport = fixture.position.viewport;
    const first = listViewportIndexes({
      visibleLength: BigInt(viewport.visibleLength),
      startIndex: BigInt(viewport.startIndex),
      numItems: viewport.pageItems,
    });
    expect(first.indexes.map(String)).toEqual(viewport.firstPageIndexes);
    expect(String(first.continuation)).toBe(viewport.continuationFirstIndex);
    expect(first.prefixItemsRead).toBe(viewport.prefixItemsRead);
    expect(
      listViewportIndexes({
        visibleLength: BigInt(viewport.exactIndexAboveJsSafe) + 1n,
        startIndex: BigInt(viewport.exactIndexAboveJsSafe),
        numItems: 1,
      }).indexes,
    ).toEqual([BigInt(viewport.exactIndexAboveJsSafe)]);
  });

  it("rejects malformed bytes and invalid scope combinations", () => {
    const valid = Buffer.from(fixture.position.vectors[0]!.bytesHex, "hex");
    const domainLength = new TextEncoder().encode("convex-crdt/position/v1\0").length;
    const containerOffset = domainLength + 32 + 8;
    const tree = Buffer.from(fixture.position.vectors[3]!.bytesHex, "hex");
    const treeParentOffset = containerOffset + 26 + 1;
    const mutation = (offset: number): Uint8Array =>
      Uint8Array.from(valid, (byte, index) => (index === offset ? 0xff : byte));
    const malformed = new Map<string, Uint8Array>([
      ["empty", new Uint8Array()],
      [
        "unsupportedVersion",
        Uint8Array.from(valid, (byte, index) => (index === 0 ? byte ^ 1 : byte)),
      ],
      ["unknownContainer", mutation(containerOffset)],
      ["unknownKind", mutation(containerOffset + 1)],
      ["unknownAffinity", mutation(containerOffset + 2)],
      ["unknownAnchor", mutation(containerOffset + 3)],
      [
        "unknownParent",
        Uint8Array.from(tree, (byte, index) => (index === treeParentOffset ? 0xff : byte)),
      ],
      ["trailingBytes", Uint8Array.from([...valid, 0])],
      ["oversized", new Uint8Array(161)],
      [
        "oldVariableLineage",
        Uint8Array.from([
          ...valid.subarray(0, domainLength),
          0,
          1,
          0x78,
          ...valid.subarray(domainLength + 32),
        ]),
      ],
    ]);
    for (const [name, bytes] of malformed) {
      expect(() => decodePositionTokenV1(bytes), name).toThrow();
    }
    const token = positionVectorValue(fixture.position, fixture.position.vectors[1]!);
    expect(() =>
      encodePositionTokenV1({
        ...token,
        kind: "text",
        anchor: { type: "position", idHex: fixture.position.operationB },
      }),
    ).toThrow("scalar anchor");
    expect(() =>
      encodePositionTokenV1({ ...token, affinity: "left", anchor: { type: "end" } }),
    ).toThrow();
    const scope = {
      fieldLineageKeyHex: token.fieldLineageKeyHex,
      epoch: token.epoch,
      container: token.container,
      kind: token.kind,
    } as const;
    expect(() => validatePositionScope(token, { ...scope, kind: "tree" })).toThrow();
    expect(() => validatePositionScope(token, { ...scope, kind: "text" })).toThrow();
    expect(() => validatePositionScope(token, { ...scope, container: { type: "root" } })).toThrow();
    expect(() =>
      validatePositionScope(token, { ...scope, fieldLineageKeyHex: "22".repeat(32) }),
    ).toThrow();
    expect(() => validatePositionScope(token, { ...scope, epoch: token.epoch + 1n })).toThrow();
    expect(() => validatePositionAnchor({ known: false, collected: false })).toThrow();
    expect(() => validatePositionAnchor({ known: true, collected: true })).toThrow();
    expect(() =>
      validatePositionAnchor({ known: true, collected: false, scalarOffset: 2, scalarCount: 2 }),
    ).toThrow();
    expect(() =>
      validatePositionAnchor({
        known: true,
        collected: false,
        encodedParent: "a",
        historicalParent: "b",
      }),
    ).toThrow();
    expect(() => validateCaptureGap(2, 3, "left")).toThrow();
    expect(() => validateCaptureGap(2, 1, "center")).toThrow();
    const covered = new Set([
      ...malformed.keys(),
      "wrongKind",
      "wrongSurface",
      "crossContainer",
      "crossLineage",
      "crossEpoch",
      "unknownAnchorIdentity",
      "collectedAnchor",
      "scalarOutOfRange",
      "wrongTreeParent",
      "invalidCaptureIndex",
      "invalidCaptureAffinity",
    ]);
    expect(covered).toEqual(new Set(fixture.position.invalidCases));
  });
});

describe("binding v5 durable group identity", () => {
  it("round-trips exact copy-owned CCGI/v1 bytes across clone and reopen", () => {
    const group = fixture.groupToken;
    expect(group.publicProperties).toEqual(["bytes", "key"]);
    const value = {
      fieldLineageKeyHex: group.fieldLineageKeyHex,
      epoch: BigInt(group.sourceEpoch),
      rawGroupIdHex: group.rawGroupIdHex,
    } as const;
    expect(Buffer.from(encodeGroupTokenV1(value)).toString("hex")).toBe(group.sourceBytesHex);
    expect(groupTokenKey(encodeGroupTokenV1(value))).toBe(group.sourceKey);
    const returned = encodeGroupTokenV1(value);
    const persisted = structuredClone(returned);
    returned.fill(0);
    expect(decodeGroupTokenV1(persisted)).toEqual(value);
    const wrapper = wrapIdentityToken("cg1", persisted);
    const clonedWrapper = structuredClone(wrapper);
    expect(Object.keys(clonedWrapper).sort()).toEqual(group.publicProperties);
    expect(clonedWrapper.key).toBe(group.sourceKey);
    expect(Buffer.from(copyIdentityWrapperBytes(clonedWrapper)).toString("hex")).toBe(
      group.sourceBytesHex,
    );
    validateGroupToken(decodeGroupTokenV1(persisted), value, new Set([group.rawGroupIdHex]));
  });

  it("rejects forged, cross-scope, and stale wrappers but freshly scopes restored reads", () => {
    const group = fixture.groupToken;
    const source = decodeGroupTokenV1(Buffer.from(group.sourceBytesHex, "hex"));
    expect(() =>
      validateGroupToken(
        source,
        { fieldLineageKeyHex: group.otherLineageKeyHex, epoch: source.epoch },
        new Set([group.rawGroupIdHex]),
      ),
    ).toThrow(group.expected.crossScope);
    expect(() =>
      validateGroupToken(
        { ...source, rawGroupIdHex: group.unknownGroupIdHex },
        source,
        new Set([group.rawGroupIdHex]),
      ),
    ).toThrow(group.expected.forged);
    expect(() =>
      validateGroupToken(
        source,
        { fieldLineageKeyHex: group.fieldLineageKeyHex, epoch: BigInt(group.restoredEpoch) },
        new Set([group.rawGroupIdHex]),
      ),
    ).toThrow(group.expected.staleAfterRestore);

    const restored = {
      fieldLineageKeyHex: group.fieldLineageKeyHex,
      epoch: BigInt(group.restoredEpoch),
      rawGroupIdHex: group.rawGroupIdHex,
    } as const;
    expect(Buffer.from(encodeGroupTokenV1(restored)).toString("hex")).toBe(group.restoredBytesHex);
    expect(groupTokenKey(encodeGroupTokenV1(restored))).toBe(group.restoredKey);
    validateGroupToken(restored, restored, new Set([group.rawGroupIdHex]));
    expect(group.restoredUses.map(({ kind }) => kind)).toEqual(group.restoredIdentityKinds);
    for (const restoredUse of group.restoredUses) {
      const wrapper = wrapRestoredIdentity({
        fieldLineageKeyHex: group.fieldLineageKeyHex,
        epoch: BigInt(group.restoredEpoch),
        rawIdentityHex: restoredUse.rawIdentityHex,
        knownInRestoredState: true,
      });
      expect(
        useRestoredIdentity(wrapper, {
          kind: restoredUse.kind,
          action: restoredUse.action,
          fieldLineageKeyHex: group.fieldLineageKeyHex,
          epoch: BigInt(group.restoredEpoch),
          currentRawIdentityHexes: new Set([restoredUse.rawIdentityHex]),
        }),
      ).toBe(restoredUse.expected);
    }
  });

  it("rejects malformed CCGI bytes", () => {
    const valid = Buffer.from(fixture.groupToken.sourceBytesHex, "hex");
    expect(() => decodeGroupTokenV1(valid.subarray(1))).toThrow("width");
    expect(() => decodeGroupTokenV1(Uint8Array.from(valid, (b, i) => (i === 4 ? 2 : b)))).toThrow(
      "version",
    );
    const zeroActor = valid.slice();
    zeroActor.fill(0, 45, 61);
    expect(() => decodeGroupTokenV1(zeroActor)).toThrow("zero actor");
  });
});

describe("binding v5 scoped causal identity wrappers", () => {
  it("round-trips every exact CCII/v1 kind with a canonical immutable key", () => {
    const identity = fixture.identityToken;
    expect(identity.publicProperties).toEqual(["bytes", "key"]);
    for (const vector of identity.vectors) {
      const value = {
        kind: vector.kind,
        fieldLineageKeyHex: identity.fieldLineageKeyHex,
        epoch: BigInt(identity.sourceEpoch),
        rawIdentityHex: identity.rawIdentityHex,
      } as const;
      const encoded = encodeIdentityTokenV1(value);
      expect(Buffer.from(encoded).toString("hex"), vector.kind).toBe(vector.bytesHex);
      expect(identityTokenKey(encoded), vector.kind).toBe(vector.key);
      const persisted = structuredClone(encoded);
      encoded.fill(0);
      expect(decodeIdentityTokenV1(persisted)).toEqual(value);
      const wrapper = wrapIdentityToken("ci1", persisted);
      const clonedWrapper = structuredClone(wrapper);
      expect(Object.keys(clonedWrapper).sort()).toEqual(identity.publicProperties);
      expect(clonedWrapper.key).toBe(vector.key);
      expect(Buffer.from(copyIdentityWrapperBytes(clonedWrapper)).toString("hex")).toBe(
        vector.bytesHex,
      );
      validateIdentityToken(value, value, new Set([identity.rawIdentityHex]));
    }
    const sourceOperation = Buffer.from(identity.vectors[0]!.bytesHex, "hex");
    expect(scalarIdentityKey(sourceOperation, identity.scalarOffset).startsWith("cs1_")).toBe(true);
  });

  it("rejects forged, wrong-kind, cross-scope, and stale wrappers then rewraps restored ids", () => {
    const identity = fixture.identityToken;
    const source = decodeIdentityTokenV1(Buffer.from(identity.vectors[0]!.bytesHex, "hex"));
    const known = new Set([identity.rawIdentityHex]);
    expect(() =>
      validateIdentityToken(
        source,
        { ...source, fieldLineageKeyHex: identity.otherLineageKeyHex },
        known,
      ),
    ).toThrow(identity.expected.crossScope);
    expect(() => validateIdentityToken(source, { ...source, kind: "element" }, known)).toThrow(
      identity.expected.wrongKind,
    );
    expect(() =>
      validateIdentityToken(
        { ...source, rawIdentityHex: identity.unknownIdentityHex },
        source,
        known,
      ),
    ).toThrow(identity.expected.forged);
    expect(() =>
      validateIdentityToken(source, { ...source, epoch: BigInt(identity.restoredEpoch) }, known),
    ).toThrow(identity.expected.staleAfterRestore);
    const restored = decodeIdentityTokenV1(Buffer.from(identity.restoredOperationBytesHex, "hex"));
    expect(identityTokenKey(encodeIdentityTokenV1(restored))).toBe(identity.restoredOperationKey);
    validateIdentityToken(restored, restored, known);
    expect(
      Buffer.from(
        scalarIdentityBytes(encodeIdentityTokenV1(restored), identity.scalarOffset),
      ).toString("hex"),
    ).toBe(identity.scalarBytesHex);
    expect(scalarIdentityKey(encodeIdentityTokenV1(restored), identity.scalarOffset)).toBe(
      identity.scalarKey,
    );
  });

  it("derives canonical PositionToken keys from exact copy-owned bytes", () => {
    for (const vector of fixture.position.vectors)
      expect(positionTokenKey(Buffer.from(vector.bytesHex, "hex"))).toBe(vector.key);
  });
});

describe("binding v5 deterministic unordered-container list order", () => {
  it("derives set/map routes and raw UTF-8 mark-key pages across reopen", () => {
    const expected = {
      set: fixture.listOrder.set.expectedPages,
      map: fixture.listOrder.map.expectedPages,
      textMark: fixture.listOrder.textMark.expectedPages,
    };
    expect(deriveDeterministicListPages(fixture.listOrder)).toEqual(expected);
    expect(deriveDeterministicListPages(structuredClone(fixture.listOrder))).toEqual(expected);
    expect(deriveDeterministicListPages(fixture.listOrder, "javascriptUtf16")).not.toEqual(
      expected,
    );
    expect(deriveDeterministicListPages(fixture.listOrder, "insertionOrder")).not.toEqual(expected);
  });

  it("binds continuation cursors to the exact list selector", () => {
    expect(() => validateListContinuationSelector("set:root", "map:root")).toThrow(
      "cursorSelectorMismatch",
    );
    expect(() =>
      validateListContinuationSelector("set:root", "map:root", "cursorWithoutSelector"),
    ).not.toThrow();
  });
});

describe("binding v5 encoded page byte bound", () => {
  it("derives exact and shortened pages from actual encoded item bytes", () => {
    const page = fixture.pageEncoding;
    for (const testCase of page.cases) {
      expect(buildEncodedReadPage(testCase, page.maximumBytes), testCase.name).toEqual({
        items: testCase.expectedItems,
        bytes: testCase.expectedBytes,
        continuation: testCase.continuation,
        overfullWrite: false,
      });
    }
  });

  it("kills item-only and post-write overfull page algorithms", () => {
    const page = fixture.pageEncoding;
    const oneOver = page.cases.find(({ name }) => name === "oneOver")!;
    const itemOnly = buildEncodedReadPage(oneOver, page.maximumBytes, "itemCountOnly");
    expect(itemOnly.bytes).toBeGreaterThan(page.maximumBytes);
    const postWrite = buildEncodedReadPage(oneOver, page.maximumBytes, "postWriteOverfull");
    expect(postWrite.overfullWrite).toBe(true);
    expect(postWrite.bytes).toBeGreaterThan(page.maximumBytes);
  });

  it("counts and splits text pages by Unicode scalar rather than UTF-16", () => {
    const source = fixture.pageEncoding.textRun;
    const result = splitTextReadPage(source.text, source.pageScalars);
    expect(result.scalars).toBe(source.expectedScalars);
    expect(result.utf8Bytes).toBe(source.expectedUtf8Bytes);
    expect(result.continuation).toBe(source.continuation);
  });
});

describe("binding v5 materialized change journal", () => {
  const cursorScope = {
    fieldLineage: fixture.change.fieldLineage,
    replicaIdHex: fixture.change.replicaId,
    cursorKeyHex: fixture.change.cursorKey,
  };

  it("round-trips exact sealed CCCH cursors", () => {
    for (const vector of fixture.change.cursorVectors) {
      const value = {
        phase: vector.phase,
        version: BigInt(vector.version),
        ordinal: vector.ordinal,
        materializedKeyHex: vector.materializedKey,
      } as const;
      expect(encodeChangeCursorV1(cursorScope, value), vector.name).toBe(vector.cursor);
      expect(decodeChangeCursorV1(cursorScope, vector.cursor), vector.name).toEqual(value);
    }
  });

  it("rejects malformed, oversized, cross-replica, and cross-lineage cursors", () => {
    const valid = fixture.change.cursorVectors[0]!.cursor;
    expect(() => decodeChangeCursorV1(cursorScope, `${valid}=`)).toThrow("base64url");
    expect(() => decodeChangeCursorV1(cursorScope, `${valid}A`)).toThrow();
    expect(() => decodeChangeCursorV1(cursorScope, "A".repeat(257))).toThrow("too long");
    expect(() =>
      decodeChangeCursorV1({ ...cursorScope, replicaIdHex: "55".repeat(16) }, valid),
    ).toThrow("replica differs");
    expect(() =>
      decodeChangeCursorV1({ ...cursorScope, fieldLineage: "another-lineage" }, valid),
    ).toThrow("lineage differs");
  });

  it("derives every origin and per-kind state-setting after-image from actions", () => {
    const changes = fixture.change.actions.flatMap((action, index) =>
      deriveMaterializedChanges(action, BigInt(index + 1)),
    );
    expect(new Set(changes.map(({ type }) => type))).toEqual(
      new Set([
        "register",
        "count",
        "set",
        "map",
        "sequence",
        "text",
        "textMark",
        "tree",
        "container",
        "reset",
      ]),
    );
    expect(new Set(changes.map(({ origin }) => origin.type))).toEqual(
      new Set(["authoring", "import", "recovery", "restore"]),
    );
    expect(
      changes.filter(({ version }) => version === 9n).map(({ type, isLast }) => ({ type, isLast })),
    ).toEqual([
      { type: "text", isLast: false },
      { type: "textMark", isLast: true },
    ]);
    expect(changes.every(({ owners }) => owners.length > 0)).toBe(true);
    expect(deriveMaterializedChanges(fixture.change.actions[1]!, 2n)).toEqual([]);
  });

  it("enforces owner depth, reset thresholds, and derived retention exactly", () => {
    expect(fixture.change.limits.ownerDepth).toBe(numberMaximum("dynamicContainerOwnerDepth"));
    expect(
      fixture.change.ownerDepthCases.map(({ depth }) => {
        try {
          const owners = deriveOwnerPath(depth, fixture.change.limits.ownerDepth);
          expect(owners).toHaveLength(depth + 1);
          return "accepted";
        } catch {
          return "limitExceeded";
        }
      }),
    ).toEqual(fixture.change.ownerDepthCases.map(({ outcome }) => outcome));
    const { actors } = fixture.change.itemEncoding;
    const { limits } = fixture.change;
    expect(
      fixture.change.overflowCases.map((testCase) => {
        const items =
          testCase.totalBytes === undefined
            ? Array.from({ length: testCase.count! }, () => smallChangeItem())
            : changeItemsTotaling(testCase.totalBytes, actors);
        const bytes = measureChangeVersion(items, actors);
        if (testCase.totalBytes === undefined) {
          expect(items).toHaveLength(testCase.count!);
          expect(bytes).toBeLessThanOrEqual(limits.versionBytes);
        } else {
          expect(bytes).toBe(testCase.totalBytes);
          expect(items.length).toBeLessThanOrEqual(limits.versionItems);
        }
        return changeOverflowDisposition(items, actors, limits);
      }),
    ).toEqual(fixture.change.overflowCases.map(({ outcome }) => outcome));
    expect(
      fixture.change.retentionCases.map((testCase) => {
        const versions: (readonly ReturnType<typeof smallChangeItem>[])[] = [];
        if (testCase.totalBytes === undefined) {
          for (let index = 0; index < testCase.versions; index += 1) {
            versions.push([smallChangeItem()]);
          }
        } else {
          const smallBytes = measureChangeVersion([smallChangeItem()], actors);
          let remaining = testCase.totalBytes;
          for (let index = 0; index < testCase.versions - 1; index += 1) {
            versions.push([smallChangeItem()]);
            remaining -= smallBytes;
          }
          versions.push(changeItemsTotaling(remaining, actors));
          expect(
            versions.reduce((total, version) => total + measureChangeVersion(version, actors), 0),
          ).toBe(testCase.totalBytes);
        }
        expect(versions).toHaveLength(testCase.versions);
        return changeRetentionFloor({ versions, actors, limits }).toString();
      }),
    ).toEqual(fixture.change.retentionCases.map(({ floor }) => floor));
    const dynamic = deriveMaterializedChanges(fixture.change.actions[14]!, 15n)[0]!;
    expect(dynamic.container.ref).toBe("alice:8:0");
    expect(dynamic.owners.map(({ ref }) => ref)).toEqual([null, "own:1:0", "own:2:0"]);
  });

  it("encodes every change type to its golden ChangeItem bytes", () => {
    const { actors, vectors } = fixture.change.itemEncoding;
    expect(vectors.map(({ item }) => item.type)).toEqual([
      "reset",
      "register",
      "count",
      "set",
      "map",
      "sequence",
      "text",
      "textMark",
      "tree",
      "container",
    ]);
    for (const vector of vectors) {
      const bytes = encodeChangeItem(vector.item, actors);
      expect(Buffer.from(bytes).toString("hex")).toBe(vector.bytesHex);
      expect(bytes).toHaveLength(vector.byteLength);
      expect(vector.bytesHex).toHaveLength(vector.byteLength * 2);
    }
    const astral = vectors.find(({ name }) => name === "text-astral-runs")!;
    expect(astral).toBeDefined();
    const astralRun = (astral.item as { values: readonly { text: string }[] }).values[0]!;
    expect(astralRun.text.length).toBeGreaterThan([...astralRun.text].length);
    const deep = vectors.find(({ name }) => name === "container-owner-depth-64")!;
    expect(deep.item.owners).toHaveLength(65);
    for (const vector of [astral, deep]) {
      const proxy = JSON.stringify(vector.item);
      expect(new TextEncoder().encode(proxy).length).not.toBe(vector.byteLength);
      expect(proxy.length).not.toBe(vector.byteLength);
    }
    const derived = fixture.change.actions.flatMap((action, index) =>
      deriveMaterializedChanges(action, BigInt(index + 1)).map(changeItemFromDerived),
    );
    expect(derived.length).toBeGreaterThan(0);
    expect(measureChangeVersion(derived, actors)).toBeGreaterThan(0);
  });

  it("coalesces notifications and settles the author result before the callback", () => {
    const journal = new TestChangeJournal();
    const order: string[] = [];
    const unsubscribe = journal.subscribe(() => order.push("callback"));
    const first = fixture.change.actions[0]!;
    const second = fixture.change.actions[2]!;
    order.push(`result:${journal.author(first)}`);
    journal.author(second);
    expect(order).toEqual(["result:alice:1"]);
    journal.deliverCallbacks();
    expect(order).toEqual(["result:alice:1", "callback"]);
    unsubscribe();
    unsubscribe();
    journal.author(fixture.change.actions[3]!);
    journal.deliverCallbacks();
    expect(order).toEqual(["result:alice:1", "callback"]);
  });

  it("proves a finite baseline high-water and bounded pages under continuous writes", () => {
    const { writesDuringScan, pageItems } = fixture.change.baseline;
    const feed = new TestChangeMvcc(fixture.change);
    const cache = new Map<string, string>();
    const first = feed.list(null, pageItems);
    expect(feed.list(null, pageItems)).toEqual(first);
    consumeMvccChanges(cache, first.page);
    feed.write("0001", "updated");
    feed.write("0002", null);
    feed.write("ff00", "new-a");
    feed.write("ff01", "new-b");
    expect(writesDuringScan).toBe(4);
    let cursor = first.continueCursor;
    let pages = 1;
    while (decodeChangeCursorV1(cursorScope, cursor).phase === "baseline") {
      const page = feed.list(cursor, pageItems);
      expect(feed.list(cursor, pageItems)).toEqual(page);
      consumeMvccChanges(cache, page.page);
      cursor = page.continueCursor;
      pages += 1;
    }
    const suffix = feed.list(cursor, pageItems);
    consumeMvccChanges(cache, suffix.page);
    expect(suffix.page).toHaveLength(writesDuringScan);
    expect(Object.fromEntries(cache)).toEqual(feed.direct());
    expect(pages).toBe(3);
    const stale = first.continueCursor;
    feed.trim(8n);
    expect(feed.list(stale, pageItems).page[0]?.type).toBe("reset");
    expect(pageItems).toBeLessThanOrEqual(fixture.change.limits.pageItems);
    expect(fixture.change.lifecycle).toEqual([
      "coalesced",
      "unsubscribed",
      "suspended",
      "reopen",
      "restore",
    ]);
  });
});

describe("candidate test-only binding recovery", () => {
  it("publishes committed state before callbacks and isolates listener exceptions", () => {
    const recovery = new TestBindingRecoverySubject(fixture.recovery.field, fixture.recovery.epoch);
    const trace: string[] = [];
    recovery.subscribeValue(() => {
      trace.push(`value:${recovery.status().dirty}`);
      throw new Error("listener");
    });
    recovery.subscribeStatus((status) => trace.push(`status:${status.dirty}`));
    expect(trace).toContain("status:false");
    expect(() => recovery.author(fixture.recovery.groups[0]!)).not.toThrow();
    expect(trace).toContain("value:true");
    expect(trace).toContain("status:true");
    const detached: string[] = [];
    const unsubscribe = recovery.subscribeStatus((status) => detached.push(status.lifecycle));
    unsubscribe();
    unsubscribe();
    recovery.author(fixture.recovery.groups[1]!);
    expect(detached).toEqual(["ready"]);
  });

  it("closes and detaches even when its local durability fence rejects", () => {
    const recovery = new TestBindingRecoverySubject(fixture.recovery.field, fixture.recovery.epoch);
    const lifecycles: string[] = [];
    recovery.subscribeStatus((status) => lifecycles.push(status.lifecycle));
    recovery.author(fixture.recovery.groups[0]!);
    const fence = recovery.flushFence();
    recovery.author(fixture.recovery.groups[1]!);
    expect(() => recovery.flushComplete(fence)).not.toThrow();
    expect(recovery.status().dirty).toBe(true);
    recovery.injectLocalWriteFailure(fixture.recovery.localWriteCause);
    expect(() => recovery.close()).toThrow("local commit failed");
    expect(recovery.status()).toMatchObject({
      lifecycle: "closed",
      dirty: true,
      error: fixture.recovery.localWriteCause,
    });
    expect(lifecycles.at(-1)).toBe("closed");
    expect(lifecycles.filter((lifecycle) => lifecycle === "closed")).toHaveLength(1);
    expect(() => recovery.flushFence()).toThrow("closed");
    const eventsAfterFailure = lifecycles.length;
    recovery.close();
    expect(lifecycles).toHaveLength(eventsAfterFailure);

    const reopened = recovery.reopen();
    expect(reopened.status()).toMatchObject({
      lifecycle: "ready",
      dirty: true,
      error: fixture.recovery.localWriteCause,
    });
    expect(() => reopened.flushComplete(reopened.flushFence())).not.toThrow();
    expect(reopened.status()).toMatchObject({ lifecycle: "ready", dirty: true, error: null });
  });

  it("reoffers transient groups with exact identities and bytes", () => {
    const recovery = new TestBindingRecoverySubject(fixture.recovery.field, fixture.recovery.epoch);
    recovery.author(fixture.recovery.groups[0]!);
    recovery.author(fixture.recovery.groups[1]!);
    recovery.injectTransient("local:1", fixture.recovery.transientCause);
    expect(recovery.status()).toMatchObject({
      dirty: true,
      error: fixture.recovery.transientCause,
      refused: 0,
    });
    expect(Object.isFrozen(recovery.status())).toBe(true);
    const reopened = recovery.reopen();
    expect(reopened.status().error).toEqual(fixture.recovery.transientCause);
    reopened.injectWritable();
    expect(reopened.takeReoffers()).toEqual(fixture.recovery.groups.slice(0, 2));
    expect(reopened.status()).toMatchObject({ dirty: true, error: null, refused: 0 });
  });

  it("bounds copied causes by Unicode scalar count", () => {
    const recovery = new TestBindingRecoverySubject(fixture.recovery.field, fixture.recovery.epoch);
    recovery.author(fixture.recovery.groups[0]!);
    recovery.injectTransient("local:1", { message: "😀".repeat(513) });
    expect(Array.from(recovery.status().error!.message)).toHaveLength(512);
    expect(recovery.status().error!.message).toBe("😀".repeat(512));
  });

  it("keeps closed group dispositions distinct from bounded diagnostic causes", () => {
    for (const code of fixture.recovery.terminalCodeSamples) {
      const recovery = new TestBindingRecoverySubject(
        fixture.recovery.field,
        fixture.recovery.epoch,
      );
      recovery.author(fixture.recovery.groups[0]!);
      recovery.injectTerminal("local:1", code, fixture.recovery.terminalCause);
      expect(recovery.refusalGet(recovery.groupId("local:1"))).toEqual({
        id: "local:1",
        code,
        cause: fixture.recovery.terminalCause,
      });
    }
  });

  it("blocks authoring until generic refusal removal clears retained refusals", () => {
    const recovery = new TestBindingRecoverySubject(fixture.recovery.field, fixture.recovery.epoch);
    recovery.author(fixture.recovery.groups[0]!);
    recovery.injectTerminal(
      "local:1",
      fixture.recovery.terminalCodeSamples[1]!,
      fixture.recovery.terminalCause,
    );
    recovery.injectWritable();
    expect(recovery.status().refused).toBe(1);
    expect(recovery.takeReoffers()).toEqual([]);
    const next = { id: "local:5", dependencies: [], bytes: "Cg==", value: "E" };
    expect(() => recovery.author(next)).toThrow("refusals");
    expect(recovery.refusalRemove(recovery.groupId("local:1"))).toBe(true);
    expect(recovery.refusalRemove(recovery.groupId("local:1"))).toBe(false);
    expect(() =>
      recovery.author({
        id: "local:6",
        dependencies: ["local:1"],
        bytes: "DA==",
        value: "F",
      }),
    ).toThrow("unknown dependency");
    expect(() => recovery.author(next)).not.toThrow();
  });

  it("orders causally incomparable refusals by descending group id, not by authoring order", () => {
    const { groups, terminalIds, expected } = fixture.recovery.incomparableOrder;
    const recovery = new TestBindingRecoverySubject(fixture.recovery.field, fixture.recovery.epoch);
    for (const group of groups) recovery.author(group);
    for (const id of terminalIds)
      recovery.injectTerminal(
        id,
        fixture.recovery.terminalCodeSamples[0]!,
        fixture.recovery.terminalCause,
      );

    expect(recovery.status()).toMatchObject({ refused: groups.length });
    expect(recovery.refusalList().map(({ id }) => id)).toEqual(expected);

    // Every refusal still precedes the one it depends on, so the byte ordering never overrides
    // the causal constraint that makes reverse-causal removal possible at all.
    const position = new Map(expected.map((id, index) => [id, index]));
    for (const group of groups)
      for (const dependency of group.dependencies)
        expect(position.get(group.id)!).toBeLessThan(position.get(dependency)!);

    // The listed order is removable front-to-back; that is what an application relies on.
    for (const id of expected) expect(recovery.refusalRemove(recovery.groupId(id))).toBe(true);
    expect(recovery.status()).toMatchObject({ refused: 0 });
  });

  it("cascades terminal refusal, keeps status facts orthogonal, and removes reverse-causally", () => {
    const recovery = new TestBindingRecoverySubject(fixture.recovery.field, fixture.recovery.epoch);
    for (const group of fixture.recovery.groups) recovery.author(group);
    recovery.injectTransient("local:1", fixture.recovery.transientCause);
    recovery.injectTerminal(
      "local:1",
      fixture.recovery.terminalCodeSamples[0]!,
      fixture.recovery.terminalCause,
    );
    recovery.injectTransient("local:4", fixture.recovery.transientCause);
    expect(recovery.status()).toMatchObject({
      dirty: true,
      error: fixture.recovery.transientCause,
      refused: 3,
      lifecycle: "ready",
    });
    expect(recovery.materialized()).toEqual(fixture.recovery.materialized);
    const removing = recovery.reopen();
    recovery.close();
    expect(recovery.status()).toMatchObject({
      dirty: true,
      error: fixture.recovery.transientCause,
      refused: 3,
      lifecycle: "closed",
    });
    expect(removing.refusalList().map(({ id }) => id)).toEqual(fixture.recovery.refusalOrder);
    const refusalFirst = removing.refusalPage({ numItems: 1, cursor: null });
    const refusalSecond = removing.refusalPage({
      numItems: 1,
      cursor: refusalFirst.continueCursor,
    });
    expect([...refusalFirst.page, ...refusalSecond.page].map(({ id }) => id)).toEqual(
      fixture.recovery.refusalOrder.slice(0, 2),
    );
    expect(removing.refusalGet(removing.groupId("local:1"))).toEqual({
      id: "local:1",
      code: "limitExceeded",
      cause: fixture.recovery.terminalCause,
    });
    expect(removing.refusalGet(removing.groupId("local:2"))?.code).toBe("dependencyRejected");
    expect(Object.isFrozen(removing.refusalGet(removing.groupId("local:1")))).toBe(true);
    expect(Object.isFrozen(removing.refusalGet(removing.groupId("local:1"))!.cause)).toBe(true);
    expect(removing.refusalGet(removing.groupId("local:4"))).toBeNull();
    const other = new TestBindingRecoverySubject("other-field", fixture.recovery.epoch);
    expect(() => removing.refusalGet(other.groupId("local:1"))).toThrow("another field");
    expect(() => removing.refusalRemove(removing.groupId("local:1"))).toThrow("descendants");
    expect(() =>
      removing.author({ id: "local:5", dependencies: [], bytes: "Cg==", value: "E" }),
    ).toThrow("refusals");
    const expectedViews = [["A", "B", "D"], ["A", "D"], ["D"]];
    fixture.recovery.refusalOrder.forEach((id, index) => {
      expect(removing.refusalRemove(removing.groupId(id))).toBe(true);
      expect(removing.materialized()).toEqual(expectedViews[index]);
      if (index === 0)
        expect(() =>
          removing.refusalPage({ numItems: 1, cursor: refusalFirst.continueCursor }),
        ).toThrow("stale");
    });
    expect(removing.status()).toMatchObject({
      dirty: true,
      error: fixture.recovery.transientCause,
      refused: 0,
    });
  });

  it("retains recovery facts across reopen and rejects post-close operations", () => {
    const recovery = new TestBindingRecoverySubject(fixture.recovery.field, fixture.recovery.epoch);
    recovery.author(fixture.recovery.groups[0]!);
    recovery.injectTransient("local:1", fixture.recovery.transientCause);
    const reopened = recovery.reopen();
    expect(reopened.status()).toMatchObject({
      dirty: true,
      error: fixture.recovery.transientCause,
      refused: 0,
    });
    recovery.close();
    expect(recovery.status().lifecycle).toBe("closed");
    expect(() => recovery.author(fixture.recovery.groups[1]!)).toThrow("closed");
    expect(() => recovery.flushFence()).toThrow("closed");
    expect(() => recovery.injectWritable()).toThrow("closed");
    expect(() => recovery.refusalList()).toThrow("closed");
    expect(() => recovery.refusalGet(recovery.groupId("local:1"))).toThrow("closed");
    expect(() => recovery.subscribeValue(() => {})).toThrow("closed");
    const observed: string[] = [];
    recovery.subscribeStatus((status) => observed.push(status.lifecycle));
    expect(observed).toEqual(["closed"]);
  });
});

describe("lowest-level durable writer identity", () => {
  it("strictly decodes the internal writer fixture", () => {
    const unknown = structuredClone(writerIdentityInput) as Record<string, unknown>;
    unknown.actorId = "caller-selected";
    expect(() => parseWriterIdentityFixture(unknown)).toThrow("actorId is not allowed");
    const forgedOperation = structuredClone(writerIdentityInput) as any;
    forgedOperation.expected.visibility.operationId = "forged:1:0";
    expect(() => parseWriterIdentityFixture(forgedOperation)).toThrow(
      "operationId must belong to its group",
    );
    const duplicateBoundary = structuredClone(writerIdentityInput) as any;
    duplicateBoundary.crashOutcomes[1].boundary = duplicateBoundary.crashOutcomes[0].boundary;
    expect(() => parseWriterIdentityFixture(duplicateBoundary)).toThrow(
      "must cover every boundary exactly once",
    );
    const swappedState = structuredClone(writerIdentityInput) as any;
    swappedState.crashOutcomes[0].state = "writer";
    expect(() => parseWriterIdentityFixture(swappedState)).toThrow("state mapping is invalid");
    const wrongDrawLimit = structuredClone(writerIdentityInput) as any;
    wrongDrawLimit.entropy.drawLimit = 15;
    expect(() => parseWriterIdentityFixture(wrongDrawLimit)).toThrow(
      "entropy retry contract is invalid",
    );
    const badRecordChecksum = structuredClone(writerIdentityInput) as any;
    badRecordChecksum.expected.writerRecord.initial.checksum = "00000000";
    expect(() => parseWriterIdentityFixture(badRecordChecksum)).toThrow(
      "not canonical writer record bytes",
    );
    const badClaims = structuredClone(writerIdentityInput) as any;
    badClaims.candidateClaims = [...badClaims.candidateClaims].reverse();
    expect(() => parseWriterIdentityFixture(badClaims)).toThrow("candidateClaims are invalid");
    const badEnvelopeSha = structuredClone(writerIdentityInput) as any;
    badEnvelopeSha.expected.envelope.sha256 = "0".repeat(64);
    expect(() => parseWriterIdentityFixture(badEnvelopeSha)).toThrow(
      "expected envelope is invalid",
    );
    const uppercaseRecord = structuredClone(writerIdentityInput) as any;
    uppercaseRecord.expected.writerRecord.exhausted.bytesHex =
      uppercaseRecord.expected.writerRecord.exhausted.bytesHex.toUpperCase();
    expect(() => parseWriterIdentityFixture(uppercaseRecord)).toThrow(
      "not canonical writer record bytes",
    );
    const noncanonicalRestore = structuredClone(writerIdentityInput) as any;
    noncanonicalRestore.expected.restoredEpoch = "08";
    expect(() => parseWriterIdentityFixture(noncanonicalRestore)).toThrow("canonical u64");
    const manifest = JSON.parse(readFileSync(new URL("manifest.json", protocol), "utf8")) as {
      binding: { path: string; sha256: string }[];
    };
    const entry = manifest.binding.find(
      (candidate: { path: string }) => candidate.path === "binding/writer-identity.json",
    );
    expect(
      createHash("sha256")
        .update(readFileSync(new URL("binding/writer-identity.json", protocol)))
        .digest("hex"),
    ).toBe(entry!.sha256);
  });

  it("reserves counter zero, reloads the same actor, and isolates a concurrent writer", () => {
    const store = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
      writerIdentity.entropy.zeroActor,
      writerIdentity.entropy.primaryActor,
      writerIdentity.entropy.concurrentActor,
    ]);
    const primary = store.open();
    expect(Object.keys(primary)).not.toContain("writerKey");
    expect("writerKey" in primary).toBe(false);
    expect(() => store.openSameWriter(primary)).toThrow(
      writerIdentity.expected.errors.exclusiveWriter,
    );
    const foreignStore = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
      writerIdentity.entropy.concurrentActor,
    ]);
    expect(() => foreignStore.openSameWriter(primary)).toThrow(
      "writer handle belongs to another store",
    );
    const foreignEpoch = new TestWriterIdentityStore(writerIdentity.field, "8", [
      writerIdentity.entropy.restoredActor,
    ]);
    expect(() => foreignEpoch.openSameWriter(primary)).toThrow(
      "writer handle belongs to another store",
    );
    const ordinary = primary.authorOrdinary();
    expect(ordinary).toEqual(writerIdentity.expected.ordinary);
    primary.close();
    expect(() => primary.authorOrdinary()).toThrow("closed");

    const reloadedStore = store.reopen();
    const reopened = reloadedStore.open();
    const visibility = reopened.groupVisibilityAssign(ordinary.id, false);
    expect(visibility).toEqual(writerIdentity.expected.visibility);

    const concurrent = reloadedStore.open();
    const concurrentOrdinary = concurrent.authorOrdinary();
    expect(concurrentOrdinary).toEqual(writerIdentity.expected.concurrent);
    expect(concurrentOrdinary.id.split(":")[0]).not.toBe(ordinary.id.split(":")[0]);
    expect(() => concurrent.groupVisibilityAssign(ordinary.id, false)).toThrow(
      writerIdentity.expected.errors.foreignTarget,
    );
  });

  it("deterministically reacquires multiple durable writers without a selector", () => {
    const store = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
      writerIdentity.entropy.primaryActor,
      writerIdentity.entropy.concurrentActor,
    ]);
    const primary = store.open();
    const concurrent = store.open();
    primary.close();
    concurrent.close();
    const reopened = store.reopen();
    const reopenedPrimary = reopened.open();
    const reopenedConcurrent = reopened.open();
    expect(reopenedPrimary.authorOrdinary()).toEqual(writerIdentity.expected.ordinary);
    expect(reopenedConcurrent.authorOrdinary()).toEqual(writerIdentity.expected.concurrent);
  });

  it("recovers each transactional crash boundary without reusing a reserved counter", () => {
    for (const outcome of writerIdentity.crashOutcomes) {
      const store = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
        writerIdentity.entropy.primaryActor,
      ]);
      const reopened = store.crashAt(outcome.boundary, writerIdentity.expected.envelope);
      const snapshot = reopened.snapshot();
      if (outcome.state === "absent") {
        expect(snapshot).toEqual({
          writers: 0,
          nextCounter: null,
          writerRecords: [],
          groupIds: [],
          envelopes: [],
        });
      } else if (outcome.state === "writer" || outcome.state === "counterReusable") {
        expect(snapshot).toEqual({
          writers: 1,
          nextCounter: "0",
          writerRecords: [writerIdentity.expected.writerRecord.initial],
          groupIds: [],
          envelopes: [],
        });
      } else if (outcome.state === "exactEnvelope") {
        expect(snapshot).toEqual({
          writers: 1,
          nextCounter: "1",
          writerRecords: snapshot.writerRecords,
          groupIds: [writerIdentity.expected.envelope.groupId],
          envelopes: [writerIdentity.expected.envelope],
        });
      } else {
        expect(snapshot).toEqual({
          writers: 1,
          nextCounter: "1",
          writerRecords: snapshot.writerRecords,
          groupIds: [],
          envelopes: [],
        });
      }
    }
    const invalid = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
      writerIdentity.entropy.primaryActor,
    ]);
    expect(() => invalid.crashAt("unknown.boundary", writerIdentity.expected.envelope)).toThrow(
      "unknown writer crash boundary",
    );
  });

  it("uses exactly sixteen entropy draws and durably reopens exhaustion", () => {
    const malformedEntropy = new TestWriterIdentityStore(
      writerIdentity.field,
      writerIdentity.epoch,
      ["not-an-actor", writerIdentity.entropy.primaryActor],
    );
    expect(() => malformedEntropy.open()).toThrow(writerIdentity.expected.errors.entropy);
    const lastAllowedEntropy = new TestWriterIdentityStore(
      writerIdentity.field,
      writerIdentity.epoch,
      [
        ...Array.from(
          { length: writerIdentity.entropy.drawLimit - 1 },
          () => writerIdentity.entropy.zeroActor,
        ),
        writerIdentity.entropy.primaryActor,
      ],
    );
    expect(lastAllowedEntropy.open().authorOrdinary()).toEqual(writerIdentity.expected.ordinary);
    const zeroEntropy = new TestWriterIdentityStore(
      writerIdentity.field,
      writerIdentity.epoch,
      Array.from(
        { length: writerIdentity.entropy.drawLimit },
        () => writerIdentity.entropy.zeroActor,
      ),
    );
    expect(() => zeroEntropy.open()).toThrow(writerIdentity.expected.errors.entropy);

    const exhausted = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
      writerIdentity.entropy.primaryActor,
    ]);
    const maximum = exhausted.open();
    exhausted.setCounterForTest(maximum, BigInt(writerIdentity.expected.maximumCounter));
    expect(maximum.authorOrdinary()).toEqual(writerIdentity.expected.maximumGroup);
    expect(() => maximum.authorOrdinary()).toThrow(writerIdentity.expected.errors.counter);
    expect(exhausted.snapshot()).toMatchObject({
      nextCounter: writerIdentity.expected.exhaustedState,
      writerRecords: [writerIdentity.expected.writerRecord.exhausted],
    });
    maximum.close();
    expect(() => exhausted.reopen().open().authorOrdinary()).toThrow(
      writerIdentity.expected.errors.counter,
    );

    const restored = exhausted.restore(writerIdentity.expected.restoredEpoch, [
      writerIdentity.entropy.restoredActor,
    ]);
    expect(restored.epoch).toBe(writerIdentity.expected.restoredEpoch);
    const restoredWriter = restored.open();
    expect(restored.snapshot().writerRecords).toEqual([
      writerIdentity.expected.writerRecord.restored,
    ]);
    expect(restoredWriter.authorOrdinary()).toEqual(writerIdentity.expected.restored);
    expect(() => exhausted.restore("08", [writerIdentity.entropy.restoredActor])).toThrow(
      "canonical u64",
    );
    expect(() => exhausted.restore("6", [writerIdentity.entropy.restoredActor])).toThrow(
      "must advance",
    );
  });

  it("never overwrites imported identities and requires causal-prior visibility", () => {
    const original = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
      writerIdentity.entropy.primaryActor,
    ]);
    original.open().close();
    const left = original.reopen();
    const right = original.reopen();
    const rightGroup = right.open().authorOrdinary("00");
    expect(left.acceptExternal(rightGroup, "00")).toBe("accepted");
    const leftWriter = left.open();
    expect(() => leftWriter.authorOrdinary("ff")).toThrow(
      writerIdentity.expected.errors.identityConflict,
    );
    expect(left.snapshot().nextCounter).toBe("1");
    expect(leftWriter.authorOrdinary("aa").id).toBe(`${writerIdentity.entropy.primaryActor}:1`);
    expect(left.acceptExternal(rightGroup, "00")).toBe(writerIdentity.expected.copy.identical);
    expect(left.acceptExternal(rightGroup, "ff")).toBe(writerIdentity.expected.copy.divergent);
    expect(writerIdentity.expected.copy.locallyDetectable).toBe(false);

    const causal = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
      writerIdentity.entropy.primaryActor,
    ]);
    const writer = causal.open();
    expect(writer.authorOrdinary()).toEqual(writerIdentity.expected.ordinary);
    for (const counter of [1, 2]) {
      const target = {
        id: `${writerIdentity.entropy.primaryActor}:${counter}`,
        operationId: `${writerIdentity.entropy.primaryActor}:${counter}:0`,
      };
      expect(causal.acceptExternal(target, "00")).toBe("accepted");
      expect(() => writer.groupVisibilityAssign(target.id, false)).toThrow(
        writerIdentity.expected.errors.nonPriorTarget,
      );
    }
  });

  it("detects raw-record corruption and preserves orphan envelope evidence", () => {
    const original = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
      writerIdentity.entropy.primaryActor,
    ]);
    original.open().close();
    const beforeCorruption = original.snapshot();
    expect(beforeCorruption.writerRecords).toEqual([writerIdentity.expected.writerRecord.initial]);
    original.corruptForTest();
    const injectedCorruption = original.snapshot();
    expect(() => original.reopen()).toThrow(writerIdentity.expected.errors.corrupt);
    const afterCorruption = original.snapshot();
    expect(afterCorruption).toEqual(injectedCorruption);
    expect(afterCorruption.writerRecords[0]).not.toEqual(beforeCorruption.writerRecords[0]);
    expect(afterCorruption.writerRecords[0]!.checksum).toBe(
      beforeCorruption.writerRecords[0]!.checksum,
    );
    const invalidVersion = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
      writerIdentity.entropy.primaryActor,
    ]);
    invalidVersion.open().close();
    invalidVersion.corruptVersionForTest();
    const injectedVersion = invalidVersion.snapshot();
    expect(() => invalidVersion.reopen()).toThrow(writerIdentity.expected.errors.corrupt);
    expect(invalidVersion.snapshot()).toEqual(injectedVersion);
    expect(invalidVersion.snapshot().writerRecords[0]!.bytesHex.startsWith("02")).toBe(true);

    const unresolved = new TestWriterIdentityStore(writerIdentity.field, writerIdentity.epoch, [
      writerIdentity.entropy.primaryActor,
    ]).crashAt("groupPublish.afterCommit", writerIdentity.expected.envelope);
    expect(
      createHash("sha256")
        .update(Buffer.from(writerIdentity.expected.envelope.bodyHex, "hex"))
        .digest("hex"),
    ).toBe(writerIdentity.expected.envelope.sha256);
    unresolved.loseWriterRecordForTest();
    expect(() => unresolved.reopen()).toThrow(writerIdentity.expected.errors.corrupt);
    expect(unresolved.snapshot()).toMatchObject({
      writers: 0,
      envelopes: [writerIdentity.expected.envelope],
    });

    const evicted = original.evict([writerIdentity.entropy.concurrentActor]);
    expect(evicted.open().authorOrdinary().id).toBe(`${writerIdentity.entropy.concurrentActor}:0`);
  });
});
