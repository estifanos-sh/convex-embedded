import { resultReader as reader } from "../../testkit/result";
import { convexToJson, v } from "convex/values";
import type { Value } from "convex/values";
import { describe, expect, test } from "vitest";

import type { ResultEntry, StoredDoc } from "../../../src/storage/types";
import { Pointer } from "../../../src/lib/pointer";
import { Retained, UnattributableIdError } from "../../../src/runtime/cache";
import { hostedId, localIdForIndex } from "../../testkit/id";

function skeletonBytes(value: unknown): Uint8Array {
  return new TextEncoder().encode(JSON.stringify(convexToJson(value as Value)));
}

type Member = { table: string; rowId: string };

function pathsBytes(
  rows: Array<{ path: string; table: string; rowId: string }>,
  members: Member[] = [],
): Uint8Array {
  return new TextEncoder().encode(JSON.stringify({ rows, members }));
}

function entry(
  skeleton: unknown,
  rows: Array<{ path: string; table: string; rowId: string }> = [],
  members: Member[] = [],
): ResultEntry {
  return stored(skeleton, pathsBytes(rows, members));
}

function stored(skeleton: unknown, paths: Uint8Array): ResultEntry {
  return {
    key: "k",
    function: "f",
    args: "{}",
    schemaHash: "local",
    moduleHash: "local",
    skeleton: skeletonBytes(skeleton),
    paths,
    skeletonHash: "h",
    clock: 1,
  };
}

function paths(bytes: Uint8Array): Array<{ path: string; table: string; rowId: string }> {
  return new Retained(stored(null, bytes), reader(new Map(), new Map(), [])).rows;
}

describe("retained-result skeleton codec", () => {
  test("decodes an Int64/Bytes transformed result through the value codec (S3 round-trip)", () => {
    const value = {
      count: 9_007_199_254_740_993n,
      digest: new Uint8Array([1, 2, 3, 255]).buffer,
      label: "server",
      ratio: 1.5,
    };
    const _validated = v.object({
      count: v.int64(),
      digest: v.bytes(),
      label: v.string(),
      ratio: v.number(),
    });
    void _validated;
    const decoded = Retained.skeleton(skeletonBytes(value)) as {
      count: bigint;
      digest: ArrayBuffer;
      label: string;
      ratio: number;
    };
    expect(decoded.count).toBe(9_007_199_254_740_993n);
    expect(new Uint8Array(decoded.digest)).toEqual(new Uint8Array([1, 2, 3, 255]));
    expect(decoded.label).toBe("server");
    expect(decoded.ratio).toBe(1.5);
  });

  test("decodePaths recovers the resultRows array", () => {
    const rows = [{ path: "/latest", table: "documents", rowId: "j57" }];
    expect(paths(pathsBytes(rows))).toEqual(rows);
    expect(paths(pathsBytes([]))).toEqual([]);
  });

  test("decodePaths splices only the addressed rows, never the entry's ownership edges", () => {
    const rows = [{ path: "/latest", table: "documents", rowId: "j57" }];
    const stored = new TextEncoder().encode(
      JSON.stringify({ rows, members: [{ table: "documents", rowId: "j99" }] }),
    );
    expect(paths(stored)).toEqual(rows);
  });

  test("decodePaths rejects a result path payload outside the current object shape", () => {
    const bytes = new TextEncoder().encode(JSON.stringify([]));
    expect(() => paths(bytes)).toThrow("retained result paths must be an object");
  });

  test("decodePaths rejects malformed result row fields", () => {
    const bytes = new TextEncoder().encode(
      JSON.stringify({ rows: [{ path: "/latest", table: "documents", rowId: 1 }], members: [] }),
    );
    expect(() => paths(bytes)).toThrow("retained result paths.rows entry.rowId must be a string");
  });

  test("decodePaths rejects malformed member fields", () => {
    const bytes = new TextEncoder().encode(
      JSON.stringify({ rows: [], members: [{ table: "documents", rowId: 1 }] }),
    );
    expect(() => paths(bytes)).toThrow(
      "retained result paths.members entry.rowId must be a string",
    );
  });

  test("splicePointer follows RFC-6901 escapes and array indices", () => {
    expect(Pointer.write({ latest: null }, "/latest", { title: "x" })).toEqual({
      latest: { title: "x" },
    });
    expect(Pointer.write([null, null], "/1", "z")).toEqual([null, "z"]);
    expect(Pointer.write({ "a/b": { "c~d": null } }, "/a~1b/c~0d", 5)).toEqual({
      "a/b": { "c~d": 5 },
    });
    expect(Pointer.write({ any: 1 }, "", "whole")).toBe("whole");
  });
});

const localId = (suffix: string): string => localIdForIndex("messages", Number(suffix));

const [hosted1, hosted2, hosted3, hosted4, hosted5, hosted6, hosted7, hosted8, hosted9] =
  Array.from({ length: 10 }, hostedId);

const scope = { tables: ["messages"] as const };

describe("retained-result reconstruction", () => {
  test("splices the current local projection of a present referenced row", async () => {
    const doc = { _id: localId("1"), _creationTime: 1, title: "current" } as StoredDoc;
    const store = reader(new Map([[doc._id, doc]]), new Map(), [
      { localId: doc._id, convexId: hosted1 },
    ]);
    const value = (await new Retained(
      entry({ latest: null, total: 5 }, [{ path: "/latest", table: "messages", rowId: hosted1 }]),
      store,
    ).reconstruct(scope)) as { latest: StoredDoc; total: number };
    expect(value.latest.title).toBe("current");
    expect(value.total).toBe(5);
  });

  test("splices the retained base of a dirty-deleted referenced row under its local id", async () => {
    const base = { _id: hosted2, _creationTime: 1, title: "base" } as StoredDoc;
    const store = reader(new Map(), new Map([[localId("2"), base]]), [
      { localId: localId("2"), convexId: hosted2 },
    ]);
    const value = (await new Retained(
      entry({ latest: null }, [{ path: "/latest", table: "messages", rowId: hosted2 }]),
      store,
    ).reconstruct(scope)) as { latest: StoredDoc };
    expect(value.latest.title).toBe("base");
    expect(value.latest._id).toBe(localId("2"));
    expect(value.latest._id).toBeLocalId("messages");
  });

  test("an absent, non-dirty-deleted referenced row is a storage-invariant fault", async () => {
    const store = reader(new Map(), new Map(), [{ localId: localId("3"), convexId: hosted3 }]);
    await expect(
      new Retained(
        entry({ latest: null }, [{ path: "/latest", table: "messages", rowId: hosted3 }]),
        store,
      ).reconstruct(scope),
    ).rejects.toThrow(
      `retained result references absent non-dirty-deleted row messages/${localId("3")}: storage invariant`,
    );
  });

  test("an entry with no resultRows returns its skeleton verbatim", async () => {
    const store = reader(new Map(), new Map(), []);
    expect(
      await new Retained(entry({ total: 42, label: "server" }), store).reconstruct(scope),
    ).toEqual({
      total: 42,
      label: "server",
    });
  });

  test("localizes the `_id` of a projection no resultRow covers", async () => {
    const store = reader(new Map(), new Map(), [{ localId: localId("4"), convexId: hosted4 }]);
    expect(hosted4).toBeHostedId();
    const rows = (await new Retained(entry([{ _id: hosted4, title: "server" }]), store).reconstruct(
      scope,
    )) as [{ _id: string }];
    expect(rows).toEqual([{ _id: localId("4"), title: "server" }]);
    expect(rows[0]._id).toBeLocalId("messages");
  });

  test("localizes a declared `v.id` field that is not a document `_id`", async () => {
    const store = reader(new Map(), new Map(), [{ localId: localId("5"), convexId: hosted5 }]);
    expect(
      await new Retained(entry({ pinned: hosted5 }), store).reconstruct({
        tables: ["messages"],
        returns: v.object({ pinned: v.id("messages") }),
      }),
    ).toEqual({ pinned: localId("5") });
    expect(localId("5")).toBeLocalId("messages");
  });

  test("a declared projected id with no local twin names its table", async () => {
    const store = reader(new Map(), new Map(), []);
    await expect(
      new Retained(
        entry(
          [{ _id: hosted6, _creationTime: 1, title: "server" }],
          [],
          [{ table: "messages", rowId: hosted6 }],
        ),
        store,
      ).reconstruct({
        tables: ["messages"],
        returns: v.array(v.object({ _id: v.id("messages"), title: v.string() })),
      }),
    ).rejects.toThrow(
      `retained result references unmapped id messages/${hosted6} at /0/_id: storage invariant`,
    );
  });

  test("a projected id under no `returns` takes its table from the page membership", async () => {
    const store = reader(new Map(), new Map(), []);
    await expect(
      new Retained(
        entry(
          [{ _id: hosted6, _creationTime: 1, title: "server" }],
          [],
          [{ table: "messages", rowId: hosted6 }],
        ),
        store,
      ).reconstruct(scope),
    ).rejects.toThrow(
      `retained result references unmapped id messages/${hosted6} at /0/_id: storage invariant`,
    );
  });

  test("an id the seam cannot attribute to a row is refused rather than published", async () => {
    const store = reader(new Map(), new Map(), []);
    await expect(
      new Retained(entry([{ _id: hosted6, title: "server" }]), store).reconstruct(scope),
    ).rejects.toThrow(`retained result carries an id no disclosure names, ${hosted6} at /0/_id`);
  });

  test("a `v.id` naming a non-replicated table publishes verbatim", async () => {
    const store = reader(new Map(), new Map(), []);
    expect(
      await new Retained(entry({ name: "shot.png", storageId: hosted7 }), store).reconstruct({
        tables: ["messages"],
        returns: v.object({ name: v.string(), storageId: v.id("_storage") }),
      }),
    ).toEqual({ name: "shot.png", storageId: hosted7 });
  });

  test("a declared `v.id` the page never shipped is refused without a desync claim", async () => {
    const store = reader(new Map(), new Map(), []);
    await expect(
      new Retained(entry({ pinned: hosted8 }), store).reconstruct({
        tables: ["messages"],
        returns: v.object({ pinned: v.id("messages") }),
      }),
    ).rejects.toThrow(UnattributableIdError);
  });

  test("a bare `_id` the page shipped names its table from membership", async () => {
    const store = reader(new Map(), new Map(), []);
    await expect(
      new Retained(
        entry([{ _id: hosted9, title: "server" }], [], [{ table: "messages", rowId: hosted9 }]),
        store,
      ).reconstruct(scope),
    ).rejects.toThrow(
      `retained result references unmapped id messages/${hosted9} at /0/_id: storage invariant`,
    );
  });
});
