import { readFileSync } from "node:fs";
import { expect, test } from "vitest";
import { identityKeyFromSnapshot, provisionalLineage } from "../../../src/merge/identity";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/merge/identity/vectors.json", import.meta.url),
    "utf8",
  ),
);

test("canonical identity derives from the accepted identity snapshot, never the namespace", async () => {
  const baseline = corpus.identityKeys.find((entry: { name: string }) => entry.name === "baseline");
  expect(await identityKeyFromSnapshot({ tokenIdentifier: baseline.tokenIdentifier })).toBe(
    baseline.expected,
  );
  expect(await identityKeyFromSnapshot(null)).toBe(corpus.unauthenticatedIdentity.expected);
  await expect(
    identityKeyFromSnapshot({ identityKey: baseline.rawHex } as never),
  ).rejects.toThrow();
  const lineages = new Set<string>();
  for (const entry of corpus.unauthenticatedIdentity.provisionalLineages) {
    const value = await provisionalLineage(
      Uint8Array.from(corpus.unauthenticatedIdentity.rawHex.match(/../g), (pair: string) =>
        Number.parseInt(pair, 16),
      ),
      entry.mutationId,
      entry.insertOrdinal,
      entry.table,
      entry.field,
    );
    expect(value).toBe(entry.expected);
    lineages.add(value);
  }
  expect(lineages.size).toBe(2);
});
