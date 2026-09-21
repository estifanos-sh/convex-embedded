import { rekeyUpdate } from "../../src/merge/rekey";
import { describe, expect, test, vi } from "vitest";
import { readFileSync } from "node:fs";
import { convexToJson, type Value } from "convex/values";

/**
 * The fake engine reports what it was fed, so a materialization assertion states exactly which
 * causal sources the read path selected.
 *
 * These tests are about the component's plumbing — which sources one entry point imports, which
 * budget it folds under, which cursor it appends — not about what a group means. The real engine
 * runs against real canonical group frames in `tests/unit/native.ts`.
 */
const engines = vi.hoisted(() => {
  const created: string[] = [];
  /** The clock each checkpoint import was handed, `undefined` for a checkpoint folded without one. */
  const clocks: unknown[] = [];
  function FieldEngine() {
    created.push("field");
    let sources = 0;
    let bytes = 0;
    return {
      reset() {
        sources = 0;
        bytes = 0;
      },
      import(source: ArrayBuffer) {
        sources += 1;
        bytes += source.byteLength;
      },
      importCheckpoint(source: ArrayBuffer, clock: unknown) {
        clocks.push(clock);
        sources += 1;
        bytes += source.byteLength;
      },
      exportClock: () => ({ epoch: "0", usable: true, root: "", leaves: [], heights: [] }),
      verify: async () => "admitted",
      placed: () => ({ groupId: `mock:${created.length}:${sources}`, height: 1n }),
      groupHeights: () => [],
      snapshot(max: number) {
        const snapshot = new Uint8Array([sources, bytes]);
        return snapshot.byteLength > max ? null : snapshot;
      },
      materialize: () => ({ sources, bytes }),
    };
  }
  return { created, clocks, FieldEngine };
});

vi.mock("../../src/component/merge/engine", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../src/component/merge/engine")>()),
  FieldEngine: engines.FieldEngine,
}));

import { remove } from "../../src/component/merge";
import { Fields } from "../../src/component/merge/field";
import { Lineage } from "../../src/component/merge/lineage";
import {
  create as revisionCreate,
  createReplay as revisionCreateReplay,
  get as revisionGet,
  remove as revisionRemove,
  restore as revisionRestore,
  restoreRead as revisionRestoreRead,
} from "../../src/component/rev";
import schema from "../../src/component/schema";
import type { QueryCtx } from "../../src/component/server";
import { embeddedComponentModules } from "../../src/component/local";
import {
  causalRead,
  commit,
  detach,
  fold as foldAction,
  foldRead,
  foldWrite,
  materialize,
  pull,
} from "../../src/component/protocol";
import { commitTsPlaceholder } from "../../src/runtime/pending";
import { GroupAuthor } from "../testkit/merge/author";
import { path } from "../testkit/component";
import * as fn from "../testkit/registered";
import { at, bytes as buffer, first, forged, pluck, rows as listed, text } from "../testkit/value";
import { claimedContextRoot } from "../../src/merge/context";
import { unhex } from "../../src/merge/identity";
import { ConvexError } from "convex/values";
import { bytesHash } from "../../src/lib/hash";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";

type Checkpoint = {
  _id: string;
  fieldId: string;
  epoch: number;
  blobId?: string;
  state?: "failed" | "requested" | "ready";
};
type Field = {
  _id: string;
  detached: boolean;
  epoch: number;
  table?: string;
  rowId?: string;
  field?: string;
};
type Payload = { _id: string; epoch: number; fieldId: string };
type Blob = { _id: string; hash?: string; bytes?: number; chunks?: number; state?: string };
type Staged = { _id: string; captureId: string; blobId: string; field?: string };
type Link = { _id: string; revId: string; field?: string; blobId?: string; checkpointId?: string };
type Row = Record<string, unknown> & { _id: string };
type BoundOperator = "gt" | "gte" | "lt" | "lte";
type Bound = { name: string; operator: BoundOperator; value: unknown };
type Range = { eq: (name: string, value: unknown) => Range } & {
  [K in BoundOperator]: (name: string, value: unknown) => Range;
};
// Convex sorts a missing indexed field below every present value.
function rank(left: unknown, right: unknown) {
  if (left === right) return 0;
  if (left === undefined) return -1;
  if (right === undefined) return 1;
  if (typeof left === "bigint" && typeof right === "bigint") return left < right ? -1 : 1;
  if (typeof left === "number" && typeof right === "number") return left < right ? -1 : 1;
  if (typeof left === "string" && typeof right === "string") return left < right ? -1 : 1;
  throw new Error(`rank cannot order ${typeof left} against ${typeof right}`);
}

function within(value: unknown, bound: Bound) {
  const order = rank(value, bound.value);
  if (bound.operator === "gt") return order > 0;
  if (bound.operator === "gte") return order >= 0;
  if (bound.operator === "lt") return order < 0;
  return order <= 0;
}

// Index constraints are positional in Convex, so the fake rejects a range that skips or reorders the
// indexed fields instead of silently ignoring the scope a handler asked for.
function constraints(table: string, index: string, range?: (q: unknown) => unknown) {
  const definition = listed(at(schema.tables, table, "indexes")).find(
    (entry) => at(entry, "indexDescriptor") === index,
  );
  if (!definition) throw new Error(`Unknown index ${table}.${index}`);
  const indexed = listed(at(definition, "fields")).map(text);
  const values: Array<[string, unknown]> = [];
  const bounds: Bound[] = [];
  // A bound applies to the one field after the equality prefix and closes the prefix.
  const bound = (operator: BoundOperator) => (name: string, value: unknown) => {
    if (indexed[values.length] !== name)
      throw new Error(`Index ${table}.${index} cannot bound ${name}.`);
    bounds.push({ name, operator, value });
    return q;
  };
  const q: Range = {
    eq: (name, value) => {
      if (bounds.length > 0)
        throw new Error(`Index ${table}.${index} cannot constrain ${name} after a bound.`);
      if (indexed[values.length] !== name)
        throw new Error(`Index ${table}.${index} cannot constrain ${name}.`);
      values.push([name, value]);
      return q;
    },
    gt: bound("gt"),
    gte: bound("gte"),
    lt: bound("lt"),
    lte: bound("lte"),
  };
  range?.(q);
  return { fields: indexed, values, bounds };
}

function ordered(rows: Row[], fields: string[]) {
  return [...rows].sort((left, right) => {
    for (const field of fields) {
      const order = rank(left[field], right[field]);
      if (order !== 0) return order;
    }
    return 0;
  });
}

type DatabaseOptions = {
  beforeFieldsTake?: (rowId: string) => Promise<void> | void;
  transactionBytes?: number;
};

const databaseTextEncoder = new TextEncoder();

function databaseRowBytes(row: Row): number {
  const { bytes, ...metadata } = row;
  return (
    (bytes instanceof ArrayBuffer ? bytes.byteLength : 0) +
    databaseTextEncoder.encode(JSON.stringify(convexToJson(forged<Value>(metadata)))).byteLength
  );
}

function database(seed: Record<string, Row[]>, options: DatabaseOptions = {}) {
  const tables = new Map<string, Row[]>();
  for (const [table, rows] of Object.entries(seed)) tables.set(table, [...rows]);
  const deleted: Array<{ table: string; id: string }> = [];
  const inserted: Array<{ table: string; value: Record<string, unknown> }> = [];
  const patched: Array<{ table: string; id: string; value: Record<string, unknown> }> = [];
  let sequence = 0;
  let transactionBytes = 0;
  let effectIteratorCalls = 0;
  const queried = new Map<string, number>();
  let effectIteratorRows = 0;
  // Every write in one fake transaction resolves `db.vars.commitTs` to the same timestamp; a test
  // that commits again calls `beginCommit` so the next writes land later in the log.
  let commitTs = 1_000n;
  const resolved = (value: Record<string, unknown>) =>
    Object.fromEntries(
      Object.entries(value).map(([key, entry]) => [
        key,
        entry === commitTsPlaceholder ? commitTs : entry,
      ]),
    );
  const charge = (values: Row[]) => {
    if (options.transactionBytes === undefined) return;
    transactionBytes += values.reduce((total, row) => total + databaseRowBytes(row), 0);
    if (transactionBytes > options.transactionBytes)
      throw new Error("Simulated transaction byte limit.");
  };
  const rows = (table: string) => {
    const values = tables.get(table) ?? [];
    tables.set(table, values);
    return values;
  };
  // Reads hand back copies: a Convex handler never sees a later patch through a row it already read.
  const copy = (row?: Row) => (row ? { ...row } : null);
  const db = {
    get: async (tableOrId: string, id?: string) => {
      if (id !== undefined) return copy(rows(tableOrId).find((row) => row._id === id));
      for (const values of tables.values()) {
        const row = values.find((value) => value._id === tableOrId);
        if (row) return copy(row);
      }
      return null;
    },
    insert: async (table: string, value: Record<string, unknown>) => {
      sequence += 1;
      const _id = `${table}:${sequence}`;
      rows(table).push({ ...resolved(value), _id, _creationTime: sequence });
      inserted.push({ table, value });
      return _id;
    },
    patch: async (table: string, id: string, value: Record<string, unknown>) => {
      const row = rows(table).find((entry) => entry._id === id);
      if (!row) throw new Error(`Missing ${table} row ${id}.`);
      Object.assign(row, resolved(value));
      patched.push({ table, id, value });
    },
    delete: async (table: string, id: string) => {
      const values = rows(table);
      const index = values.findIndex((row) => row._id === id);
      if (index >= 0) values.splice(index, 1);
      deleted.push({ table, id });
    },
    query: (table: string) => ({
      withIndex: (index: string, range?: (q: unknown) => unknown) => {
        queried.set(table, (queried.get(table) ?? 0) + 1);
        const { fields, values, bounds } = constraints(table, index, range);
        const matched = ordered(
          rows(table).filter(
            (row) =>
              values.every(([name, value]) => row[name] === value) &&
              bounds.every((entry) => within(row[entry.name], entry)),
          ),
          fields,
        );
        let selection = matched;
        const page = {
          order: (direction: string) => {
            selection = direction === "desc" ? [...matched].reverse() : matched;
            return page;
          },
          take: async (limit: number) => {
            if (
              table === "fields" &&
              index === "by_table_and_rowid_and_field" &&
              typeof values[1]?.[1] === "string"
            ) {
              await options.beforeFieldsTake?.(values[1][1]);
            }
            const page = selection.slice(0, limit);
            charge(page);
            return page.map((row) => ({ ...row }));
          },
          [Symbol.asyncIterator]: async function* () {
            const tracked =
              table === "effects" && index === "by_fieldid_and_epoch_and_appendcursor";
            if (tracked) effectIteratorCalls += 1;
            let count = 0;
            try {
              for (const row of selection) {
                charge([row]);
                count += 1;
                yield { ...row };
              }
            } finally {
              if (tracked) effectIteratorRows += count;
            }
          },
          collect: async () => {
            charge(selection);
            return selection.map((row) => ({ ...row }));
          },
          first: async () => copy(selection[0]),
          unique: async () => {
            if (selection.length > 1) throw new Error(`Multiple ${table} rows matched ${index}.`);
            return copy(selection[0]);
          },
        };
        return page;
      },
    }),
  };
  return {
    db,
    deleted,
    inserted,
    patched,
    effectIteratorCalls: () => effectIteratorCalls,
    effectIteratorRows: () => effectIteratorRows,
    queries: (table: string) => queried.get(table) ?? 0,
    beginCommit: () => {
      commitTs += 1n;
    },
    commitTs: () => commitTs,
    table: (name: string) => rows(name),
    transaction: async <T>(run: () => Promise<T>): Promise<T> => {
      const before = structuredClone(tables);
      try {
        return await run();
      } catch (error) {
        tables.clear();
        for (const [name, values] of before) tables.set(name, values);
        throw error;
      }
    },
  };
}

function blobRow(blob: string | Blob): Row {
  const value = typeof blob === "string" ? { _id: blob } : blob;
  return {
    hash: `hash:${value._id}`,
    bytes: 128,
    chunks: 1,
    state: "ready",
    ...value,
  };
}

function context(input: {
  field: Field | null;
  checkpoints?: Checkpoint[];
  payloads?: Payload[];
  chunks?: Record<string, string[]>;
  blobs?: Array<string | Blob>;
  captures?: Staged[];
  snapshots?: Link[];
}) {
  const store = database({
    fields: input.field
      ? [{ table: "documents", rowId: "documents:1", field: "body", kind: "doc", ...input.field }]
      : [],
    checkpoints: input.checkpoints ?? [],
    effects: input.payloads ?? [],
    blobs: (input.blobs ?? []).map(blobRow),
    chunks: Object.entries(input.chunks ?? {}).flatMap(([blobId, ids]) =>
      ids.map((_id, ordinal) => ({ _id, blobId, ordinal })),
    ),
    snapshots: input.snapshots ?? [],
  });
  return {
    ctx: { db: store.db },
    store,
    deleted: store.deleted,
    inserted: store.inserted,
    get blobs() {
      return new Set(store.table("blobs").map((row) => row._id));
    },
    get chunks() {
      const remaining = new Map<string, string[]>();
      for (const blobId of Object.keys(input.chunks ?? {})) remaining.set(blobId, []);
      for (const row of store.table("chunks"))
        remaining.set(String(row.blobId), [...(remaining.get(String(row.blobId)) ?? []), row._id]);
      return remaining;
    },
    get checkpoints() {
      return store.table("checkpoints");
    },
    get payloads() {
      return store.table("effects");
    },
  };
}

const args = {
  table: "documents",
  rowId: "documents:1",
  field: "body",
  expectedEpoch: 1,
  numItems: 10,
};

describe("merge maintenance", () => {
  test("keeps replication cursors out of public merge metadata", async () => {
    const result = await new Fields(
      forged<QueryCtx>({
        db: {
          query: () => ({
            withIndex: () => ({
              order: () => ({
                take: async () => [
                  {
                    state: "ready",
                    throughCursor: "internal:9",
                    blobId: "blob:1",
                  },
                ],
              }),
            }),
          }),
          get: async () => ({ bytes: 128 }),
        },
      }),
    ).value(
      forged({
        _id: "field:1",
        table: "documents",
        rowId: "documents:1",
        field: "body",
        kind: "doc",
        epoch: 2,
        detached: false,
      }),
    );

    expect(result).toEqual({
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "doc",
      epoch: 2,
      detached: false,
      compaction: { state: "complete", bytes: 128 },
    });
  });

  test("revision capture stores a revision-only blob reference without touching live merge tables", async () => {
    const store = database({});
    const bytes = new Uint8Array([1, 2, 3]).buffer;
    await fn.invoke(
      revisionCreateReplay,
      { db: store.db },
      {
        table: "documents",
        rowId: "documents:1",
        value: { title: "draft" },
        deleted: false,
        replay: { mutationId: "mutation:1", ordinal: 0, createdAt: 1 },
        snapshots: [{ field: "body", kind: "text", bytes, hash: await bytesHash(bytes) }],
      },
    );
    expect(store.inserted.map(({ table }) => table)).toEqual([
      "revisions",
      "blobs",
      "chunks",
      "snapshots",
    ]);
  });

  test("revision create reuses its matching fingerprint on retry", async () => {
    const existing = {
      _id: "revisions:1",
      revId: "revision:1",
      groupId: "group:1",
      table: "documents",
      rowId: "documents:1",
      origin: "savepoint",
      status: "retained",
      deleted: false,
      value: { title: "draft" },
      createdAt: 1,
    };
    let inserted = false;
    const db = {
      query: (table: string) => ({
        withIndex: () => ({
          unique: async () => (table === "revisions" ? existing : null),
          take: async () => (table === "fields" || table === "snapshots" ? [] : []),
        }),
      }),
      insert: async () => {
        inserted = true;
        return "revisions:2";
      },
    };
    await expect(
      fn.invoke(
        revisionCreate,
        { db },
        {
          table: "documents",
          rowId: "documents:1",
          value: { title: "draft" },
          deleted: false,
        },
      ),
    ).resolves.toMatchObject({ revId: "revision:1" });
    expect(inserted).toBe(false);
  });

  test("restoring an active revision is a no-op", async () => {
    const revision = {
      _id: "revisions:1",
      revId: "revision:1",
      groupId: "group:1",
      table: "documents",
      rowId: "documents:1",
      origin: "savepoint",
      status: "active",
      deleted: false,
      value: { title: "draft" },
      createdAt: 1,
    };
    const writes: unknown[] = [];
    const db = {
      query: (table: string) => ({
        withIndex: () => ({
          unique: async () => (table === "revisions" ? revision : null),
          take: async () => [],
        }),
      }),
      patch: async (...args: unknown[]) => writes.push(args),
      insert: async (...args: unknown[]) => writes.push(args),
    };
    await expect(
      fn.invoke(
        revisionRestore,
        { db },
        {
          table: "documents",
          rowId: "documents:1",
          revId: "revision:1",
        },
      ),
    ).resolves.toMatchObject({ revId: "revision:1", status: "active" });
    expect(writes).toEqual([]);
  });

  test("revision removal deletes an unreferenced canonical blob and chunks", async () => {
    const store = database({
      revisions: [
        {
          _id: "revisions:1",
          revId: "revision:1",
          table: "documents",
          rowId: "documents:1",
          status: "retained",
        },
      ],
      snapshots: [{ _id: "revisionMerge:1", revId: "revision:1", blobId: "blob:1" }],
      blobs: [blobRow("blob:1")],
      chunks: [{ _id: "blobChunks:1", blobId: "blob:1", ordinal: 0 }],
    });
    await expect(
      fn.invoke(
        revisionRemove,
        { db: store.db },
        {
          table: "documents",
          rowId: "documents:1",
          revId: "revision:1",
          numItems: 1,
        },
      ),
    ).resolves.toEqual({ deleted: 4, isDone: true });
    expect(store.deleted).toEqual([
      { table: "revisions", id: "revisions:1" },
      { table: "blobs", id: "blob:1" },
      { table: "chunks", id: "blobChunks:1" },
      { table: "snapshots", id: "revisionMerge:1" },
    ]);
  });

  test("an interrupted revision removal leaves no readable revision on released bytes", async () => {
    const bytes = new Uint8Array([1, 2, 3]).buffer;
    const store = database({
      revisions: [
        {
          _id: "revisions:1",
          revId: "revision:1",
          groupId: "group:1",
          table: "documents",
          rowId: "documents:1",
          origin: "savepoint",
          status: "retained",
          deleted: false,
          createdAt: 1,
        },
      ],
      snapshots: [
        {
          _id: "revisionMerge:1",
          revId: "revision:1",
          field: "body",
          kind: "doc",
          blobId: "blob:1",
        },
      ],
      blobs: [blobRow({ _id: "blob:1", bytes: 6, chunks: 2 })],
      chunks: [
        { _id: "blobChunks:1", blobId: "blob:1", ordinal: 0, bytes, hash: "hash:blob:1" },
        { _id: "blobChunks:2", blobId: "blob:1", ordinal: 1, bytes, hash: "hash:blob:1" },
      ],
    });
    const target = { table: "documents", rowId: "documents:1", revId: "revision:1" };

    await expect(
      fn.invoke(revisionRemove, { db: store.db }, { ...target, numItems: 1 }),
    ).resolves.toMatchObject({ isDone: false });
    expect(store.table("blobs")).toEqual([]);
    expect(store.table("chunks")).toHaveLength(1);

    await expect(fn.invoke(revisionGet, { db: store.db }, target)).resolves.toBeNull();
    await expect(fn.invoke(revisionRestore, { db: store.db }, target)).rejects.toThrow(
      "Revision not found.",
    );

    await expect(
      fn.invoke(revisionRemove, { db: store.db }, { ...target, numItems: 10 }),
    ).resolves.toEqual({ deleted: 2, isDone: true });
    expect(store.table("chunks")).toEqual([]);
    expect(store.table("snapshots")).toEqual([]);
    expect(store.table("revisions")).toEqual([]);

    await expect(
      fn.invoke(revisionRemove, { db: store.db }, { ...target, numItems: 10 }),
    ).resolves.toEqual({ deleted: 0, isDone: true });
  });

  test("a revision removed under a different row is left alone", async () => {
    const store = database({
      revisions: [
        {
          _id: "revisions:1",
          revId: "revision:1",
          table: "documents",
          rowId: "documents:1",
          status: "retained",
        },
      ],
      snapshots: [{ _id: "revisionMerge:1", revId: "revision:1", blobId: "blob:1" }],
    });
    await expect(
      fn.invoke(
        revisionRemove,
        { db: store.db },
        { table: "documents", rowId: "documents:2", revId: "revision:1", numItems: 10 },
      ),
    ).resolves.toEqual({ deleted: 0, isDone: true });
    expect(store.deleted).toEqual([]);
  });

  test("bounds the revision lineage walk instead of scanning every ancestor", async () => {
    const base = {
      groupId: "group:1",
      table: "documents",
      rowId: "documents:1",
      origin: "savepoint",
      deleted: false,
    };
    const length = 600;
    const chain = Array.from({ length }, (_, index) => ({
      ...base,
      _id: `revisions:chain:${index}`,
      revId: `chain:${index}`,
      status: "retained",
      createdAt: index + 3,
      ...(index + 1 < length ? { parentRevId: `chain:${index + 1}` } : {}),
    }));
    const store = database({
      revisions: [
        { ...base, _id: "revisions:1", revId: "revision:1", status: "retained", createdAt: 1 },
        {
          ...base,
          _id: "revisions:2",
          revId: "revision:2",
          status: "active",
          createdAt: 2,
          parentRevId: "chain:0",
        },
        ...chain,
      ],
    });
    let walked = 0;
    const db = {
      ...store.db,
      query: (table: string) => {
        const query = store.db.query(table);
        return {
          withIndex: (index: string, range?: (q: unknown) => unknown) => {
            if (table === "revisions" && index === "by_revid") walked += 1;
            return query.withIndex(index, range);
          },
        };
      },
    };

    // The bounded walk cannot prove the prior lineage misses this revision, so restore keeps the
    // revision's own parent rather than recording an edge that could close a cycle.
    const restored = await fn.invoke(
      revisionRestore,
      { db },
      { table: "documents", rowId: "documents:1", revId: "revision:1" },
    );
    // One read for the revision itself plus at most MAX_LINEAGE ancestors.
    expect(walked).toBeLessThanOrEqual(257);
    expect(restored).toMatchObject({
      revId: "revision:1",
      status: "active",
      parentRevId: undefined,
    });
  });

  test("document delete detaches merge state without removing its storage", async () => {
    const field = {
      _id: "field:1",
      _creationTime: 1,
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "doc",
      epoch: 1,
      headSeq: 3,
      projectionHash: "projection:3",
      payloads: 3,
      payloadBytes: 30,
      detached: false,
      createdAt: 1,
      updatedAt: 1,
    };
    const deleted: Array<{ table: string; id: string }> = [];
    const patches: Array<{ table: string; id: string; value: Record<string, unknown> }> = [];
    const inserted = new Map<string, Record<string, unknown>>();
    const db = {
      vars: { commitTs: 1 },
      query: (table: string) => ({
        withIndex: (_index: string, _range: unknown) => {
          const page = {
            order: (_order: string) => page,
            unique: async () => null,
            first: async () => null,
            take: async () => (table === "fields" ? [field] : []),
          };
          return page;
        },
      }),
      insert: async (table: string, value: Record<string, unknown>) => {
        const id = `${table}:1`;
        inserted.set(id, { _id: id, _creationTime: 1, ...value });
        return id;
      },
      get: async (tableOrId: string, id?: string) => inserted.get(id ?? tableOrId) ?? null,
      replace: async () => undefined,
      patch: async (table: string, id: string, value: Record<string, unknown>) => {
        patches.push({ table, id, value });
      },
      delete: async (table: string, id: string) => {
        deleted.push({ table, id });
      },
    };

    await fn.invoke(
      commit,
      { db, meta: transactionMeta(8 * 1024 * 1024) },
      {
        request: {
          replicaId: "00000000000000000000000000000001",
          commitSeq: 1n,
          consumedSeq: 0n,
          replayId: "replay:1",
          fingerprint: "fingerprint:1",
          logicalFingerprint: "logical:1",
          runtime: {
            schemaHash: "schema:1",
            moduleGraphHash: "modules:1",
            contractId: CURRENT_WIRE_CONTRACT_ID,
          },
          kind: "apply",
          verification: { kind: "ready", witnesses: [] },
          settlement: {
            mutationId: "mutation:1",
            inserts: [],
            schedules: [],
            uploads: [],
            revisions: [],
            outcome: "applied",
            result: null,
          },
          changes: [
            {
              op: "del",
              table: "documents",
              rowId: "documents:1",
              contentHash: "deleted:1",
            },
          ],
          merge: [],
          files: [],
        },
      },
    );

    expect({ deleted, patches }).toEqual({
      deleted: [],
      patches: [
        {
          table: "fields",
          id: "field:1",
          value: { detached: true, updatedAt: expect.any(Number) },
        },
      ],
    });
  });

  test("a direct hosted delete detaches the row's fields through the detach mutation", async () => {
    const field = {
      _id: "field:1",
      table: "documents",
      rowId: "documents:1",
      field: "body",
      detached: false,
    };
    const patches: Array<{ table: string; id: string; value: Record<string, unknown> }> = [];
    const db = {
      query: (table: string) => ({
        withIndex: () => ({ take: async () => (table === "fields" ? [field] : []) }),
      }),
      patch: async (table: string, id: string, value: Record<string, unknown>) => {
        patches.push({ table, id, value });
      },
    };
    await fn.invoke(detach, { db }, { rows: [{ table: "documents", rowId: "documents:1" }] });
    expect(patches).toEqual([
      { table: "fields", id: "field:1", value: { detached: true, updatedAt: expect.any(Number) } },
    ]);
  });

  test("exposes no compaction entry point to applications", async () => {
    const entry = embeddedComponentModules.merge;
    const merge = typeof entry === "function" ? await entry() : entry;
    expect(Object.keys(merge ?? {}).sort()).toEqual(["get", "list", "remove"]);
    expect(embeddedComponentModules["merge/compaction"]).toBeUndefined();
  });

  test("rejects active state and removes a detached field", async () => {
    const active = context({ field: { _id: "field:1", detached: false, epoch: 1 } });
    await expect(fn.invoke(remove, active.ctx, args)).rejects.toThrow("detached merge epoch");
    expect(active.deleted).toEqual([]);

    const detached = context({ field: { _id: "field:1", detached: true, epoch: 1 } });
    await expect(fn.invoke(remove, detached.ctx, args)).resolves.toEqual({
      deleted: 1,
      isDone: true,
    });
    expect(detached.deleted).toEqual([{ table: "fields", id: "field:1" }]);
  });

  test("preserves a blob while another checkpoint still references it", async () => {
    const state = context({
      field: { _id: "field:1", detached: true, epoch: 1 },
      checkpoints: [
        { _id: "checkpoint:1", fieldId: "field:1", epoch: 1, blobId: "blob:1" },
        { _id: "checkpoint:2", fieldId: "field:2", epoch: 1, blobId: "blob:1" },
      ],
      chunks: { "blob:1": ["chunk:1"] },
      blobs: ["blob:1"],
    });

    await expect(fn.invoke(remove, state.ctx, args)).resolves.toEqual({ deleted: 2, isDone: true });
    expect(state.deleted).toEqual([
      { table: "checkpoints", id: "checkpoint:1" },
      { table: "fields", id: "field:1" },
    ]);
    expect(state.blobs).toEqual(new Set(["blob:1"]));
    expect(state.chunks.get("blob:1")).toEqual(["chunk:1"]);
  });

  test("resumes bounded cleanup until unique blob chunks are gone", async () => {
    const state = context({
      field: { _id: "field:1", detached: true, epoch: 1 },
      checkpoints: [{ _id: "checkpoint:1", fieldId: "field:1", epoch: 1, blobId: "blob:1" }],
      chunks: { "blob:1": ["chunk:1", "chunk:2", "chunk:3"] },
      blobs: ["blob:1"],
    });

    await expect(fn.invoke(remove, state.ctx, { ...args, numItems: 4 })).resolves.toEqual({
      deleted: 4,
      isDone: false,
    });
    await expect(fn.invoke(remove, state.ctx, { ...args, numItems: 4 })).resolves.toEqual({
      deleted: 2,
      isDone: true,
    });
    expect(state.deleted).toEqual([
      { table: "blobs", id: "blob:1" },
      { table: "chunks", id: "chunk:1" },
      { table: "chunks", id: "chunk:2" },
      { table: "chunks", id: "chunk:3" },
      { table: "checkpoints", id: "checkpoint:1" },
      { table: "fields", id: "field:1" },
    ]);
  });

  test("reclaims chunks staged before a failed concurrent checkpoint completion", async () => {
    const state = context({
      field: { _id: "field:1", detached: true, epoch: 1 },
      checkpoints: [
        {
          _id: "checkpoint:1",
          fieldId: "field:1",
          epoch: 1,
          state: "failed",
          blobId: "blob:1",
        },
      ],
      chunks: { "blob:1": ["chunk:1", "chunk:2"] },
      blobs: ["blob:1"],
    });

    await expect(fn.invoke(remove, state.ctx, { ...args, numItems: 3 })).resolves.toEqual({
      deleted: 3,
      isDone: false,
    });
    await expect(fn.invoke(remove, state.ctx, { ...args, numItems: 3 })).resolves.toEqual({
      deleted: 2,
      isDone: true,
    });
    expect(state.deleted).toEqual([
      { table: "blobs", id: "blob:1" },
      { table: "chunks", id: "chunk:1" },
      { table: "chunks", id: "chunk:2" },
      { table: "checkpoints", id: "checkpoint:1" },
      { table: "fields", id: "field:1" },
    ]);
    expect(state.blobs).toEqual(new Set());
    expect(state.chunks.get("blob:1")).toEqual([]);
  });

  test("makes progress when unique blob cleanup is limited to one item", async () => {
    const state = context({
      field: { _id: "field:1", detached: true, epoch: 1 },
      checkpoints: [{ _id: "checkpoint:1", fieldId: "field:1", epoch: 1, blobId: "blob:1" }],
      blobs: ["blob:1"],
    });

    await expect(fn.invoke(remove, state.ctx, { ...args, numItems: 1 })).resolves.toEqual({
      deleted: 1,
      isDone: false,
    });
    await expect(fn.invoke(remove, state.ctx, { ...args, numItems: 1 })).resolves.toEqual({
      deleted: 1,
      isDone: false,
    });
    await expect(fn.invoke(remove, state.ctx, { ...args, numItems: 1 })).resolves.toEqual({
      deleted: 1,
      isDone: true,
    });
    expect(state.deleted).toEqual([
      { table: "blobs", id: "blob:1" },
      { table: "checkpoints", id: "checkpoint:1" },
      { table: "fields", id: "field:1" },
    ]);
  });

  test("restore advances the field epoch and removes nothing from the superseded one", async () => {
    const kept = (
      await structuralEffect({ effectId: "kept", actorId: "aa".repeat(16), counter: 1n, epoch: 1n })
    ).payload;
    const bytes = checkpointOf(kept);
    const hash = await bytesHash(bytes);
    const carried = rekeyUpdate(new Uint8Array(bytes), 2n).buffer;
    const carriedHash = await bytesHash(carried);
    expect(carriedHash).not.toBe(hash);
    const revision = {
      _id: "revisions:1",
      revId: "revision:1",
      groupId: "group:1",
      table: "documents",
      rowId: "documents:1",
      origin: "savepoint",
      status: "retained",
      deleted: false,
      value: { title: "draft" },
      createdAt: 1,
    };
    const field = {
      _id: "field:1",
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "doc",
      epoch: 1,
      detached: false,
    };
    const store = database({
      revisions: [revision],
      fields: [field],
      snapshots: [
        {
          _id: "revisionMerge:1",
          revId: "revision:1",
          field: "body",
          kind: "doc",
          blobId: "blob:1",
        },
      ],
      blobs: [{ _id: "blob:1", hash, bytes: bytes.byteLength, chunks: 1, state: "ready" }],
      chunks: [{ _id: "blobChunks:1", blobId: "blob:1", ordinal: 0, bytes, hash }],
    });

    await expect(
      fn.invoke(
        revisionRestore,
        { db: store.db },
        { table: "documents", rowId: "documents:1", revId: "revision:1" },
      ),
    ).resolves.toMatchObject({ revId: "revision:1", status: "active" });

    expect(store.patched).toEqual([
      {
        table: "fields",
        id: "field:1",
        value: { epoch: 2, detached: false, updatedAt: expect.any(Number) },
      },
      { table: "revisions", id: "revisions:1", value: { status: "active" } },
    ]);
    expect(store.inserted).toEqual([
      {
        table: "lineages",
        value: {
          table: "documents",
          rowId: "documents:1",
          field: "body",
          epoch: 2,
          key: expect.any(String),
          finalKey: expect.any(String),
        },
      },
      // The restored frames are carried into the new epoch, so the checkpoint is a new blob.
      { table: "blobs", value: expect.objectContaining({ hash: carriedHash }) },
      {
        table: "chunks",
        value: expect.objectContaining({ ordinal: 0, bytes: carried, hash: carriedHash }),
      },
      {
        table: "checkpoints",
        value: {
          fieldId: "field:1",
          epoch: 2,
          state: "ready",
          blobId: expect.any(String),
          bytes: carried.byteLength,
          hash: carriedHash,
          clock: expect.any(ArrayBuffer),
          createdAt: expect.any(Number),
          updatedAt: expect.any(Number),
        },
      },
    ]);
    expect(store.deleted).toEqual([]);
  });

  test("removes an epoch superseded by restore while the field stays active", async () => {
    const state = context({
      field: { _id: "field:1", detached: false, epoch: 2 },
      payloads: [
        { _id: "payload:1", fieldId: "field:1", epoch: 1 },
        { _id: "payload:2", fieldId: "field:1", epoch: 2 },
        { _id: "payload:3", fieldId: "field:2", epoch: 1 },
      ],
      checkpoints: [
        { _id: "checkpoint:1", fieldId: "field:1", epoch: 1, blobId: "blob:1" },
        { _id: "checkpoint:2", fieldId: "field:1", epoch: 2, state: "ready", blobId: "blob:2" },
      ],
      chunks: { "blob:1": ["chunk:1"], "blob:2": ["chunk:2"] },
      blobs: ["blob:1", "blob:2"],
    });

    await expect(fn.invoke(remove, state.ctx, { ...args, expectedEpoch: 1 })).resolves.toEqual({
      deleted: 4,
      isDone: true,
    });
    expect(state.deleted).toEqual([
      { table: "effects", id: "payload:1" },
      { table: "blobs", id: "blob:1" },
      { table: "chunks", id: "chunk:1" },
      { table: "checkpoints", id: "checkpoint:1" },
    ]);
    expect(state.checkpoints).toEqual([
      { _id: "checkpoint:2", fieldId: "field:1", epoch: 2, state: "ready", blobId: "blob:2" },
    ]);
    expect(state.payloads).toEqual([
      { _id: "payload:2", fieldId: "field:1", epoch: 2 },
      { _id: "payload:3", fieldId: "field:2", epoch: 1 },
    ]);
    expect(state.blobs).toEqual(new Set(["blob:2"]));
  });

  test("keeps the current epoch readable and mergeable after its predecessor is removed", async () => {
    const field = {
      _id: "field:1",
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "doc",
      epoch: 2,
      detached: false,
    };
    const state = context({
      field,
      payloads: [
        { _id: "payload:1", fieldId: "field:1", epoch: 1 },
        { _id: "payload:2", fieldId: "field:1", epoch: 2 },
        { _id: "payload:3", fieldId: "field:2", epoch: 1 },
      ],
      checkpoints: [
        { _id: "checkpoint:1", fieldId: "field:1", epoch: 1, blobId: "blob:1" },
        { _id: "checkpoint:2", fieldId: "field:1", epoch: 2, state: "ready", blobId: "blob:2" },
      ],
      chunks: { "blob:1": ["chunk:1"], "blob:2": ["chunk:2"] },
      blobs: ["blob:1", "blob:2"],
    });

    await expect(fn.invoke(remove, state.ctx, { ...args, expectedEpoch: 1 })).resolves.toEqual({
      deleted: 4,
      isDone: true,
    });

    expect(await new Fields(forged<QueryCtx>(state.ctx)).value(forged(field))).toEqual({
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "doc",
      epoch: 2,
      detached: false,
      compaction: { state: "complete", bytes: 128 },
    });
    expect(state.payloads).toEqual([
      { _id: "payload:2", fieldId: "field:1", epoch: 2 },
      { _id: "payload:3", fieldId: "field:2", epoch: 1 },
    ]);
    expect(state.chunks.get("blob:2")).toEqual(["chunk:2"]);
  });

  test("retrying a superseded epoch removal is a no-op", async () => {
    const state = context({
      field: { _id: "field:1", detached: false, epoch: 2 },
      payloads: [{ _id: "payload:1", fieldId: "field:1", epoch: 1 }],
      checkpoints: [{ _id: "checkpoint:1", fieldId: "field:1", epoch: 1 }],
    });

    await expect(fn.invoke(remove, state.ctx, { ...args, expectedEpoch: 1 })).resolves.toEqual({
      deleted: 2,
      isDone: true,
    });
    await expect(fn.invoke(remove, state.ctx, { ...args, expectedEpoch: 1 })).resolves.toEqual({
      deleted: 0,
      isDone: true,
    });
    expect(state.deleted).toEqual([
      { table: "effects", id: "payload:1" },
      { table: "checkpoints", id: "checkpoint:1" },
    ]);
  });

  test("rejects the current epoch of an active field and any unreached epoch", async () => {
    const active = context({
      field: { _id: "field:1", detached: false, epoch: 2 },
      payloads: [{ _id: "payload:2", fieldId: "field:1", epoch: 2 }],
      checkpoints: [{ _id: "checkpoint:2", fieldId: "field:1", epoch: 2 }],
    });
    await expect(fn.invoke(remove, active.ctx, { ...args, expectedEpoch: 2 })).rejects.toThrow(
      "detached merge epoch",
    );
    expect(active.deleted).toEqual([]);

    const ahead = context({ field: { _id: "field:1", detached: true, epoch: 2 } });
    await expect(fn.invoke(remove, ahead.ctx, { ...args, expectedEpoch: 3 })).rejects.toThrow(
      "detached merge epoch",
    );
    expect(ahead.deleted).toEqual([]);
  });

  test("keeps a deduplicated capture readable when it lands mid removal", async () => {
    const bytes = new Uint8Array([4, 5, 6]).buffer;
    const hash = await bytesHash(bytes);
    const state = context({
      field: { _id: "field:1", detached: false, epoch: 2 },
      checkpoints: [
        { _id: "checkpoint:1", fieldId: "field:1", epoch: 1, state: "ready", blobId: "blob:1" },
      ],
      chunks: { "blob:1": ["chunk:1"] },
      blobs: [{ _id: "blob:1", hash, bytes: 3, chunks: 1, state: "ready" }],
    });

    await expect(
      fn.invoke(remove, state.ctx, { ...args, expectedEpoch: 1, numItems: 1 }),
    ).resolves.toEqual({ deleted: 1, isDone: false });

    const created = await fn.invoke(revisionCreateReplay, state.ctx, {
      table: "documents",
      rowId: "documents:1",
      value: { title: "draft" },
      deleted: false,
      replay: { mutationId: "mutation:1", ordinal: 0, createdAt: 1 },
      snapshots: [{ field: "body", kind: "doc", bytes, hash }],
    });

    await expect(
      fn.invoke(remove, state.ctx, { ...args, expectedEpoch: 1, numItems: 8 }),
    ).resolves.toEqual({ deleted: 2, isDone: true });

    const snapshots = await fn.invoke(revisionRestoreRead, state.ctx, {
      table: "documents",
      rowId: "documents:1",
      revId: at(created, "revId"),
    });
    expect(new Uint8Array(buffer(at(snapshots, 0, "bytes")))).toEqual(new Uint8Array(bytes));
    expect(state.store.table("snapshots")[0]?.blobId).not.toBe("blob:1");
  });

  test("never adopts a blob whose bytes a removal already released", async () => {
    const bytes = new Uint8Array([1, 1, 2]).buffer;
    const hash = await bytesHash(bytes);
    const state = context({
      field: { _id: "field:1", detached: false, epoch: 2 },
      checkpoints: [
        { _id: "checkpoint:1", fieldId: "field:1", epoch: 1, state: "ready", blobId: "blob:1" },
      ],
      chunks: { "blob:1": ["chunk:1", "chunk:2"] },
      blobs: [{ _id: "blob:1", hash, bytes: 3, chunks: 2, state: "ready" }],
    });
    const capture = {
      table: "documents",
      rowId: "documents:1",
      value: { title: "draft" },
      deleted: false,
      replay: { mutationId: "mutation:1", ordinal: 0, createdAt: 1 },
      snapshots: [{ field: "body", kind: "doc", bytes, hash }],
    };

    await expect(
      fn.invoke(remove, state.ctx, { ...args, expectedEpoch: 1, numItems: 1 }),
    ).resolves.toEqual({ deleted: 1, isDone: false });
    await fn.invoke(revisionCreateReplay, state.ctx, capture);
    expect(state.store.table("snapshots")[0].blobId).not.toBe("blob:1");

    const staging = context({
      field: null,
      blobs: [{ _id: "blob:9", hash, bytes: 3, chunks: 1, state: "staging" }],
    });
    await expect(fn.invoke(revisionCreateReplay, staging.ctx, capture)).rejects.toThrow(
      "Revision blob is unavailable.",
    );
  });

  test("starts each requested row field lookup before any lookup resolves", async () => {
    const started: string[] = [];
    const releases: Array<() => void> = [];
    let gateOpen = false;
    const store = database(
      {
        fields: [
          {
            _id: "field:1",
            table: "documents",
            rowId: "documents:1",
            field: "body",
            kind: "text",
            epoch: 1,
            detached: true,
          },
          {
            _id: "field:2",
            table: "documents",
            rowId: "documents:2",
            field: "body",
            kind: "text",
            epoch: 1,
            detached: true,
          },
        ],
      },
      {
        beforeFieldsTake: (rowId) => {
          started.push(rowId);
          if (gateOpen) return;
          return new Promise<void>((resolve) => releases.push(resolve));
        },
      },
    );
    const pending = fn.invoke(
      materialize,
      { db: store.db },
      {
        rows: [
          { table: "documents", rowId: "documents:1", fields: ["body"] },
          { table: "documents", rowId: "documents:2", fields: ["body"] },
        ],
      },
    );
    try {
      expect(started).toEqual(["documents:1", "documents:2"]);
    } finally {
      gateOpen = true;
      for (const release of releases) release();
    }
    await expect(pending).resolves.toEqual([
      { table: "documents", rowId: "documents:1", values: {} },
      { table: "documents", rowId: "documents:2", values: {} },
    ]);
  });

  test("deduplicates one row's disjoint fields in first-seen order", async () => {
    const started: string[] = [];
    const store = database(
      {
        fields: [
          {
            _id: "field:1",
            table: "documents",
            rowId: "documents:1",
            field: "body",
            kind: "text",
            epoch: 1,
            detached: false,
          },
          {
            _id: "field:2",
            table: "documents",
            rowId: "documents:1",
            field: "title",
            kind: "text",
            epoch: 1,
            detached: false,
          },
        ],
        effects: [
          {
            _id: "effect:1",
            fieldId: "field:1",
            epoch: 1,
            state: "applied",
            appendCursor: "00000000000000000001:effect",
            bytes: new Uint8Array([1]).buffer,
          },
          {
            _id: "effect:2",
            fieldId: "field:2",
            epoch: 1,
            state: "applied",
            appendCursor: "00000000000000000002:effect",
            bytes: new Uint8Array([2, 3]).buffer,
          },
        ],
      },
      { beforeFieldsTake: (rowId) => void started.push(rowId) },
    );

    await expect(
      materializeRows(store, [
        { table: "documents", rowId: "documents:1", fields: ["body"] },
        { table: "documents", rowId: "documents:1", fields: ["title"] },
      ]),
    ).resolves.toEqual([
      {
        table: "documents",
        rowId: "documents:1",
        values: {
          body: { sources: 1, bytes: 1 },
          title: { sources: 1, bytes: 2 },
        },
      },
    ]);
    expect(started).toEqual(["documents:1"]);
  });

  test("keeps checkpoint first and paged effect rows ordered without skips", async () => {
    const store = database({
      fields: [
        {
          _id: "field:1",
          table: "documents",
          rowId: "documents:1",
          field: "body",
          kind: "text",
          epoch: 1,
          detached: false,
        },
      ],
      checkpoints: [
        {
          _id: "checkpoint:1",
          fieldId: "field:1",
          epoch: 1,
          state: "ready",
          blobId: "blob:1",
        },
      ],
      blobs: [{ _id: "blob:1", state: "ready" }],
      chunks: [{ _id: "chunk:1", blobId: "blob:1", ordinal: 0, bytes: new Uint8Array([7]).buffer }],
      effects: [
        {
          _id: "effect:staged",
          fieldId: "field:1",
          epoch: 1,
          state: "staged",
          appendCursor: "00000000000000000002:effect",
          bytes: new Uint8Array([99]).buffer,
        },
        {
          _id: "effect:optional",
          fieldId: "field:1",
          epoch: 1,
          state: "applied",
          bytes: new Uint8Array([98]).buffer,
        },
        {
          _id: "effect:1",
          fieldId: "field:1",
          epoch: 1,
          state: "applied",
          appendCursor: "00000000000000000001:effect",
          bytes: new Uint8Array([1]).buffer,
        },
        {
          _id: "effect:3",
          fieldId: "field:1",
          epoch: 1,
          state: "applied",
          appendCursor: "00000000000000000003:effect",
          bytes: new Uint8Array([2, 3]).buffer,
        },
      ],
    });

    await expect(
      materializeRows(store, [{ table: "documents", rowId: "documents:1", fields: ["body"] }]),
    ).resolves.toEqual([
      {
        table: "documents",
        rowId: "documents:1",
        values: { body: { sources: 3, bytes: 4 } },
      },
    ]);
    expect(store.effectIteratorCalls()).toBe(1);
    expect(store.effectIteratorRows()).toBe(4);
  });

  test("reports a failed field lookup in request order", async () => {
    let rejectFirst!: (reason: Error) => void;
    const first = new Promise<void>((_, reject) => {
      rejectFirst = reject;
    });
    const firstError = new Error("first field lookup failed");
    const secondError = new Error("second field lookup failed");
    const store = database(
      {},
      {
        beforeFieldsTake: (rowId) =>
          rowId === "documents:1" ? first.then(() => undefined) : Promise.reject(secondError),
      },
    );
    const pending = materializeRows(store, [
      { table: "documents", rowId: "documents:1", fields: ["body"] },
      { table: "documents", rowId: "documents:2", fields: ["body"] },
    ]);
    rejectFirst(firstError);
    await expect(pending).rejects.toBe(firstError);

    const tooManyFields = Array.from({ length: 65 }, (_, index) => ({
      _id: `field:${index}`,
      table: "documents",
      rowId: "documents:1",
      field: `field${index}`,
      kind: "text",
      epoch: 1,
      detached: true,
    }));
    const cardinalityStore = database(
      { fields: tooManyFields },
      {
        beforeFieldsTake: (rowId) =>
          rowId === "documents:2" ? Promise.reject(secondError) : undefined,
      },
    );
    await expect(
      materializeRows(cardinalityStore, [
        { table: "documents", rowId: "documents:1", fields: ["body"] },
        { table: "documents", rowId: "documents:2", fields: ["body"] },
      ]),
    ).rejects.toThrow("merge materialization row has too many fields.");
  });

  test("rejects materialization row and field bounds before reading fields", async () => {
    await expect(
      materializeRows(
        database({}),
        Array.from({ length: 129 }, (_, index) => ({
          table: "documents",
          rowId: `documents:${index}`,
          fields: ["body"],
        })),
      ),
    ).rejects.toThrow("merge materialization exceeds its row bound.");
    await expect(
      materializeRows(database({}), [
        {
          table: "documents",
          rowId: "documents:1",
          fields: Array.from({ length: 129 }, (_, i) => `field${i}`),
        },
      ]),
    ).rejects.toThrow("merge materialization exceeds its field bound; fields count per row.");
  });

  test("serializes bigint and nested bytes safely while enforcing read bytes", async () => {
    const field = {
      _id: "field:1",
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "text",
      epoch: 1,
      detached: false,
    };
    const effect = (index: number, bytes: ArrayBuffer, intent: unknown) => ({
      _id: `effect:${index}`,
      fieldId: "field:1",
      epoch: 1,
      state: "applied",
      appendCursor: `${String(index).padStart(20, "0")}:effect`,
      bytes,
      intent,
    });
    const intent = { count: 1n, nested: { bytes: new Uint8Array([1, 2, 3]).buffer } };
    await expect(
      materializeRows(
        database({ fields: [field], effects: [effect(0, new Uint8Array([1]).buffer, intent)] }),
        [{ table: "documents", rowId: "documents:1", fields: ["body"] }],
      ),
    ).resolves.toEqual([
      {
        table: "documents",
        rowId: "documents:1",
        values: { body: { sources: 1, bytes: 1 } },
      },
    ]);

    const megabyte = new Uint8Array(1024 * 1024).buffer;
    const effects = Array.from({ length: 11 }, (_, index) =>
      effect(index, megabyte, index === 0 ? { nested: { bytes: megabyte } } : intent),
    );
    await expect(
      materializeRows(
        database({ fields: [field], effects }, { transactionBytes: 16 * 1024 * 1024 }),
        [{ table: "documents", rowId: "documents:1", fields: ["body"] }],
      ),
    ).rejects.toThrow("merge materialization bytes exceed their bound for one field.");
  });

  test("rejects effect and byte bounds without changing their errors", async () => {
    const field = {
      _id: "field:1",
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "text",
      epoch: 1,
      detached: false,
    };
    const effect = (
      index: number,
      bytes: ArrayBuffer,
      fieldId = "field:1",
      intent: unknown = { op: "test" },
    ) => ({
      _id: `effect:${fieldId}:${index}`,
      fieldId,
      epoch: 1,
      state: "applied",
      appendCursor: `${String(index).padStart(20, "0")}:effect`,
      bytes,
      intent,
    });
    await expect(
      materializeRows(
        database({
          fields: [field],
          effects: Array.from({ length: 8191 }, (_, i) => effect(i, new Uint8Array([1]).buffer)),
        }),
        [{ table: "documents", rowId: "documents:1", fields: ["body"] }],
      ),
    ).resolves.toEqual([
      {
        table: "documents",
        rowId: "documents:1",
        values: { body: { sources: 8191, bytes: 8191 } },
      },
    ]);
    await expect(
      materializeRows(
        database({
          fields: [field],
          effects: Array.from({ length: 8192 }, (_, i) => effect(i, new Uint8Array([1]).buffer)),
        }),
        [{ table: "documents", rowId: "documents:1", fields: ["body"] }],
      ),
    ).rejects.toThrow("merge materialization exceeds its effect bound for one field.");
    const oversized = new Uint8Array(2048).buffer;
    await expect(
      materializeRows(
        database({
          fields: [field],
          effects: Array.from({ length: 8190 }, (_, i) => effect(i, oversized)),
        }),
        [{ table: "documents", rowId: "documents:1", fields: ["body"] }],
      ),
    ).rejects.toThrow("merge materialization bytes exceed their bound for one field.");

    const domainOversized = new Uint8Array(13 * 1024 * 1024).buffer;
    await expect(
      materializeRows(
        database(
          { fields: [field], effects: [effect(0, domainOversized)] },
          { transactionBytes: 16 * 1024 * 1024 },
        ),
        [{ table: "documents", rowId: "documents:1", fields: ["body"] }],
      ),
    ).rejects.toThrow("merge materialization bytes exceed their bound for one field.");

    const titleField = { ...field, _id: "field:2", field: "title" };
    const sevenMiB = new Uint8Array(7 * 1024 * 1024).buffer;
    const sixMiB = new Uint8Array(6 * 1024 * 1024).buffer;
    await expect(
      materializeRows(
        database({
          fields: [field, titleField],
          effects: [effect(0, sevenMiB), effect(0, sixMiB, "field:2")],
        }),
        [{ table: "documents", rowId: "documents:1", fields: ["body", "title"] }],
      ),
    ).rejects.toThrow(
      "merge materialization exhausted its row byte budget across the requested fields; materialize fewer fields per read.",
    );

    const dualOverflow = new Uint8Array(13 * 1024 * 1024).buffer;
    await expect(
      materializeRows(
        database({
          fields: [field, titleField],
          effects: [effect(0, dualOverflow), effect(0, dualOverflow, "field:2")],
        }),
        [{ table: "documents", rowId: "documents:1", fields: ["body", "title"] }],
      ),
    ).rejects.toThrow("merge materialization bytes exceed their bound for one field.");
  });

  test("materializes a field whose lifetime effects exceed the bound but whose tail is small", async () => {
    // MAX_MATERIALIZE_EFFECTS is 8191. Folding a checkpoint never deletes causal history, so an
    // active field keeps every applied effect forever; the bound may only cover the
    // post-checkpoint tail.
    const lifetime = 8_300;
    const payloads = Array.from({ length: lifetime }, (_, index) => ({
      _id: `payload:${index}`,
      state: "applied",
      fieldId: "field:1",
      epoch: 1,
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "text",
      appendCursor: `${String(index + 1).padStart(20, "0")}:effect`,
      bytes: new Uint8Array([index % 251]).buffer,
    }));
    const store = materializeStore({
      effects: payloads,
      checkpoint: {
        _id: "checkpoint:1",
        fieldId: "field:1",
        epoch: 1,
        state: "ready",
        throughCursor: payloads[lifetime - 4].appendCursor,
        blobId: "blob:1",
      },
      chunks: [
        { _id: "chunk:1", blobId: "blob:1", ordinal: 0, bytes: new Uint8Array([7, 7]).buffer },
      ],
    });

    await expect(materializeBody(store)).resolves.toEqual([
      { table: "documents", rowId: "documents:1", values: { body: { sources: 4, bytes: 5 } } },
    ]);
  });

  test("pulls an undisclosed field as a lazy manifest without reading its history", async () => {
    const payloads = Array.from({ length: 3 }, (_, index) => ({
      _id: `payload:${index}`,
      state: "applied",
      fieldId: "field:1",
      epoch: 1,
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "text",
      effectId: `effect:${index}`,
      actorId: SEED_ACTOR,
      hash: `hash:${index}`,
      appendCursor: BigInt(index + 1),
      _creationTime: Date.now(),
      bytes: new Uint8Array([index % 251]).buffer,
    }));
    const store = materializeStore({
      effects: payloads,
      checkpoint: {
        _id: "checkpoint:1",
        fieldId: "field:1",
        epoch: 1,
        state: "ready",
        throughCursor: 1n,
        blobId: "blob:1",
        bytes: 2,
        hash: "checkpoint-hash",
      },
      chunks: [
        { _id: "chunk:1", blobId: "blob:1", ordinal: 0, bytes: new Uint8Array([7, 7]).buffer },
      ],
    });
    const request = (disclosedFields?: string[]) => ({
      runtime: {
        schemaHash: "schema",
        moduleGraphHash: "modules",
        contractId: CURRENT_WIRE_CONTRACT_ID,
      },
      rows: [
        {
          table: "documents",
          rowId: "documents:1",
          fields: { _id: "documents:1" },
          mergeFields: ["body"],
          ...(disclosedFields === undefined ? {} : { disclosedFields }),
        },
      ],
    });

    const disclosed = at(await fn.invoke(pull, { db: store.db }, request()), "merge");
    expect(disclosed).toEqual([
      expect.objectContaining({
        field: "body",
        epoch: 1,
        latestCursor: expect.any(String),
        recent: expect.anything(),
      }),
    ]);
    expect(at(disclosed, 0)).not.toHaveProperty("lazy");

    const effectQueries = store.queries("effects");
    const lazy = at(await fn.invoke(pull, { db: store.db }, request([])), "merge");
    expect(lazy).toEqual([
      {
        table: "documents",
        rowId: "documents:1",
        field: "body",
        kind: "text",
        epoch: 1,
        lazy: true,
      },
    ]);
    expect(store.queries("effects")).toBe(effectQueries);
    expect(store.queries("checkpoints")).toBe(1);
  });

  test("imports a checkpoint spanning several chunks as one source, not one import per chunk", async () => {
    const payloads = Array.from({ length: 3 }, (_, index) => ({
      _id: `payload:${index}`,
      state: "applied",
      fieldId: "field:1",
      epoch: 1,
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "text",
      appendCursor: `${String(index + 1).padStart(20, "0")}:effect`,
      bytes: new Uint8Array([index]).buffer,
    }));
    const store = materializeStore({
      effects: payloads,
      checkpoint: {
        _id: "checkpoint:1",
        fieldId: "field:1",
        epoch: 1,
        state: "ready",
        blobId: "blob:1",
      },
      chunks: [0, 1, 2].map((ordinal) => ({
        _id: `chunk:${ordinal}`,
        blobId: "blob:1",
        ordinal,
        bytes: new Uint8Array([ordinal, ordinal]).buffer,
      })),
    });

    await expect(materializeBody(store)).resolves.toEqual([
      { table: "documents", rowId: "documents:1", values: { body: { sources: 4, bytes: 9 } } },
    ]);
  });
});

function materializeStore(input: { checkpoint: Row; effects: Row[]; chunks: Row[] }) {
  return database({
    fields: [
      {
        _id: "field:1",
        table: "documents",
        rowId: "documents:1",
        field: "body",
        kind: "text",
        epoch: 1,
        detached: false,
      },
    ],
    checkpoints: [input.checkpoint],
    effects: input.effects,
    blobs: [blobRow("blob:1")],
    chunks: input.chunks,
  });
}

function materializeRows(
  store: ReturnType<typeof database>,
  rows: Array<{ table: string; rowId: string; fields: string[] }>,
) {
  return fn.invoke(materialize, { db: store.db }, { rows });
}

function materializeBody(store: ReturnType<typeof database>) {
  return materializeRows(store, [{ table: "documents", rowId: "documents:1", fields: ["body"] }]);
}

const SEED_ACTOR = "73656564000000000000000000000001";

type CommitEffect = {
  effectId: string;
  actorId: string;
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "set" | "doc";
  payload: ArrayBuffer;
  hash: string;
  intent: unknown;
};

async function commitEffect(input: {
  effectId: string;
  field: string;
  kind: "text" | "count" | "set" | "doc";
  actorId: string;
  intent: unknown;
}): Promise<CommitEffect> {
  const payload = new Uint8Array([1, 2, 3, 4]).buffer;
  return {
    effectId: input.effectId,
    actorId: input.actorId,
    table: "documents",
    rowId: "documents:1",
    field: input.field,
    kind: input.kind,
    payload,
    hash: await bytesHash(payload),
    intent: input.intent,
  };
}

/**
 * A canonical structural update: one group by `actorId` at `counter`, standing on `context`,
 * assigning one root key. The application-authorized intent is the update's own digest.
 */
async function structuralEffect(input: {
  effectId: string;
  actorId: string;
  counter: bigint;
  epoch?: bigint;
  context?: Array<{ actorId: string; counter: bigint; height: bigint }>;
  field?: string;
}): Promise<CommitEffect> {
  const epoch = input.epoch ?? 0n;
  const context = (input.context ?? []).map((leaf) => ({
    actor: unhex(leaf.actorId),
    counter: leaf.counter,
    height: leaf.height,
  }));
  const groupId = new Uint8Array(24);
  groupId.set(unhex(input.actorId));
  new DataView(groupId.buffer).setBigUint64(16, input.counter, false);
  const author = new GroupAuthor(
    {
      groupId,
      epoch,
      authorContextRoot: unhex(claimedContextRoot(epoch, context)),
      authorContext: context,
    },
    "map",
  );
  author.mapAssign(null, `k${input.counter}`, { kind: "string", value: "v" });
  const frame = author.finish().bytes;
  const payload = new Uint8Array(frame).slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: input.effectId,
    actorId: input.actorId,
    table: "documents",
    rowId: "documents:1",
    field: input.field ?? "body",
    kind: "doc",
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

function commitRequest(merge: CommitEffect[], witnesses: unknown[] = []) {
  return {
    kind: "apply",
    replicaId: "00000000000000000000000000000001",
    commitSeq: 1n,
    consumedSeq: 0n,
    replayId: "replay:1",
    fingerprint: "fingerprint:1",
    logicalFingerprint: "logical:1",
    tokenHash: "token:1",
    runtime: {
      schemaHash: "schema:1",
      moduleGraphHash: "modules:1",
      contractId: CURRENT_WIRE_CONTRACT_ID,
    },
    verification: { kind: "ready", witnesses },
    settlement: {
      mutationId: "mutation:1",
      inserts: [],
      schedules: [],
      uploads: [],
      revisions: [],
      outcome: "applied",
      result: null,
    },
    changes: [],
    merge,
    files: [],
  };
}

// `db.vars.commitTs` is the real unresolved placeholder a Convex mutation hands a handler, not a
// number: a fixture that substitutes a number hides every misuse that stringifies it.
function transactionMeta(bytesWritten: number) {
  return {
    getTransactionMetrics: async () => ({ bytesWritten: { remaining: bytesWritten, used: 0 } }),
  };
}

function commitContext(store = database({})) {
  return {
    db: { ...store.db, vars: { commitTs: commitTsPlaceholder }, replace: async () => undefined },
    meta: transactionMeta(8 * 1024 * 1024),
    scheduler: { runAfter: async () => undefined },
  };
}

async function settleEffects(effects: CommitEffect[]) {
  engines.created.length = 0;
  return await fn.invoke(commit, commitContext(), {
    request: commitRequest(effects),
  });
}

describe("merge verification engine", () => {
  test("persists derived hosted lineages and reconciles each provisional identity once", async () => {
    const fixtureBytes = readFileSync(
      new URL("../../../../protocol/merge/hosted/lineage.json", import.meta.url),
    );
    const fixture = JSON.parse(fixtureBytes.toString("utf8"));
    for (const inserted of [false, true]) {
      const store = database({});
      const ctx = {
        db: {
          ...store.db,
          vars: { commitTs: commitTsPlaceholder },
          replace: async () => undefined,
        },
        meta: transactionMeta(8 * 1024 * 1024),
        auth: { getUserIdentity: async () => ({ tokenIdentifier: fixture.tokenIdentifier }) },
      };
      const effect = {
        ...(await commitEffect({
          effectId: "lineage:first",
          field: fixture.field,
          kind: "doc",
          actorId: SEED_ACTOR,
          intent: { op: "initialize" },
        })),
        table: fixture.table,
        rowId: fixture.rowId,
      };
      const request = {
        ...commitRequest([effect]),
        identity: "namespace-not-canonical-authority",
        settlement: {
          ...commitRequest([]).settlement,
          mutationId: fixture.mutationId,
          inserts: inserted
            ? [{ ordinal: fixture.insertOrdinal, table: fixture.table, id: fixture.rowId }]
            : [],
        },
      };
      await store.transaction(() => fn.invoke(commit, ctx, { request }));
      const [lineage] = store.table("lineages");
      expect(lineage).toEqual({
        _id: expect.any(String),
        _creationTime: expect.any(Number),
        table: fixture.table,
        rowId: fixture.rowId,
        field: fixture.field,
        key: inserted ? fixture.expected.provisionalKey : fixture.expected.finalKey,
        finalKey: fixture.expected.finalKey,
        epoch: 0,
      });
      const saved = structuredClone(lineage);
      const field = first(store.table("fields"));
      await store.db.patch("fields", field._id, { epoch: fixture.restoredEpoch });
      await store.db.patch("lineages", text(at(lineage, "_id")), { epoch: fixture.restoredEpoch });
      const next = {
        ...request,
        replayId: "lineage:retry",
        settlement: { ...request.settlement, mutationId: "lineage:next", inserts: [] },
        merge: [{ ...effect, effectId: "lineage:next" }],
      };
      await store.transaction(() => fn.invoke(commit, ctx, { request: next }));
      expect(store.table("lineages")).toEqual([{ ...saved, epoch: fixture.restoredEpoch }]);
      if (inserted) {
        const before = structuredClone([
          store.table("lineages"),
          store.table("fields"),
          store.table("mutations"),
        ]);
        const conflict = {
          ...request,
          identity: "different-namespace-same-authenticated-authority",
          replayId: "lineage:conflict",
          merge: [{ ...effect, effectId: "lineage:conflict", rowId: fixture.conflictingRowId }],
          settlement: {
            ...request.settlement,
            inserts: [
              {
                ordinal: fixture.insertOrdinal,
                table: fixture.table,
                id: fixture.conflictingRowId,
              },
            ],
          },
        };
        await expect(
          store.transaction(() => fn.invoke(commit, ctx, { request: conflict })),
        ).rejects.toThrow("provisional lineage already resolves");
        expect([store.table("lineages"), store.table("fields"), store.table("mutations")]).toEqual(
          before,
        );
      }
      await store.db.patch("fields", field._id, { detached: true });
      await store.transaction(() =>
        fn.invoke(remove, ctx, {
          table: fixture.table,
          rowId: fixture.rowId,
          field: fixture.field,
          expectedEpoch: fixture.restoredEpoch,
          numItems: 1024,
        }),
      );
      expect(store.table("fields")).toHaveLength(0);
      expect(store.table("lineages")).toEqual([{ ...saved, epoch: fixture.restoredEpoch + 1 }]);
      const recreated = {
        ...next,
        replayId: "lineage:recreated",
        settlement: { ...next.settlement, mutationId: "lineage:recreated" },
        merge: [{ ...effect, effectId: "lineage:recreated" }],
      };
      await store.transaction(() => fn.invoke(commit, ctx, { request: recreated }));
      expect(first(store.table("fields")).epoch).toBe(fixture.restoredEpoch + 1);
      expect(store.table("lineages")).toEqual([{ ...saved, epoch: fixture.restoredEpoch + 1 }]);
    }
  });
  test("rejects ambiguous or noncanonical settlement insert ordinals atomically", async () => {
    const fixture = JSON.parse(
      readFileSync(
        new URL("../../../../protocol/merge/hosted/lineage.json", import.meta.url),
        "utf8",
      ),
    );
    const effect = {
      ...(await commitEffect({
        effectId: "lineage:ambiguous",
        field: fixture.field,
        kind: "doc",
        actorId: SEED_ACTOR,
        intent: { op: "initialize" },
      })),
      table: fixture.table,
      rowId: fixture.rowId,
    };
    for (const invalid of fixture.invalidSettlements) {
      const store = database({});
      const ctx = {
        db: {
          ...store.db,
          vars: { commitTs: commitTsPlaceholder },
          replace: async () => undefined,
        },
        meta: transactionMeta(8 * 1024 * 1024),
        auth: { getUserIdentity: async () => ({ tokenIdentifier: fixture.tokenIdentifier }) },
      };
      const request = {
        ...commitRequest([effect]),
        replayId: `lineage:ambiguous:${invalid.name}`,
        settlement: {
          ...commitRequest([]).settlement,
          mutationId: fixture.mutationId,
          inserts: invalid.inserts,
        },
      };
      await expect(
        store.transaction(() => fn.invoke(commit, ctx, { request })),
        invalid.name,
      ).rejects.toThrow(invalid.error);
      expect([store.table("lineages"), store.table("fields"), store.table("mutations")]).toEqual([
        [],
        [],
        [],
      ]);
    }
  });
  test("rejects lineage epoch rollback and overflow without patching", async () => {
    const fixture = JSON.parse(
      readFileSync(
        new URL("../../../../protocol/merge/hosted/lineage.json", import.meta.url),
        "utf8",
      ),
    );
    const lineage = {
      _id: "lineage:1",
      _creationTime: 1,
      table: fixture.table,
      rowId: fixture.rowId,
      field: fixture.field,
      key: fixture.expected.provisionalKey,
      finalKey: fixture.expected.finalKey,
      epoch: fixture.restoredEpoch,
    };
    const store = database({ lineages: [lineage] });
    const address = { table: fixture.table, rowId: fixture.rowId, field: fixture.field };
    await expect(
      new Lineage(forged({ db: store.db })).ensure(address, fixture.restoredEpoch - 1),
    ).rejects.toThrow("cannot go backwards");
    await expect(
      new Lineage(forged({ db: store.db })).ensure(address, Number.MAX_SAFE_INTEGER + 1),
    ).rejects.toThrow("epoch is invalid");
    expect(store.table("lineages")).toEqual([lineage]);
    expect(store.patched).toEqual([]);
  });
  test("settles a doc initialize effect through the field engine", async () => {
    const settlement = await settleEffects([
      await commitEffect({
        effectId: "effect:1",
        field: "body",
        kind: "doc",
        actorId: SEED_ACTOR,
        intent: { op: "initialize", value: {} },
      }),
    ]);
    expect(pluck(at(settlement, "merge"), "effectId")).toEqual(["effect:1"]);
    expect(engines.created).toEqual(["field"]);
  });

  test.each(["7", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "00000000000000000000000000000000"])(
    "rejects noncanonical merge actor ID %s",
    async (actorId) => {
      await expect(
        settleEffects([
          await commitEffect({
            effectId: "effect:invalid-actor",
            field: "body",
            kind: "text",
            actorId,
            intent: { op: "splice", index: 0, delete: 0, insert: "x" },
          }),
        ]),
      ).rejects.toThrow("merge actor ID must be a nonzero lowercase 32-hex string");
    },
  );

  test("shares one engine between a doc initialize and a later scalar effect", async () => {
    const settlement = await settleEffects([
      await commitEffect({
        effectId: "effect:1",
        field: "body",
        kind: "doc",
        actorId: SEED_ACTOR,
        intent: { op: "initialize", value: {} },
      }),
      await commitEffect({
        effectId: "effect:2",
        field: "title",
        kind: "text",
        actorId: "00000000000000000000000000000042",
        intent: { op: "splice", index: 0, delete: 0, insert: "hi" },
      }),
    ]);
    expect(pluck(at(settlement, "merge"), "effectId")).toEqual(["effect:1", "effect:2"]);
    expect(engines.created).toEqual(["field"]);
  });

  test("places a structural update by its context and reads no history for it", async () => {
    const store = database({});
    const ctx = commitContext(store);
    engines.created.length = 0;
    const effect = await structuralEffect({
      effectId: "effect:1",
      actorId: "00000000000000000000000000000042",
      counter: 0n,
    });
    const settlement = await fn.invoke(commit, ctx, {
      request: commitRequest([effect]),
    });
    expect(at(settlement, "merge")).toEqual([
      expect.objectContaining({ effectId: "effect:1", hash: effect.hash }),
    ]);
    expect(engines.created).toEqual([]);
    expect(store.table("groups")).toEqual([
      expect.objectContaining({
        groupId: "00000000000000000000000000000042:0",
        effectId: "effect:1",
        height: 1n,
      }),
    ]);
    expect(store.table("effects")).toEqual([
      expect.objectContaining({ state: "applied", appendCursor: store.commitTs(), ordinal: 0 }),
    ]);
  });

  test("defers a structural update standing on a group the field has not applied", async () => {
    const store = database({});
    const effect = await structuralEffect({
      effectId: "effect:early",
      actorId: "00000000000000000000000000000042",
      counter: 1n,
      context: [{ actorId: "00000000000000000000000000000042", counter: 0n, height: 1n }],
    });
    await expect(
      fn.invoke(commit, commitContext(store), { request: commitRequest([effect]) }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError && at(error.data, "code") === "EMBEDDED_REBASE",
    );
    expect(store.table("groups")).toEqual([]);
  });

  test("refuses a structural update whose context claims a height the field did not place", async () => {
    const store = database({});
    const ctx = commitContext(store);
    await fn.invoke(commit, ctx, {
      request: commitRequest([
        await structuralEffect({
          effectId: "effect:1",
          actorId: "00000000000000000000000000000042",
          counter: 0n,
        }),
      ]),
    });
    store.beginCommit();
    await expect(
      fn.invoke(commit, ctx, {
        request: {
          ...commitRequest([
            await structuralEffect({
              effectId: "effect:2",
              actorId: "00000000000000000000000000000043",
              counter: 0n,
              context: [{ actorId: "00000000000000000000000000000042", counter: 0n, height: 7n }],
            }),
          ]),
          replayId: "replay:2",
          settlement: {
            mutationId: "mutation:2",
            inserts: [],
            schedules: [],
            uploads: [],
            revisions: [],
            outcome: "applied",
            result: null,
          },
        },
      }),
    ).rejects.toThrow("context does not resolve");
  });

  test("places a structural update above the groups it stands on and pages it after them", async () => {
    const store = database({});
    const ctx = commitContext(store);
    await fn.invoke(commit, ctx, {
      request: commitRequest([
        await structuralEffect({
          effectId: "effect:1",
          actorId: "00000000000000000000000000000042",
          counter: 0n,
        }),
      ]),
    });
    const first = store.commitTs();
    store.beginCommit();
    await fn.invoke(commit, ctx, {
      request: {
        ...commitRequest([
          await structuralEffect({
            effectId: "effect:2",
            actorId: "00000000000000000000000000000043",
            counter: 0n,
            context: [{ actorId: "00000000000000000000000000000042", counter: 0n, height: 1n }],
          }),
        ]),
        replayId: "replay:2",
        settlement: {
          mutationId: "mutation:2",
          inserts: [],
          schedules: [],
          uploads: [],
          revisions: [],
          outcome: "applied",
          result: null,
        },
      },
    });
    expect(store.table("groups").map((row) => [row.groupId, row.height])).toEqual([
      ["00000000000000000000000000000042:0", 1n],
      ["00000000000000000000000000000043:0", 2n],
    ]);
    const page = await fn.invoke(causalRead, ctx, {
      table: "documents",
      rowId: "documents:1",
      field: "body",
      epoch: 0,
      cursor: first.toString().padStart(20, "0"),
    });
    expect(page).toMatchObject({ effects: [{ effectId: "effect:2" }], isDone: true });
    expect(text(at(page, "effects", 0, "cursor")) > first.toString().padStart(20, "0")).toBe(true);
  });

  test("keeps the effects one commit applied to a field together at one cursor", async () => {
    const store = database({});
    const ctx = commitContext(store);
    await fn.invoke(commit, ctx, {
      request: commitRequest([
        await structuralEffect({
          effectId: "effect:a",
          actorId: "00000000000000000000000000000042",
          counter: 0n,
        }),
        await structuralEffect({
          effectId: "effect:b",
          actorId: "00000000000000000000000000000042",
          counter: 1n,
          context: [{ actorId: "00000000000000000000000000000042", counter: 0n, height: 1n }],
        }),
      ]),
    });
    expect(
      store.table("effects").map((row) => [row.effectId, row.appendCursor, row.ordinal]),
    ).toEqual([
      ["effect:a", store.commitTs(), 0],
      ["effect:b", store.commitTs(), 1],
    ]);
    await expect(
      fn.invoke(causalRead, ctx, {
        table: "documents",
        rowId: "documents:1",
        field: "body",
        epoch: 0,
        cursor: null,
      }),
    ).resolves.toMatchObject({
      effects: [{ effectId: "effect:a" }, { effectId: "effect:b" }],
      isDone: true,
    });
  });

  test("accepts a genesis witness whose hosted tail this client authored itself", async () => {
    const ctx = commitContext();
    const commitOne = async (
      replicaId: string,
      replay: string,
      effect: CommitEffect,
      witnesses: unknown[] = [],
    ) =>
      await fn.invoke(commit, ctx, {
        request: {
          ...commitRequest([effect], witnesses),
          replicaId,
          replayId: replay,
          fingerprint: `fingerprint:${replay}`,
          tokenHash: `token:${replay}`,
          logicalFingerprint: `logical:${replay}`,
          settlement: {
            mutationId: `mutation:${replay}`,
            inserts: [],
            schedules: [],
            uploads: [],
            revisions: [],
            outcome: "applied",
            result: null,
          },
        },
      });
    const genesis = [
      { table: "documents", rowId: "documents:1", field: "body", epoch: 0, genesis: true },
    ];
    await commitOne(
      "00000000000000000000000000000001",
      "replay:1",
      await commitEffect({
        effectId: "effect:1",
        field: "body",
        kind: "text",
        actorId: SEED_ACTOR,
        intent: { op: "initialize", value: "" },
      }),
    );

    // The device pushed the seed but has not ingested its settlement, so it still witnesses genesis.
    const spliced = await commitOne(
      "00000000000000000000000000000001",
      "replay:2",
      await commitEffect({
        effectId: "effect:2",
        field: "body",
        kind: "text",
        actorId: "00000000000000000000000000000042",
        intent: { op: "splice", index: 0, delete: 0, insert: "x" },
      }),
      genesis,
    );
    expect(pluck(at(spliced, "merge"), "effectId")).toEqual(["effect:2"]);

    // Its own unsettled splice is in the tail too, and is likewise part of the base it read.
    const again = await commitOne(
      "00000000000000000000000000000001",
      "replay:3",
      await commitEffect({
        effectId: "effect:3",
        field: "body",
        kind: "text",
        actorId: "00000000000000000000000000000042",
        intent: { op: "splice", index: 0, delete: 0, insert: "y" },
      }),
      genesis,
    );
    expect(pluck(at(again, "merge"), "effectId")).toEqual(["effect:3"]);

    // A second device appends without a witness of its own; its effect is foreign to the first.
    await commitOne(
      "00000000000000000000000000000002",
      "replay:4",
      await commitEffect({
        effectId: "effect:4",
        field: "body",
        kind: "text",
        actorId: "00000000000000000000000000000043",
        intent: { op: "splice", index: 0, delete: 0, insert: "z" },
      }),
    );
    await expect(
      commitOne(
        "00000000000000000000000000000001",
        "replay:5",
        await commitEffect({
          effectId: "effect:5",
          field: "body",
          kind: "text",
          actorId: "00000000000000000000000000000042",
          intent: { op: "splice", index: 0, delete: 0, insert: "w" },
        }),
        genesis,
      ),
    ).rejects.toThrow("EMBEDDED_REBASE");
  });

  test("rejects more merge witnesses than one Convex argument array can carry", async () => {
    const witnesses = Array.from({ length: 8_193 }, (_, index) => ({
      table: "documents",
      rowId: `documents:${index}`,
      field: "body",
      epoch: 0,
      genesis: true,
    }));
    await expect(
      fn.invoke(commit, commitContext(), { request: commitRequest([], witnesses) }),
    ).rejects.toThrow("Embedded commit accepts at most 8192 merge witnesses");
  });
});

interface FoldOptions {
  checkpointBytes?: number;
  effects?: number;
  headroom?: number;
  tail?: number;
}

describe("merge fold", () => {
  const FIELD_ID = "field:1";

  function foldSeed(links: Row[] = [], options: FoldOptions = {}) {
    const tail = options.tail ?? 4;
    const checkpointBytes = options.checkpointBytes ?? 2;
    return {
      fields: [
        {
          _id: FIELD_ID,
          table: "documents",
          rowId: "documents:1",
          field: "body",
          kind: "doc",
          epoch: 1,
          detached: false,
        },
      ],
      checkpoints: [
        {
          _id: "checkpoint:1",
          fieldId: FIELD_ID,
          epoch: 1,
          state: "ready",
          throughCursor: 100n,
          blobId: "blob:1",
          bytes: checkpointBytes,
          hash: "hash:1",
        },
      ],
      effects: Array.from({ length: tail }, (_, index) => ({
        _id: `payload:${index}`,
        effectId: `effect:${index}`,
        hash: `hash:effect:${index}`,
        state: "applied",
        fieldId: FIELD_ID,
        epoch: 1,
        table: "documents",
        rowId: "documents:1",
        field: "body",
        kind: "doc",
        appendCursor: 100n + BigInt(index + 1),
        ordinal: 0,
        bytes: new Uint8Array([1, 2, 3, 4]).buffer,
      })),
      blobs: [blobRow({ _id: "blob:1", bytes: checkpointBytes, chunks: 1 })],
      chunks: [
        {
          _id: "chunk:1",
          blobId: "blob:1",
          ordinal: 0,
          bytes: new Uint8Array(checkpointBytes).fill(9).buffer,
        },
      ],
      snapshots: links,
    };
  }

  /** Run the fold action against one fake store, dispatching its query and mutation by name. */
  async function fold(links: Row[] = [], options: FoldOptions = {}) {
    const store = database(foldSeed(links, options));
    const inner = {
      db: { ...store.db, vars: { commitTs: commitTsPlaceholder }, replace: async () => undefined },
      meta: transactionMeta(8 * 1024 * 1024),
    };
    const dispatch = async (reference: unknown, args: unknown) => {
      const name = text(path(reference));
      if (name === "protocol:foldRead") return await fn.invoke(foldRead, inner, args);
      if (name === "protocol:foldWrite") return await fn.invoke(foldWrite, inner, args);
      throw new Error(`Unexpected function ${name}.`);
    };
    await fn.invoke(
      foldAction,
      { runQuery: dispatch, runMutation: dispatch },
      { fieldId: FIELD_ID, epoch: 1 },
    );
    return store;
  }

  test("a push landing at a fold height schedules the fold once per field", async () => {
    const store = database({});
    const scheduled: unknown[] = [];
    const ctx = {
      ...commitContext(store),
      scheduler: {
        runAfter: async (delay: number, reference: unknown, args: unknown) => {
          scheduled.push([delay, text(path(reference)), args]);
        },
      },
    };
    const actor = "00000000000000000000000000000042";
    let context: Array<{ actorId: string; counter: bigint; height: bigint }> = [];
    for (let counter = 0n; counter < 32n; counter += 1n) {
      store.beginCommit();
      await fn.invoke(commit, ctx, {
        request: {
          ...commitRequest([
            await structuralEffect({
              effectId: `effect:${counter}`,
              actorId: actor,
              counter,
              context,
            }),
          ]),
          replayId: `replay:${counter}`,
          settlement: {
            mutationId: `mutation:${counter}`,
            inserts: [],
            schedules: [],
            uploads: [],
            revisions: [],
            outcome: "applied",
            result: null,
          },
        },
      });
      context = [{ actorId: actor, counter, height: counter + 1n }];
    }
    const fieldId = first(store.table("fields"))._id;
    expect(scheduled).toEqual([[0, "protocol:fold", { fieldId, epoch: 0 }]]);
  });

  test("replaces the checkpoint it folded from and removes the superseded one", async () => {
    const store = await fold();
    const checkpoints = store.table("checkpoints");

    expect(checkpoints).toHaveLength(1);
    expect(checkpoints[0]?._id).not.toBe("checkpoint:1");
    expect(checkpoints[0]).toMatchObject({
      epoch: 1,
      fieldId: FIELD_ID,
      state: "ready",
      bytes: 2,
      hash: expect.any(String),
    });
    expect(checkpoints[0]?.sourceCheckpointId).toBeUndefined();
    expect(store.table("blobs").map((row) => row._id)).not.toContain("blob:1");
    expect(store.table("chunks").map((row) => row._id)).not.toContain("chunk:1");
  });

  test("stores the fold's clock beside the checkpoint", async () => {
    const seeded = engines.clocks.length;
    const store = await fold();
    const [folded] = store.table("checkpoints");
    expect(engines.clocks.slice(seeded), "the seeded checkpoint carried no clock").toEqual([
      undefined,
    ]);
    const stored = folded?.clock;
    expect(stored).toBeInstanceOf(ArrayBuffer);
    expect(JSON.parse(new TextDecoder().decode(buffer(stored)))).toEqual({
      epoch: "0",
      usable: true,
      root: "",
      leaves: [],
      heights: [],
    });
  });

  test("folds the checkpoint and its whole tail into one causal base", async () => {
    const store = await fold();
    const [blobId] = store
      .table("checkpoints")
      .map((row) => row.blobId)
      .filter(Boolean);
    const [chunk] = store.table("chunks").filter((row) => row.blobId === blobId);

    expect(new Uint8Array(buffer(chunk?.bytes))[0]).toBe(5);
  });

  test("carries the newest folded effect's cursor as the new causal boundary", async () => {
    const store = await fold();
    const [folded] = store.table("checkpoints");
    expect(folded?.throughCursor).toBe(104n);
  });

  test("leaves a tail below the minimum effect count unfolded", async () => {
    const store = await fold([], { tail: 3 });
    expect(store.table("checkpoints").map((row) => row._id)).toEqual(["checkpoint:1"]);
  });

  test("leaves a tail that has not paid for the rewrite unfolded", async () => {
    const store = await fold([], { checkpointBytes: 100 });
    expect(store.table("checkpoints").map((row) => row._id)).toEqual(["checkpoint:1"]);
  });

  test("writes nothing when another fold already moved the field past what it read", async () => {
    const store = database(foldSeed());
    const inner = {
      db: { ...store.db, vars: { commitTs: commitTsPlaceholder }, replace: async () => undefined },
      meta: transactionMeta(8 * 1024 * 1024),
    };
    await fn.invoke(foldWrite, inner, {
      fieldId: FIELD_ID,
      epoch: 1,
      throughCursor: 104n,
      supersedes: "checkpoint:stale",
      hash: "hash:late",
      chunks: [{ bytes: new Uint8Array([1]).buffer, hash: "hash:chunk" }],
      clock: new Uint8Array([0]).buffer,
    });
    expect(store.table("checkpoints").map((row) => row._id)).toEqual(["checkpoint:1"]);
    expect(store.table("blobs").map((row) => row._id)).toEqual(["blob:1"]);
  });

  test("keeps a checkpoint a retained revision pins and records it as the source", async () => {
    const store = await fold([
      { _id: "link:1", revId: "revision:1", checkpointId: "checkpoint:1" },
    ]);
    const checkpoints = store.table("checkpoints");
    const folded = checkpoints.find((row) => row._id !== "checkpoint:1");

    expect(checkpoints.map((row) => row._id)).toContain("checkpoint:1");
    expect(folded?.sourceCheckpointId).toBe("checkpoint:1");
    expect(store.table("blobs").map((row) => row._id)).toContain("blob:1");
  });
});

/** One frame as the checkpoint that folds it: its length, then the frame. */
function checkpointOf(frame: ArrayBuffer): ArrayBuffer {
  const out = new Uint8Array(4 + frame.byteLength);
  new DataView(out.buffer).setUint32(0, frame.byteLength, false);
  out.set(new Uint8Array(frame), 4);
  return out.buffer;
}
