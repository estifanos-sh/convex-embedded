import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { unhex, identityKey, provisionalKey } from "../../../src/merge/identity.js";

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
  identityKeys: { name: string; tokenIdentifier: Authored; expected: string }[];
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
  it("derives an identity key from the whole authenticated token identifier", async () => {
    for (const vector of corpus.identityKeys) {
      expect(await identityKey(authored(vector.tokenIdentifier)), vector.name).toBe(
        vector.expected,
      );
    }
  });

  it("derives a provisional lineage from what the client fixed before the insert ran", async () => {
    for (const vector of corpus.provisionalLineages) {
      expect(
        await provisionalKey(
          unhex(vector.identityKeyHex),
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
