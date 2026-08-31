import { describe, expect, it } from "vitest";

import {
  accessIntersections,
  createNativeStore,
  createNativeStoreMutant,
  deriveAccessMeters,
  NativeStoreInvariantError,
} from "./support/native-store.js";
import type {
  FeedPrefix,
  FeedRecord,
  NativeStoreData,
  NativeStoreRead,
  NativeStoreReadResult,
  RangeAccess,
} from "./support/native-store.js";

const prefix = (throughCommitTs: bigint | null, label: string): FeedPrefix => ({
  throughCommitTs,
  entryCount: throughCommitTs ?? 0n,
  prefixDigest: `prefix:${label}`,
  contextRoot: `context:${label}`,
  stateRoot: `state:${label}`,
  pageDirectoryRoot: `directory:${label}`,
  orderDirectoryRoot: `order:${label}`,
});

const feed = (lineage: string, epoch: bigint, committedAt: bigint): FeedRecord => ({
  id: `feed:${lineage}:${epoch}:${committedAt}`,
  lineage,
  epoch,
  committedAt,
  entryDigest: `entry:${lineage}:${epoch}:${committedAt}`,
});

const data = (): NativeStoreData => {
  const matchingFeed = Array.from({ length: 6 }, (_unused, index) =>
    feed("lineage-a", 1n, BigInt(index + 1)),
  );
  return {
    checkpoints: [
      {
        id: "checkpoint-2",
        lineage: "lineage-a",
        epoch: 1n,
        prefix: prefix(2n, "cut-2") as FeedPrefix & { throughCommitTs: bigint },
      },
      {
        id: "checkpoint-wrong-epoch",
        lineage: "lineage-a",
        epoch: 2n,
        prefix: prefix(5n, "wrong-epoch") as FeedPrefix & { throughCommitTs: bigint },
      },
      {
        id: "checkpoint-other-lineage",
        lineage: "lineage-b",
        epoch: 1n,
        prefix: prefix(5n, "other-lineage") as FeedPrefix & { throughCommitTs: bigint },
      },
    ],
    confirmedReplicas: [
      {
        id: "replica-confirmed-4",
        replica: "replica-a",
        lineage: "lineage-a",
        epoch: 1n,
        confirmed: prefix(4n, "cut-4") as FeedPrefix & { throughCommitTs: bigint },
        working: prefix(8n, "working-must-not-be-a-base"),
        publishedContextRoot: "context:publication-must-not-be-a-base",
      },
      {
        id: "replica-confirmed-wrong-epoch",
        replica: "replica-c",
        lineage: "lineage-a",
        epoch: 2n,
        confirmed: prefix(5n, "wrong-epoch") as FeedPrefix & { throughCommitTs: bigint },
        working: null,
        publishedContextRoot: null,
      },
      {
        id: "replica-confirmed-other-lineage",
        replica: "replica-d",
        lineage: "lineage-b",
        epoch: 1n,
        confirmed: prefix(5n, "other-lineage") as FeedPrefix & { throughCommitTs: bigint },
        working: null,
        publishedContextRoot: null,
      },
    ],
    feedEntries: [...matchingFeed, feed("lineage-a", 2n, 5n), feed("lineage-b", 1n, 5n)],
  };
};

const request = (change: Partial<NativeStoreRead> = {}): NativeStoreRead => ({
  lineage: "lineage-a",
  epoch: 1n,
  suffixBound: 4,
  genesis: prefix(null, "genesis") as FeedPrefix & { throughCommitTs: null },
  ...change,
});

const rowBytes = (value: unknown): number =>
  new TextEncoder().encode(
    JSON.stringify(value, (_key, part: unknown): unknown =>
      typeof part === "bigint" ? part.toString() : part,
    ),
  ).byteLength;

const range = (
  result: NativeStoreReadResult,
  table: RangeAccess["table"],
  purpose?: RangeAccess["purpose"],
): RangeAccess => {
  const access = result.accesses.find(
    (candidate): candidate is RangeAccess =>
      candidate.kind === "range" &&
      candidate.table === table &&
      (purpose === undefined || candidate.purpose === purpose),
  );
  if (!access) throw new Error(`missing ${table} range`);
  return access;
};

const semanticResult = (result: NativeStoreReadResult): unknown =>
  result.status === "catchUp"
    ? { status: result.status, upperCommitTs: result.upperCommitTs, base: result.base }
    : {
        status: result.status,
        upperCommitTs: result.upperCommitTs,
        base: result.base,
        materialized: result.materialized,
      };

describe("instrumented source-free native store", () => {
  it("selects the greatest discovered base with three independent take-one lookups", () => {
    const rows = data();
    const result = createNativeStore(rows).readSourceFree(request());

    expect(result.status).toBe("current");
    expect(result.base).toEqual({
      source: "confirmedReplica",
      rowId: "replica-confirmed-4",
      prefix: prefix(4n, "cut-4"),
    });
    expect(result.upperCommitTs).toBe(6n);
    expect(
      result.accesses.find(
        (access): access is RangeAccess =>
          access.kind === "range" && access.purpose === "latestFeed",
      ),
    ).toMatchObject({
      table: "feedEntries",
      scope: { lineage: "lineage-a", epoch: 1n },
      order: "desc",
      take: 1,
      returnedIds: ["feed:lineage-a:1:6"],
    });
    expect(range(result, "checkpoints")).toMatchObject({
      scope: { lineage: "lineage-a", epoch: 1n },
      upperInclusive: null,
      order: "desc",
      take: 1,
      returnedIds: ["checkpoint-2"],
    });
    expect(range(result, "confirmedReplicas")).toMatchObject({
      scope: { lineage: "lineage-a", epoch: 1n },
      upperInclusive: null,
      order: "desc",
      take: 1,
      returnedIds: ["replica-confirmed-4"],
    });
    expect(range(result, "feedEntries", "suffix")).toMatchObject({
      lowerExclusive: 4n,
      upperInclusive: 6n,
      order: "asc",
      take: 5,
      returnedIds: ["feed:lineage-a:1:5", "feed:lineage-a:1:6"],
    });
    expect(result.accesses).toHaveLength(4);
    expect(result.meters).toEqual({
      pointLookups: 0,
      indexedRangeLookups: 4,
      documentsRead: 5,
      bytesRead:
        rowBytes(rows.feedEntries[5]) +
        rowBytes(rows.checkpoints[0]) +
        rowBytes(rows.confirmedReplicas[0]) +
        rowBytes(rows.feedEntries[4]) +
        rowBytes(rows.feedEntries[5]),
      canonicalBytesDecoded: 0,
      recordsDecoded: 5,
      immutableNodesRead: 0,
      immutableNodesWritten: 0,
      hashesComputed: 0,
      documentsWritten: 0,
      documentsDeleted: 0,
    });
    expect(result.meters).toEqual(deriveAccessMeters(result.accesses));
  });

  it("excludes the wrong scope, working state, and context publication", () => {
    const result = createNativeStore(data()).readSourceFree(request());
    const returned = result.accesses.flatMap((access) => access.returnedIds);

    expect(returned).not.toContain("checkpoint-wrong-epoch");
    expect(returned).not.toContain("checkpoint-other-lineage");
    expect(returned).not.toContain("replica-confirmed-wrong-epoch");
    expect(returned).not.toContain("replica-confirmed-other-lineage");
    expect(returned).not.toContain("feed:lineage-a:1:7");
    expect(result.base.prefix).toEqual(prefix(4n, "cut-4"));
  });

  it("requires equal cuts to carry the same complete prefix and prefers the checkpoint on a tie", () => {
    const equal = prefix(4n, "same") as FeedPrefix & { throughCommitTs: bigint };
    const rows: NativeStoreData = {
      checkpoints: [{ id: "checkpoint", lineage: "l", epoch: 1n, prefix: equal }],
      confirmedReplicas: [
        {
          id: "replica",
          replica: "r",
          lineage: "l",
          epoch: 1n,
          confirmed: { ...equal },
          working: prefix(9n, "ignored"),
          publishedContextRoot: "ignored",
        },
      ],
      feedEntries: [feed("l", 1n, 4n)],
    };
    const tied = createNativeStore(rows).readSourceFree(request({ lineage: "l" }));
    expect(tied.base).toEqual({ source: "checkpoint", rowId: "checkpoint", prefix: equal });

    const mismatch = createNativeStore({
      ...rows,
      confirmedReplicas: [
        {
          ...rows.confirmedReplicas[0]!,
          confirmed: prefix(4n, "different") as FeedPrefix & { throughCommitTs: bigint },
        },
      ],
    });
    try {
      mismatch.readSourceFree(request({ lineage: "l" }));
      expect.fail("equal-cut mismatch must throw");
    } catch (error) {
      expect(error).toBeInstanceOf(NativeStoreInvariantError);
      expect((error as NativeStoreInvariantError).accesses).toHaveLength(3);
      expect((error as NativeStoreInvariantError).meters).toMatchObject({
        indexedRangeLookups: 3,
        documentsRead: 3,
        recordsDecoded: 3,
      });
    }
  });

  it("returns catchUp without a materialized result after the bound-plus-one suffix read", () => {
    const rows: NativeStoreData = {
      checkpoints: [],
      confirmedReplicas: [],
      feedEntries: [feed("l", 1n, 1n), feed("l", 1n, 2n), feed("l", 1n, 3n), feed("l", 1n, 4n)],
    };
    const result = createNativeStore(rows).readSourceFree(
      request({ lineage: "l", suffixBound: 2 }),
    );

    expect(result).toMatchObject({ status: "catchUp", base: { source: "genesis" } });
    expect("materialized" in result).toBe(false);
    expect(range(result, "feedEntries", "suffix")).toMatchObject({
      lowerExclusive: null,
      upperInclusive: 4n,
      take: 3,
      returnedIds: ["feed:l:1:1", "feed:l:1:2", "feed:l:1:3"],
    });
    expect(result.meters).toMatchObject({
      indexedRangeLookups: 4,
      documentsRead: 4,
      recordsDecoded: 4,
    });
  });

  it("returns genesis after all three discovery lookups when every source is empty", () => {
    const result = createNativeStore({
      checkpoints: [],
      confirmedReplicas: [],
      feedEntries: [],
    }).readSourceFree(request({ lineage: "empty" }));

    expect(result).toMatchObject({
      status: "current",
      upperCommitTs: null,
      base: { source: "genesis", rowId: null },
      materialized: { suffix: [] },
      meters: {
        pointLookups: 0,
        indexedRangeLookups: 3,
        documentsRead: 0,
        bytesRead: 0,
        recordsDecoded: 0,
      },
    });
    expect(result.accesses).toHaveLength(3);
    expect(range(result, "feedEntries", "latestFeed")).toMatchObject({
      order: "desc",
      take: 1,
      returnedIds: [],
    });
    expect(range(result, "checkpoints").returnedIds).toEqual([]);
    expect(range(result, "confirmedReplicas").returnedIds).toEqual([]);
  });

  it("uses a checkpoint as both base and U when no feed rows remain", () => {
    const checkpoint = prefix(7n, "checkpoint-only") as FeedPrefix & {
      throughCommitTs: bigint;
    };
    const result = createNativeStore({
      checkpoints: [
        { id: "checkpoint-7", lineage: "checkpoint-only", epoch: 1n, prefix: checkpoint },
      ],
      confirmedReplicas: [],
      feedEntries: [],
    }).readSourceFree(request({ lineage: "checkpoint-only" }));

    expect(result).toMatchObject({
      status: "current",
      upperCommitTs: 7n,
      base: { source: "checkpoint", rowId: "checkpoint-7", prefix: checkpoint },
      materialized: { base: checkpoint, suffix: [] },
      meters: { indexedRangeLookups: 4, documentsRead: 1, recordsDecoded: 1 },
    });
    expect(range(result, "feedEntries", "latestFeed").returnedIds).toEqual([]);
    expect(range(result, "feedEntries", "suffix")).toMatchObject({
      lowerExclusive: 7n,
      upperInclusive: 7n,
      returnedIds: [],
    });
  });

  it("materializes from a base when feed records at and before B are physically absent", () => {
    const base = prefix(4n, "sparse-base") as FeedPrefix & { throughCommitTs: bigint };
    const result = createNativeStore({
      checkpoints: [{ id: "checkpoint-4", lineage: "sparse", epoch: 1n, prefix: base }],
      confirmedReplicas: [],
      feedEntries: [feed("sparse", 1n, 5n), feed("sparse", 1n, 6n)],
    }).readSourceFree(request({ lineage: "sparse" }));

    expect(result.status).toBe("current");
    expect(result.base).toEqual({ source: "checkpoint", rowId: "checkpoint-4", prefix: base });
    if (result.status !== "current") throw new Error("expected a current sparse read");
    expect(result.materialized.suffix.map((entry) => entry.committedAt)).toEqual([5n, 6n]);
    expect(range(result, "feedEntries", "suffix")).toMatchObject({
      lowerExclusive: 4n,
      upperInclusive: 6n,
      returnedIds: ["feed:sparse:1:5", "feed:sparse:1:6"],
    });
  });

  it("has no enumerate-all store method", () => {
    const store = createNativeStore(data()) as unknown as Record<string, unknown>;
    expect(store.enumerateAll).toBeUndefined();
    expect(store.listAll).toBeUndefined();
    expect(Object.keys(store)).toEqual([]);
  });
});

describe("access-footprint mutants", () => {
  it("kills the all-replica mutant across independent field scopes", () => {
    const rows = data();
    const leftRequest = request({ lineage: "lineage-a", epoch: 1n });
    const rightRequest = request({ lineage: "lineage-b", epoch: 1n });
    const boundedLeft = createNativeStore(rows).readSourceFree(leftRequest);
    const boundedRight = createNativeStore(rows).readSourceFree(rightRequest);
    expect(accessIntersections(boundedLeft.accesses, boundedRight.accesses)).toEqual([]);

    const mutant = createNativeStoreMutant("allReplica", rows);
    const mutantLeft = mutant.readSourceFree(leftRequest);
    const mutantRight = mutant.readSourceFree(rightRequest);
    expect(
      accessIntersections(mutantLeft.accesses, mutantRight.accesses).filter(
        (intersection) => intersection.table === "confirmedReplicas",
      ),
    ).toEqual([{ left: 2, right: 2, table: "confirmedReplicas" }]);
    expect(range(mutantLeft, "confirmedReplicas").returnedIds).toHaveLength(3);
    expect(range(mutantLeft, "confirmedReplicas").documentsRead).toBe(3);
    expect(semanticResult(mutantLeft)).toEqual(semanticResult(boundedLeft));
  });

  it("kills the all-history mutant when two bounded suffixes are disjoint", () => {
    const laterRows = data();
    const earlierRows: NativeStoreData = {
      ...laterRows,
      feedEntries: laterRows.feedEntries.filter(
        (entry) => entry.lineage !== "lineage-a" || entry.epoch !== 1n || entry.committedAt <= 3n,
      ),
    };
    const read = request({ suffixBound: 20 });
    const boundedFirst = createNativeStore(earlierRows).readSourceFree(read);
    const boundedSecond = createNativeStore(laterRows).readSourceFree(read);
    expect(
      accessIntersections(boundedFirst.accesses, boundedSecond.accesses).filter((intersection) => {
        const left = boundedFirst.accesses[intersection.left];
        const right = boundedSecond.accesses[intersection.right];
        return (
          left?.kind === "range" &&
          left.purpose === "suffix" &&
          right?.kind === "range" &&
          right.purpose === "suffix"
        );
      }),
    ).toEqual([]);

    const mutantFirst = createNativeStoreMutant("allHistory", earlierRows).readSourceFree(read);
    const mutantSecond = createNativeStoreMutant("allHistory", laterRows).readSourceFree(read);
    expect(
      accessIntersections(mutantFirst.accesses, mutantSecond.accesses).filter((intersection) => {
        const left = mutantFirst.accesses[intersection.left];
        const right = mutantSecond.accesses[intersection.right];
        return (
          left?.kind === "range" &&
          left.purpose === "suffix" &&
          right?.kind === "range" &&
          right.purpose === "suffix"
        );
      }),
    ).toEqual([{ left: 3, right: 3, table: "feedEntries" }]);
    expect(range(mutantFirst, "feedEntries", "suffix").returnedIds).toHaveLength(3);
    expect(range(mutantFirst, "feedEntries", "suffix").documentsRead).toBe(3);
    expect(semanticResult(mutantFirst)).toEqual(semanticResult(boundedFirst));
  });

  it("kills the shared-head mutant across epochs of one field", () => {
    const rows = data();
    const epochOne = request({ epoch: 1n });
    const epochTwo = request({ epoch: 2n });
    const bounded = createNativeStore(rows);
    const boundedOne = bounded.readSourceFree(epochOne);
    const boundedTwo = bounded.readSourceFree(epochTwo);
    expect(accessIntersections(boundedOne.accesses, boundedTwo.accesses)).toEqual([]);

    const mutant = createNativeStoreMutant("sharedHead", rows);
    const mutantOne = mutant.readSourceFree(epochOne);
    const mutantTwo = mutant.readSourceFree(epochTwo);
    expect(
      accessIntersections(mutantOne.accesses, mutantTwo.accesses).filter(
        (intersection) => intersection.table === "fieldHeads",
      ),
    ).toEqual([{ left: 3, right: 3, table: "fieldHeads" }]);
    expect(mutantOne.meters).toMatchObject({ pointLookups: 1 });
    expect(semanticResult(mutantOne)).toEqual(semanticResult(boundedOne));
  });
});
