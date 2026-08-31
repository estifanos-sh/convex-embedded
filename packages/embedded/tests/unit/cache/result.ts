import { convexToJson, v } from "convex/values";
import type { Value } from "convex/values";
import { describe, expect, test } from "vitest";

import type { ResultEntry, RuntimeStorageReader, StoredDoc } from "../../../src/storage/types";
import {
  decodePaths,
  decodeSkeleton,
  reconstruct,
  splicePointer,
  UnattributableIdError,
} from "../../../src/runtime/cache";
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

/** The blob shape written before the store recorded the membership the entry owns. */
function legacyPathsBytes(rows: Array<{ path: string; table: string; rowId: string }>): Uint8Array {
  return new TextEncoder().encode(JSON.stringify(rows));
}

function entry(
  skeleton: unknown,
  rows: Array<{ path: string; table: string; rowId: string }> = [],
  members: Member[] = [],
): ResultEntry {
  return {
    key: "k",
    function: "f",
    args: "{}",
    schemaHash: "local",
    moduleHash: "local",
    skeleton: skeletonBytes(skeleton),
    paths: pathsBytes(rows, members),
    skeletonHash: "h",
    clock: 1,
  };
}

describe("retained-result skeleton codec", () => {
  test("decodes an Int64/Bytes transformed result through the value codec (S3 round-trip)", () => {
    // v.int64 encodes as {$integer}, v.bytes as {$bytes}; both must survive the skeleton codec.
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
    const decoded = decodeSkeleton(skeletonBytes(value)) as {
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
    expect(decodePaths(pathsBytes(rows))).toEqual(rows);
    expect(decodePaths(pathsBytes([]))).toEqual([]);
    expect(decodePaths(legacyPathsBytes(rows))).toEqual(rows);
  });

  test("decodePaths splices only the addressed rows, never the entry's ownership edges", () => {
    const rows = [{ path: "/latest", table: "documents", rowId: "j57" }];
    const stored = new TextEncoder().encode(
      JSON.stringify({ rows, members: [{ table: "documents", rowId: "j99" }] }),
    );
    expect(decodePaths(stored)).toEqual(rows);
  });

  test("splicePointer follows RFC-6901 escapes and array indices", () => {
    expect(splicePointer({ latest: null }, "/latest", { title: "x" })).toEqual({
      latest: { title: "x" },
    });
    expect(splicePointer([null, null], "/1", "z")).toEqual([null, "z"]);
    expect(splicePointer({ "a/b": { "c~d": null } }, "/a~1b/c~0d", 5)).toEqual({
      "a/b": { "c~d": 5 },
    });
    expect(splicePointer({ any: 1 }, "", "whole")).toBe("whole");
  });
});

function reader(
  present: Map<string, StoredDoc>,
  bases: Map<string, StoredDoc>,
  mappings: Array<{ localId: string; convexId: string }>,
): RuntimeStorageReader {
  return {
    doc: {
      read: (_table: string, id: string) => Promise.resolve(present.get(id)),
      version: { read: () => Promise.resolve(1) },
      crdt: {
        read: () => Promise.resolve(undefined),
        snapshot: { read: () => Promise.resolve([]) },
      },
      page: { read: () => Promise.resolve({ cursor: null, docs: [] }) },
      count: { read: () => Promise.resolve(null) },
      base: { read: (_table: string, id: string) => Promise.resolve(bases.get(id)) },
    },
    key: { page: { read: () => Promise.resolve({ cursor: null, ids: [], creationTimes: [] }) } },
    id: {
      write: () => Promise.resolve(),
      read: () => Promise.resolve(undefined),
      page: {
        read: () =>
          Promise.resolve(
            mappings.map((m) => ({
              table: "messages",
              localId: m.localId,
              mapping: "mapped" as const,
              convexId: m.convexId,
              createdTime: 1,
              updatedTime: 1,
            })),
          ),
      },
      delete: () => Promise.resolve(),
    },
  } as unknown as RuntimeStorageReader;
}

const localId = (suffix: string): string => localIdForIndex("messages", Number(suffix));

const [hosted1, hosted2, hosted3, hosted4, hosted5, hosted6, hosted7, hosted8, hosted9, hosted10] =
  Array.from({ length: 10 }, hostedId);

const scope = { tables: ["messages"] as const };

describe("retained-result reconstruction", () => {
  test("splices the current local projection of a present referenced row", async () => {
    const doc = { _id: localId("1"), _creationTime: 1, title: "current" } as StoredDoc;
    const store = reader(new Map([[doc._id, doc]]), new Map(), [
      { localId: doc._id, convexId: hosted1 },
    ]);
    const value = (await reconstruct(
      entry({ latest: null, total: 5 }, [{ path: "/latest", table: "messages", rowId: hosted1 }]),
      store,
      scope,
    )) as { latest: StoredDoc; total: number };
    expect(value.latest.title).toBe("current");
    expect(value.total).toBe(5);
  });

  // The retained base is keyed by the local id but carries the HOSTED `_id` in its body
  // (`crates/remote/src/codec.rs`), so splicing one in without localizing hands the app a wire id.
  test("splices the retained base of a dirty-deleted referenced row under its local id", async () => {
    const base = { _id: hosted2, _creationTime: 1, title: "base" } as StoredDoc;
    const store = reader(new Map(), new Map([[localId("2"), base]]), [
      { localId: localId("2"), convexId: hosted2 },
    ]);
    const value = (await reconstruct(
      entry({ latest: null }, [{ path: "/latest", table: "messages", rowId: hosted2 }]),
      store,
      scope,
    )) as { latest: StoredDoc };
    expect(value.latest.title).toBe("base");
    expect(value.latest._id).toBe(localId("2"));
    expect(value.latest._id).toBeLocalId("messages");
  });

  test("an absent, non-dirty-deleted referenced row is a storage-invariant fault", async () => {
    const store = reader(new Map(), new Map(), [{ localId: localId("3"), convexId: hosted3 }]);
    await expect(
      reconstruct(
        entry({ latest: null }, [{ path: "/latest", table: "messages", rowId: hosted3 }]),
        store,
        scope,
      ),
    ).rejects.toThrow(
      `retained result references absent non-dirty-deleted row messages/${localId("3")}: storage invariant`,
    );
  });

  test("an entry with no resultRows returns its skeleton verbatim", async () => {
    const store = reader(new Map(), new Map(), []);
    expect(await reconstruct(entry({ total: 42, label: "server" }), store, scope)).toEqual({
      total: 42,
      label: "server",
    });
  });

  // A projection the server could not match whole is spliced by nothing, so its `_id` is the only
  // copy of the row's identity in the entry and arrives as the hosted id.
  test("localizes the `_id` of a projection no resultRow covers", async () => {
    const store = reader(new Map(), new Map(), [{ localId: localId("4"), convexId: hosted4 }]);
    expect(hosted4).toBeHostedId();
    const rows = (await reconstruct(entry([{ _id: hosted4, title: "server" }]), store, scope)) as [
      { _id: string },
    ];
    expect(rows).toEqual([{ _id: localId("4"), title: "server" }]);
    expect(rows[0]._id).toBeLocalId("messages");
  });

  test("localizes a declared `v.id` field that is not a document `_id`", async () => {
    const store = reader(new Map(), new Map(), [{ localId: localId("5"), convexId: hosted5 }]);
    expect(
      await reconstruct(entry({ pinned: hosted5 }), store, {
        tables: ["messages"],
        returns: v.object({ pinned: v.id("messages") }),
      }),
    ).toEqual({ pinned: localId("5") });
    expect(localId("5")).toBeLocalId("messages");
  });

  test("law:desync-disposition — a declared projected id with no local twin names its table", async () => {
    const store = reader(new Map(), new Map(), []);
    await expect(
      reconstruct(
        entry(
          [{ _id: hosted6, _creationTime: 1, title: "server" }],
          [],
          [{ table: "messages", rowId: hosted6 }],
        ),
        store,
        {
          tables: ["messages"],
          returns: v.array(v.object({ _id: v.id("messages"), title: v.string() })),
        },
      ),
    ).rejects.toThrow(
      `retained result references unmapped id messages/${hosted6} at /0/_id: storage invariant`,
    );
  });

  // The same refusal with the same table, from membership alone: nothing declares the position and
  // the lookup already scanned every replicated table's id map, so the shipped set is what names it.
  test("a projected id under no `returns` takes its table from the page membership", async () => {
    const store = reader(new Map(), new Map(), []);
    await expect(
      reconstruct(
        entry(
          [{ _id: hosted6, _creationTime: 1, title: "server" }],
          [],
          [{ table: "messages", rowId: hosted6 }],
        ),
        store,
        scope,
      ),
    ).rejects.toThrow(
      `retained result references unmapped id messages/${hosted6} at /0/_id: storage invariant`,
    );
  });

  // Same refusal, different claim. Without `_creationTime` the server never weighed the subtree as a
  // row, so the value may be an id-shaped string the handler authored: no row was disclosed under
  // it, nothing owes it a twin, and a desync would name a loss that never happened. The entry is
  // refused all the same — an untranslated hosted id must not reach the application.
  test("an id the seam cannot attribute to a row is refused rather than published", async () => {
    const store = reader(new Map(), new Map(), []);
    await expect(
      reconstruct(entry([{ _id: hosted6, title: "server" }]), store, scope),
    ).rejects.toThrow(`retained result carries an id no disclosure names, ${hosted6} at /0/_id`);
  });

  // Only a replicated table has an id map, so a `v.id` naming a system table can never have a local
  // twin and no pull can mint one. The argument seam already spends the hosted id as the
  // application's currency (`map_id_paths_to_hosted` passes a value with no `table|` prefix
  // through), and the read seam is the same value in the other direction.
  test("law:id-seam-reads — a `v.id` naming a non-replicated table publishes verbatim", async () => {
    const store = reader(new Map(), new Map(), []);
    expect(
      await reconstruct(entry({ name: "shot.png", storageId: hosted7 }), store, {
        tables: ["messages"],
        returns: v.object({ name: v.string(), storageId: v.id("_storage") }),
      }),
    ).toEqual({ name: "shot.png", storageId: hosted7 });
  });

  // The disposition asks whether the deployment shipped the id, not how the position was named. A
  // `returns` `v.id` can carry an argument the handler echoed or a foreign key it lifted out of a
  // document; a pull ships neither, so no twin was ever owed and no desync is claimable.
  test("law:id-seam-reads — a declared `v.id` the page never shipped is refused without a desync claim", async () => {
    const store = reader(new Map(), new Map(), []);
    await expect(
      reconstruct(entry({ pinned: hosted8 }), store, {
        tables: ["messages"],
        returns: v.object({ pinned: v.id("messages") }),
      }),
    ).rejects.toThrow(UnattributableIdError);
  });

  // The other direction: nothing declares this position — a bare `_id` with no `_creationTime` is
  // the weakest signal the walk has — but the page membership names the row, so the deployment did
  // ship it and its missing twin is a page-commit violation `law:desync-message` can name.
  test("law:desync-message — a bare `_id` the page shipped names its table from membership", async () => {
    const store = reader(new Map(), new Map(), []);
    await expect(
      reconstruct(
        entry([{ _id: hosted9, title: "server" }], [], [{ table: "messages", rowId: hosted9 }]),
        store,
        scope,
      ),
    ).rejects.toThrow(
      `retained result references unmapped id messages/${hosted9} at /0/_id: storage invariant`,
    );
  });

  // A blob written before the store recorded ownership carries no membership at all, so every
  // unresolvable id in it degrades to the silent refusal. The write gate compares the blob bytes
  // as well as the skeleton hash, so the next pull page for the subscription rewrites it.
  test("a pre-ownership paths blob claims no membership, so an unresolvable id refuses silently", async () => {
    const store = reader(new Map(), new Map(), []);
    const legacy = {
      ...entry([{ _id: hosted10, _creationTime: 1, title: "server" }]),
      paths: legacyPathsBytes([]),
    };
    await expect(reconstruct(legacy, store, scope)).rejects.toThrow(UnattributableIdError);
  });
});
