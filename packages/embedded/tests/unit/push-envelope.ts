import { describe, expect, test } from "vitest";

import { ReadSet } from "../../src/runtime/push-envelope";

describe("push envelope read set", () => {
  // The remote driver decodes a range witness with `deny_unknown_fields`; the range's local
  // `version` is the device's own ordering key and never travels.
  test("a range witness carries the range, its digest, and no local version", async () => {
    const reads = new ReadSet();
    reads.range(
      { table: "documents", index: "by_slug", equality: [], order: "asc" },
      ["documents|1"],
      ["h1"],
      "m",
      7,
    );
    expect(await reads.witnesses()).toEqual([
      {
        kind: "range",
        table: "documents",
        index: "by_slug",
        equality: [],
        order: "asc",
        members: ["documents|1"],
        memberHashes: ["h1"],
        membersHash: "m",
      },
    ]);
  });
});
