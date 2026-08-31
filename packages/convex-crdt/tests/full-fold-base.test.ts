import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import {
  deriveCanonicalFullFoldRoots,
  deriveSplitScopeRestore,
  deriveStaleRestoreAdmission,
  parseFullFoldFixture,
} from "./support/full-fold-base.js";
import { executeOrderRestoreProbe, parseOrderTopology } from "./support/native-order-topology.js";

const native = JSON.parse(
  readFileSync(
    new URL("../../../protocol/crdt/v1/hosted/native-component.json", import.meta.url),
    "utf8",
  ),
) as { fullFoldBase: unknown; orderTopology: unknown };
const raw = native.fullFoldBase;
const fixture = parseFullFoldFixture(raw);

describe("FullFoldBase split-root contract", () => {
  it("derives the exact registered root composition", () => {
    for (const vector of fixture.canonicalRoots) {
      const actual = deriveCanonicalFullFoldRoots(vector);
      expect(actual).toEqual(vector.expected);
    }
  });
  it("strictly rejects top-level fixture drift", () => {
    expect(() => parseFullFoldFixture({ ...(raw as object), extra: true })).toThrow(
      /unknown or missing/,
    );
  });
  it("separates causal epoch scope from reusable lineage state roots", () => {
    const actual = deriveSplitScopeRestore(fixture.splitScopeRestore);
    expect(actual).toEqual(fixture.splitScopeRestore.expected);
    expect(actual.sourceContextDigestHex).not.toBe(actual.restoredContextDigestHex);
    expect(actual.byteIdenticalRootReuse).toBe(true);
    expect(actual.nestedOverlayDepth).toBe(0);
    const transitions = fixture.splitScopeRestore.boundedTransitions;
    expect(transitions.restoreStatePageOrderNodeWrites).toBe(0);
    const topology = parseOrderTopology(native.orderTopology);
    const proof = executeOrderRestoreProbe(
      transitions.staleOldEpoch.settlementCausalScopeHex.slice(0, 64),
      topology.limits,
    );
    expect(proof).toMatchObject({
      sourceRoot: transitions.firstPostRestoreEdit.sourceOrderDirectoryRootHex,
      restoredRoot: transitions.firstPostRestoreEdit.restoredOrderDirectoryRootHex,
      editedRoot: transitions.firstPostRestoreEdit.editedOrderDirectoryRootHex,
      restoreWrites: transitions.restoreStatePageOrderNodeWrites,
      editReads: transitions.firstPostRestoreEdit.nodesRead,
      editWrites: transitions.firstPostRestoreEdit.nodesWritten,
      nestedOverlayDepth: 0,
      sourceReads: 0,
    });
    const mutant = executeOrderRestoreProbe(
      transitions.staleOldEpoch.settlementCausalScopeHex.slice(0, 64),
      topology.limits,
      "wholeLineageRewrite",
    );
    expect(mutant.editWrites).toBe(transitions.wholeLineageRewriteMutant.nodesWritten);
    expect(mutant.editWrites).toBeGreaterThan(proof.editWrites);
    expect(deriveStaleRestoreAdmission(fixture.splitScopeRestore)).toEqual(
      transitions.staleOldEpoch,
    );
  });
});
