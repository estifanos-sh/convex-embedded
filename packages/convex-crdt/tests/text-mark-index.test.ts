import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  buildTextMarkCheckpoint,
  deriveTextMarkIndex,
  deriveTextMarkOverlay,
  parseTextMarkFixture,
  reopenTextMarkViewport,
  type MarkMutant,
} from "./support/text-mark-index.js";

const root = JSON.parse(
  readFileSync(
    new URL("../../../protocol/crdt/v1/hosted/native-component.json", import.meta.url),
    "utf8",
  ),
) as { textMarkIndex: unknown };
const raw = root.textMarkIndex;
const fixture = parseTextMarkFixture(raw);

describe("text-mark physical interval index", () => {
  it("uses a source-free rope overlay for million-scalar point and visibility work", () => {
    const actual = deriveTextMarkOverlay(fixture);
    expect(actual).toEqual(fixture.overlayProbe.expected);
    expect(actual.pointRead.recordsDecoded).toBe(64);
    expect(actual.hide.overlayDocumentsWritten).toBe(0);
    expect(actual.reveal.overlayDocumentsWritten).toBe(0);
    expect(actual.restore.markDocumentsWritten).toBe(0);
    expect(actual.restore.ownerPinDocumentsWritten).toBe(1);
    expect(actual.interiorInsert.covered).toBe(true);
    expect(actual.hide.documentsWritten).toBeLessThan(16);
  });

  it.each(fixture.overlayProbe.mutants)("kills the %s overlay false-green", (mutant) => {
    if (mutant === "staleOverlaySummary") {
      expect(() => deriveTextMarkOverlay(fixture, mutant)).toThrow("summary count mismatch");
    } else {
      expect(deriveTextMarkOverlay(fixture, mutant)).not.toEqual(fixture.overlayProbe.expected);
    }
  });
  it("derives the normative interval pages, roots, viewport, and meters", () => {
    const actual = deriveTextMarkIndex(fixture);
    expect(actual).toEqual(fixture.expected);
    expect(fixture.expected.coverageRanges).toBe(19);
    expect(fixture.expected.viewportMeters.recordsDecoded).toBeLessThan(
      fixture.expected.projectionRecords,
    );
    expect(fixture.expected.viewportMeters.scalarsReturned).toBe(5);
    expect(fixture.expected.observed[0]?.marks[0]?.key).toBe("bold");
    expect(fixture.expected.coverageProof.map(({ affinity }) => affinity)).toEqual([
      { start: "fixed", end: "expand" },
      { start: "fixed", end: "fixed" },
      { start: "fixed", end: "fixed" },
      { start: "expand", end: "fixed" },
      { start: "fixed", end: "fixed" },
      { start: "expand", end: "expand" },
    ]);
    expect(fixture.expected.transitions.map(({ documentsWritten }) => documentsWritten)).toEqual([
      5, 5, 5,
    ]);
    expect(fixture.expected.ownerActivity).toEqual({
      ownerPathDocumentsRead: 64,
      markDocumentsRead: 0,
      markDocumentsWritten: 0,
      markIndexRootHash: fixture.expected.markIndexRoot.rootHash,
      observed: [],
    });
    expect(fixture.expected.retractAbsence.observedMarks).toEqual([]);
    expect(fixture.expected.retractAbsence.candidateIdHex).toBe(
      "12121212121212121212121212121212000000000000000100",
    );
    expect(fixture.expected.coverageProof[0]).toMatchObject({
      boundaryLater: 2,
      coveredOperationIds: expect.arrayContaining([
        "02020202020202020202020202020202000000000000000100",
        "03030303030303030303030303030303000000000000000100",
      ]),
    });
    expect(fixture.expected.restoreReuse.sourceRootHash).toBe(
      fixture.expected.restoreReuse.restoredRootHash,
    );
    expect(fixture.expected.restoreReuse.sourceDocumentsRead).toBe(0);
    expect(fixture.expected.restoreReuse.pagesWritten).toBe(0);
    expect(fixture.expected.restoreReuse.selectorDocumentsRead).toBeGreaterThan(0);
    expect(fixture.expected.restoreReuse.firstEditDocumentsRead).toBeGreaterThan(0);
    expect(fixture.expected.restoreReuse.firstEditDocumentsWritten).toBeLessThan(
      fixture.expected.buildMeters.documentsWritten,
    );
  });

  it("reopens the checkpoint without candidate source records", () => {
    const checkpoint = buildTextMarkCheckpoint(fixture);
    expect(Object.keys(checkpoint).sort()).toEqual(["nodes", "root"]);
    const reopened = reopenTextMarkViewport(
      {
        scope: fixture.scope,
        orderIndexRoot: fixture.orderIndexRoot,
        anchorLocatorRoot: fixture.anchorLocatorRoot,
        limits: fixture.limits,
      },
      checkpoint,
      fixture.expected.observed.map(({ scalarIdHex }) => scalarIdHex),
    );
    expect(reopened.observed).toEqual(fixture.expected.observed);
    expect(reopened.meters).toEqual(fixture.expected.viewportMeters);
  });

  it("is independent of candidate delivery order", () => {
    const reversed = structuredClone(raw) as { candidates: unknown[] };
    reversed.candidates.reverse();
    expect(deriveTextMarkIndex(parseTextMarkFixture(reversed)).markIndexRoot).toEqual(
      fixture.expected.markIndexRoot,
    );
  });

  it("rejects a one-record page above the 32 KiB hard maximum", () => {
    const oversized = structuredClone(raw) as {
      splitProbe: { records: number; payloadBytes: number };
    };
    oversized.splitProbe = { records: 1, payloadBytes: 32_769 };
    expect(() => deriveTextMarkIndex(parseTextMarkFixture(oversized))).toThrow(
      "mark page hard bound",
    );
  });

  it("rejects caller-authored meters at the fixture boundary", () => {
    const withMetrics = { ...(structuredClone(raw) as object), metrics: { documentsRead: 1 } };
    expect(() => parseTextMarkFixture(withMetrics)).toThrow("caller metrics are forbidden");
  });

  it.each(fixture.mutants.filter((name): name is MarkMutant => name !== "callerMetrics"))(
    "kills the %s false-green subject",
    (mutant) => {
      if (mutant === "partialWrites" || mutant === "staleRankEndSummary") {
        expect(() => deriveTextMarkIndex(fixture, mutant)).toThrow();
        return;
      }
      const changed = deriveTextMarkIndex(fixture, mutant);
      switch (mutant) {
        case "perScalarExpansion":
          expect(changed.coverageRanges).toBe(99);
          break;
        case "fullScan":
          expect(changed.viewportMeters.recordsDecoded).toBeGreaterThan(
            fixture.expected.viewportMeters.recordsDecoded,
          );
          expect(changed.viewportMeters.bytesRead).toBeGreaterThan(
            fixture.expected.viewportMeters.bytesRead,
          );
          break;
        case "hiddenWinnerRetained":
          expect(changed.observed[0]?.marks).toEqual([]);
          break;
        case "missingBoundaryAffinity":
          expect(changed.observed[1]?.marks).toEqual([]);
          break;
        case "wholeIndexRebuild":
          expect(changed.transitions.every(({ documentsWritten }) => documentsWritten === 7)).toBe(
            true,
          );
          expect(changed.restoreReuse.pagesWritten).toBeGreaterThan(0);
          expect(changed.transitions).not.toEqual(fixture.expected.transitions);
          break;
        case "descendantActivityRewrite":
          expect(changed.ownerActivity.markDocumentsRead).toBeGreaterThan(0);
          expect(changed.ownerActivity.markDocumentsWritten).toBeGreaterThan(0);
          expect(changed.ownerActivity.markIndexRootHash).not.toBe(
            fixture.expected.markIndexRoot.rootHash,
          );
          break;
      }
    },
  );

  it("rejects the caller-metrics mutant", () => {
    expect(() => deriveTextMarkIndex(fixture, "callerMetrics")).toThrow(
      "caller-supplied metrics are forbidden",
    );
  });
});
