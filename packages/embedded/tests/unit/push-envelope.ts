import { describe, expect, test } from "vitest";

import { canonicalResult } from "../../src/contract/result";
import { hashDocument, hashValue } from "../../src/lib/hash";
import { Hosting } from "../../src/runtime/hosting";
import { ReadSet, resultHash } from "../../src/runtime/push-envelope";
import { FakeStore } from "../testkit/fake/store";
import { localIdForIndex } from "../testkit/id";

describe("push envelope read set", () => {
  // The remote driver decodes a range witness with `deny_unknown_fields`; the range's local
  // `version` is the device's own ordering key and never travels.
  test("a range witness carries the range, its digest, and no local version", async () => {
    const member = { _id: "documents|1", _creationTime: 1, slug: "a" };
    const reads = new ReadSet(new Hosting(new FakeStore({}), new Map()));
    reads.range({
      table: "documents",
      index: "by_slug",
      equality: [],
      order: "asc",
      members: [member],
      omitted: [],
      version: 7,
    });
    const hash = await hashDocument(member);
    expect(await reads.witnesses()).toEqual([
      {
        kind: "range",
        table: "documents",
        index: "by_slug",
        equality: [],
        order: "asc",
        members: ["documents|1"],
        memberHashes: [hash],
        membersHash: await hashValue([{ id: "documents|1", hash }]),
      },
    ]);
  });
});

describe("push envelope result hash", () => {
  test("an untyped result hashes as the deployment returns it, local ids mapped", async () => {
    const known = localIdForIndex("issues", 1);
    const fresh = localIdForIndex("issues", 2);
    const store = new FakeStore({
      id: {
        read: async (table: string, id: string) =>
          id === known
            ? {
                table,
                localId: id,
                mapping: "mapped" as const,
                convexId: "hosted1",
                createdTime: 1,
                updatedTime: 1,
              }
            : undefined,
      },
    });
    const untyped = { argsJson: undefined, returnsJson: undefined };
    const device = await resultHash(
      store,
      untyped,
      {},
      {
        known,
        fresh,
        doc: { _id: known, _creationTime: 5 },
        created: { _id: fresh, _creationTime: 6 },
      },
      "m",
      [{ table: "issues", id: fresh }],
      [],
      [],
      new Map(),
    );
    const deployment = canonicalResult(
      {
        known: "hosted1",
        fresh: "hosted2",
        doc: { _id: "hosted1", _creationTime: 7 },
        created: { _id: "hosted2", _creationTime: 8 },
      },
      "m",
      [{ ordinal: 0, table: "issues", id: "hosted2" }],
      [],
      [],
      [],
    );
    expect(device).toBe(await hashValue(deployment));
  });
});
