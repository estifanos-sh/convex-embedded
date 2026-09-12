import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  actorText,
  groupFingerprint,
  groupId,
  groupText,
  operationId,
  operationText,
  outerOwner,
  scalarId,
} from "../../testkit/merge/identity.js";
import { hex, fromHex, identityKey, provisionalLineage } from "../../../src/merge/identity.js";

/**
 * The corpus writes a long string as `{ repeat, count }` rather than as a literal, so a
 * kilobyte-boundary vector does not dominate the file. Expanded here, since the derivation is
 * defined over the string itself.
 */
type Authored = string | { readonly repeat: string; readonly count: number };
const authored = (value: Authored): string =>
  typeof value === "string" ? value : value.repeat.repeat(value.count);

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/merge/identity/vectors.json", import.meta.url),
    "utf8",
  ),
) as {
  valid: {
    name: string;
    actorHex: string;
    counter: string;
    ordinal: number;
    scalarOffset: number;
    groupHex: string;
    opHex: string;
    scalarHex: string;
    actorText: string;
    groupText: string;
    opText: string;
  }[];
  fingerprints: { name: string; canonicalHex: string; digestHex: string }[];
  identityKeys: { name: string; tokenIdentifier: Authored; expected: string }[];
  outerOwners: { name: string; identityKeyHex: string; replayId: Authored; expected: string }[];
  provisionalLineages: {
    name: string;
    identityKeyHex: string;
    mutationId: Authored;
    insertOrdinal: number;
    table: Authored;
    field: Authored;
    expected: string;
  }[];
};

describe("causal identity derivations", () => {
  it("composes every identity from its parts, in bytes and in text", () => {
    expect(corpus.valid.length).toBeGreaterThan(0);
    for (const vector of corpus.valid) {
      const actor = fromHex(vector.actorHex);
      const group = groupId(actor, BigInt(vector.counter));
      const operation = operationId(group, vector.ordinal);
      const scalar = scalarId(operation, vector.scalarOffset);
      expect(hex(group), vector.name).toBe(vector.groupHex);
      expect(hex(operation), vector.name).toBe(vector.opHex);
      expect(hex(scalar), vector.name).toBe(vector.scalarHex);
      expect(actorText(actor), vector.name).toBe(vector.actorText);
      expect(groupText(group), vector.name).toBe(vector.groupText);
      expect(operationText(operation), vector.name).toBe(vector.opText);
    }
  });

  it("fingerprints a canonical group by its length and bytes together", async () => {
    for (const vector of corpus.fingerprints) {
      expect(await groupFingerprint(fromHex(vector.canonicalHex)), vector.name).toBe(
        vector.digestHex,
      );
    }
  });

  it("derives an identity key from the whole authenticated token identifier", async () => {
    for (const vector of corpus.identityKeys) {
      expect(await identityKey(authored(vector.tokenIdentifier)), vector.name).toBe(
        vector.expected,
      );
    }
  });

  it("derives an outer owner from the principal and replay id alone", async () => {
    for (const vector of corpus.outerOwners) {
      expect(
        await outerOwner(fromHex(vector.identityKeyHex), authored(vector.replayId)),
        vector.name,
      ).toBe(vector.expected);
    }
  });

  it("derives a provisional lineage from what the client fixed before the insert ran", async () => {
    for (const vector of corpus.provisionalLineages) {
      expect(
        await provisionalLineage(
          fromHex(vector.identityKeyHex),
          authored(vector.mutationId),
          vector.insertOrdinal,
          authored(vector.table),
          authored(vector.field),
        ),
        vector.name,
      ).toBe(vector.expected);
    }
  });
});
