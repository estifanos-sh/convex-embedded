import { describe, expect, test, vi } from "vite-plus/test";

vi.mock("../../src/component/crdt/scalar.wasm", () => ({ default: {} }));
vi.mock("../../src/component/crdt/verify.wasm", () => ({ default: {} }));
vi.mock("../../src/component/crdt/loro.wasm", () => ({ default: {} }));

// The fake verifier reports what it was fed, so a materialization assertion states exactly which
// causal sources the read path selected.
const wasm = vi.hoisted(() => {
  const output = 512 * 1024;
  const heap = 1024;
  const instantiated: string[] = [];
  function instance(artifact: "scalar" | "verify" | "loro") {
    instantiated.push(artifact);
    const memory = new WebAssembly.Memory({ initial: 16 });
    let next = heap;
    let sources = 0;
    let bytes = 0;
    let length = 0;
    const exports: Record<string, unknown> = {
      memory,
      input_alloc: (len: number) => {
        const pointer = next;
        next += len + 8;
        return pointer;
      },
      input_free: () => undefined,
      verify_reset: () => {
        sources = 0;
        bytes = 0;
        next = heap;
      },
      verify_base_import: (_pointer: number, len: number) => {
        sources += 1;
        bytes += len;
        return 0;
      },
      output_pointer: () => output,
      output_len: () => length,
      error_pointer: () => output,
      error_len: () => 0,
    };
    // Mirrors the real builds: only scalar.wasm and verify.wasm export intent verification and
    // checkpoint export, and only scalar.wasm and loro.wasm export materialization.
    if (artifact !== "loro") exports.intent_verify = () => 1;
    if (artifact !== "loro")
      exports.snapshot_export = (max: number) => {
        const snapshot = new Uint8Array([sources, bytes]);
        if (snapshot.byteLength > max) return -1;
        new Uint8Array(memory.buffer, output, snapshot.byteLength).set(snapshot);
        length = snapshot.byteLength;
        return 0;
      };
    if (artifact !== "verify")
      exports.materialize_json = () => {
        const json = new TextEncoder().encode(JSON.stringify({ sources, bytes }));
        new Uint8Array(memory.buffer, output, json.byteLength).set(json);
        length = json.byteLength;
        return 0;
      };
    return { exports };
  }
  return { instance, instantiated };
});

vi.mock("../../src/component/crdt/scalar", () => ({
  instantiateScalar: () => wasm.instance("scalar"),
}));
vi.mock("../../src/component/crdt/loro", () => ({ instantiateLoro: () => wasm.instance("loro") }));
vi.mock("../../src/component/crdt/verify", () => ({
  instantiateVerify: () => wasm.instance("verify"),
}));

import { remove } from "../../src/component/crdt";
import { crdtValue } from "../../src/component/crdt/field";
import {
  create as revisionCreate,
  createReplay as revisionCreateReplay,
  get as revisionGet,
  remove as revisionRemove,
  restore as revisionRestore,
  restoreRead as revisionRestoreRead,
  checkpointWrite,
} from "../../src/component/rev";
import schema from "../../src/component/schema";
import { embeddedComponentModules } from "../../src/component/local";
import { causalRead, commit, materialize } from "../../src/component/protocol";
import { commitTsPlaceholder } from "../../src/runtime/pending";
import { bytesHash } from "../../src/lib/hash";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/protocol";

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
type IndexDefinition = { indexDescriptor: string; fields: string[] };

// Convex sorts a missing indexed field below every present value.
function rank(left: unknown, right: unknown) {
  if (left === right) return 0;
  if (left === undefined) return -1;
  if (right === undefined) return 1;
  return (left as never) < (right as never) ? -1 : 1;
}

function within(value: unknown, bound: Bound) {
  const order = rank(value, bound.value);
  if (bound.operator === "gt") return order > 0;
  if (bound.operator === "gte") return order >= 0;
  if (bound.operator === "lt") return order < 0;
  return order <= 0;
}

function handler<T>(registered: unknown): (ctx: unknown, args: unknown) => Promise<T> {
  return (registered as { _handler: (ctx: unknown, args: unknown) => Promise<T> })._handler;
}

// Index constraints are positional in Convex, so the fake rejects a range that skips or reorders the
// indexed fields instead of silently ignoring the scope a handler asked for.
function constraints(table: string, index: string, range?: (q: unknown) => unknown) {
  const definition = (schema.tables as unknown as Record<string, { indexes: IndexDefinition[] }>)[
    table
  ]?.indexes.find((entry) => entry.indexDescriptor === index);
  if (!definition) throw new Error(`Unknown index ${table}.${index}`);
  const values: Array<[string, unknown]> = [];
  const bounds: Bound[] = [];
  // A bound applies to the one field after the equality prefix and closes the prefix.
  const bound = (operator: BoundOperator) => (name: string, value: unknown) => {
    if (definition.fields[values.length] !== name)
      throw new Error(`Index ${table}.${index} cannot bound ${name}.`);
    bounds.push({ name, operator, value });
    return q;
  };
  const q: Range = {
    eq: (name, value) => {
      if (bounds.length > 0)
        throw new Error(`Index ${table}.${index} cannot constrain ${name} after a bound.`);
      if (definition.fields[values.length] !== name)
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
  return { fields: definition.fields, values, bounds };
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

function database(seed: Record<string, Row[]>) {
  const tables = new Map<string, Row[]>();
  for (const [table, rows] of Object.entries(seed)) tables.set(table, [...rows]);
  const deleted: Array<{ table: string; id: string }> = [];
  const inserted: Array<{ table: string; value: Record<string, unknown> }> = [];
  const patched: Array<{ table: string; id: string; value: Record<string, unknown> }> = [];
  let sequence = 0;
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
      rows(table).push({ ...value, _id, _creationTime: sequence });
      inserted.push({ table, value });
      return _id;
    },
    patch: async (table: string, id: string, value: Record<string, unknown>) => {
      const row = rows(table).find((entry) => entry._id === id);
      if (!row) throw new Error(`Missing ${table} row ${id}.`);
      Object.assign(row, value);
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
          take: async (limit: number) => selection.slice(0, limit).map((row) => ({ ...row })),
          collect: async () => selection.map((row) => ({ ...row })),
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
  return { db, deleted, inserted, patched, table: (name: string) => rows(name) };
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
  staging?: Staged[];
  links?: Link[];
}) {
  const store = database({
    crdtFields: input.field
      ? [{ table: "documents", rowId: "documents:1", field: "body", kind: "loro", ...input.field }]
      : [],
    crdtCheckpoints: (input.checkpoints ?? []) as Row[],
    crdtPayloads: (input.payloads ?? []) as Row[],
    blobs: (input.blobs ?? []).map(blobRow),
    blobChunks: Object.entries(input.chunks ?? {}).flatMap(([blobId, ids]) =>
      ids.map((_id, ordinal) => ({ _id, blobId, ordinal })),
    ),
    revisionStaging: (input.staging ?? []) as Row[],
    revisionCrdt: (input.links ?? []) as Row[],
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
      for (const row of store.table("blobChunks"))
        remaining.set(String(row.blobId), [...(remaining.get(String(row.blobId)) ?? []), row._id]);
      return remaining;
    },
    get checkpoints() {
      return store.table("crdtCheckpoints");
    },
    get payloads() {
      return store.table("crdtPayloads");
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

describe("CRDT maintenance", () => {
  test("keeps replication cursors out of public CRDT metadata", async () => {
    const result = await crdtValue(
      {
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
      } as never,
      {
        _id: "field:1",
        table: "documents",
        rowId: "documents:1",
        field: "body",
        kind: "loro",
        epoch: 2,
        detached: false,
      } as never,
    );

    expect(result).toEqual({
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "loro",
      epoch: 2,
      detached: false,
      compaction: { state: "complete", bytes: 128 },
    });
  });

  test("revision capture stores a revision-only blob reference without touching live CRDT tables", async () => {
    const store = database({});
    const bytes = new Uint8Array([1, 2, 3]).buffer;
    await handler(checkpointWrite)(
      { db: store.db },
      {
        captureId: "replay:1:0",
        table: "documents",
        rowId: "documents:1",
        snapshots: [
          {
            field: "body",
            kind: "text",
            bytes,
            hash: await crypto.subtle
              .digest("SHA-256", bytes)
              .then((digest) =>
                Array.from(new Uint8Array(digest), (byte) =>
                  byte.toString(16).padStart(2, "0"),
                ).join(""),
              ),
          },
        ],
      },
    );
    expect(store.inserted.map(({ table }) => table)).toEqual([
      "blobs",
      "blobChunks",
      "revisionStaging",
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
          take: async () => (table === "crdtFields" || table === "revisionCrdt" ? [] : []),
        }),
      }),
      insert: async () => {
        inserted = true;
        return "revisions:2";
      },
    };
    await expect(
      handler(revisionCreate)(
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
      handler(revisionRestore)(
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
      revisionCrdt: [{ _id: "revisionCrdt:1", revId: "revision:1", blobId: "blob:1" }],
      blobs: [blobRow("blob:1")],
      blobChunks: [{ _id: "blobChunks:1", blobId: "blob:1", ordinal: 0 }],
    });
    await expect(
      handler(revisionRemove)(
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
      { table: "blobChunks", id: "blobChunks:1" },
      { table: "revisionCrdt", id: "revisionCrdt:1" },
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
      revisionCrdt: [
        {
          _id: "revisionCrdt:1",
          revId: "revision:1",
          field: "body",
          kind: "loro",
          blobId: "blob:1",
        },
      ],
      blobs: [blobRow({ _id: "blob:1", bytes: 6, chunks: 2 })],
      blobChunks: [
        { _id: "blobChunks:1", blobId: "blob:1", ordinal: 0, bytes, hash: "hash:blob:1" },
        { _id: "blobChunks:2", blobId: "blob:1", ordinal: 1, bytes, hash: "hash:blob:1" },
      ],
    });
    const target = { table: "documents", rowId: "documents:1", revId: "revision:1" };

    await expect(
      handler(revisionRemove)({ db: store.db }, { ...target, numItems: 1 }),
    ).resolves.toMatchObject({ isDone: false });
    expect(store.table("blobs")).toEqual([]);
    expect(store.table("blobChunks")).toHaveLength(1);

    await expect(handler(revisionGet)({ db: store.db }, target)).resolves.toBeNull();
    await expect(handler(revisionRestore)({ db: store.db }, target)).rejects.toThrow(
      "Revision not found.",
    );

    await expect(
      handler(revisionRemove)({ db: store.db }, { ...target, numItems: 10 }),
    ).resolves.toEqual({ deleted: 2, isDone: true });
    expect(store.table("blobChunks")).toEqual([]);
    expect(store.table("revisionCrdt")).toEqual([]);
    expect(store.table("revisions")).toEqual([]);

    await expect(
      handler(revisionRemove)({ db: store.db }, { ...target, numItems: 10 }),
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
      revisionCrdt: [{ _id: "revisionCrdt:1", revId: "revision:1", blobId: "blob:1" }],
    });
    await expect(
      handler(revisionRemove)(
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
    const restored = await handler(revisionRestore)(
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

  test("document delete detaches CRDT state without removing its storage", async () => {
    const field = {
      _id: "field:1",
      _creationTime: 1,
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "loro",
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
            take: async () => (table === "crdtFields" ? [field] : []),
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

    await handler(commit)(
      { db, meta: transactionMeta(8 * 1024 * 1024) },
      {
        request: {
          clientId: "client:1",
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
          crdt: [],
          files: [],
        },
      },
    );

    expect({ deleted, patches }).toEqual({
      deleted: [],
      patches: [
        {
          table: "crdtFields",
          id: "field:1",
          value: { detached: true, updatedAt: expect.any(Number) },
        },
      ],
    });
  });

  test("exposes no compaction entry point to applications", async () => {
    const entry = embeddedComponentModules.crdt;
    const crdt = typeof entry === "function" ? await entry() : entry;
    expect(Object.keys(crdt ?? {}).sort()).toEqual(["get", "list", "remove"]);
    expect(embeddedComponentModules["crdt/compaction"]).toBeUndefined();
  });

  test("rejects active state and removes a detached field", async () => {
    const active = context({ field: { _id: "field:1", detached: false, epoch: 1 } });
    await expect(handler(remove)(active.ctx, args)).rejects.toThrow("detached CRDT epoch");
    expect(active.deleted).toEqual([]);

    const detached = context({ field: { _id: "field:1", detached: true, epoch: 1 } });
    await expect(handler(remove)(detached.ctx, args)).resolves.toEqual({
      deleted: 1,
      isDone: true,
    });
    expect(detached.deleted).toEqual([{ table: "crdtFields", id: "field:1" }]);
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

    await expect(handler(remove)(state.ctx, args)).resolves.toEqual({ deleted: 2, isDone: true });
    expect(state.deleted).toEqual([
      { table: "crdtCheckpoints", id: "checkpoint:1" },
      { table: "crdtFields", id: "field:1" },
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

    await expect(handler(remove)(state.ctx, { ...args, numItems: 4 })).resolves.toEqual({
      deleted: 4,
      isDone: false,
    });
    await expect(handler(remove)(state.ctx, { ...args, numItems: 4 })).resolves.toEqual({
      deleted: 2,
      isDone: true,
    });
    expect(state.deleted).toEqual([
      { table: "blobs", id: "blob:1" },
      { table: "blobChunks", id: "chunk:1" },
      { table: "blobChunks", id: "chunk:2" },
      { table: "blobChunks", id: "chunk:3" },
      { table: "crdtCheckpoints", id: "checkpoint:1" },
      { table: "crdtFields", id: "field:1" },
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

    await expect(handler(remove)(state.ctx, { ...args, numItems: 3 })).resolves.toEqual({
      deleted: 3,
      isDone: false,
    });
    await expect(handler(remove)(state.ctx, { ...args, numItems: 3 })).resolves.toEqual({
      deleted: 2,
      isDone: true,
    });
    expect(state.deleted).toEqual([
      { table: "blobs", id: "blob:1" },
      { table: "blobChunks", id: "chunk:1" },
      { table: "blobChunks", id: "chunk:2" },
      { table: "crdtCheckpoints", id: "checkpoint:1" },
      { table: "crdtFields", id: "field:1" },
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

    await expect(handler(remove)(state.ctx, { ...args, numItems: 1 })).resolves.toEqual({
      deleted: 1,
      isDone: false,
    });
    await expect(handler(remove)(state.ctx, { ...args, numItems: 1 })).resolves.toEqual({
      deleted: 1,
      isDone: false,
    });
    await expect(handler(remove)(state.ctx, { ...args, numItems: 1 })).resolves.toEqual({
      deleted: 1,
      isDone: true,
    });
    expect(state.deleted).toEqual([
      { table: "blobs", id: "blob:1" },
      { table: "crdtCheckpoints", id: "checkpoint:1" },
      { table: "crdtFields", id: "field:1" },
    ]);
  });

  test("restore advances the field epoch and removes nothing from the superseded one", async () => {
    const bytes = new Uint8Array([7, 8, 9]).buffer;
    const hash = await bytesHash(bytes);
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
      kind: "loro",
      epoch: 1,
      detached: false,
    };
    const store = database({
      revisions: [revision],
      crdtFields: [field],
      revisionCrdt: [
        {
          _id: "revisionCrdt:1",
          revId: "revision:1",
          field: "body",
          kind: "loro",
          blobId: "blob:1",
        },
      ],
      blobs: [{ _id: "blob:1", hash, bytes: 3, chunks: 1, state: "ready" }],
      blobChunks: [{ _id: "blobChunks:1", blobId: "blob:1", ordinal: 0, bytes, hash }],
    });

    await expect(
      handler(revisionRestore)(
        { db: store.db },
        { table: "documents", rowId: "documents:1", revId: "revision:1" },
      ),
    ).resolves.toMatchObject({ revId: "revision:1", status: "active" });

    expect(store.patched).toEqual([
      {
        table: "crdtFields",
        id: "field:1",
        value: { epoch: 2, detached: false, updatedAt: expect.any(Number) },
      },
      { table: "revisions", id: "revisions:1", value: { status: "active" } },
    ]);
    expect(store.inserted).toEqual([
      {
        table: "crdtCheckpoints",
        value: {
          fieldId: "field:1",
          epoch: 2,
          state: "ready",
          blobId: "blob:1",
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

    await expect(handler(remove)(state.ctx, { ...args, expectedEpoch: 1 })).resolves.toEqual({
      deleted: 4,
      isDone: true,
    });
    expect(state.deleted).toEqual([
      { table: "crdtPayloads", id: "payload:1" },
      { table: "blobs", id: "blob:1" },
      { table: "blobChunks", id: "chunk:1" },
      { table: "crdtCheckpoints", id: "checkpoint:1" },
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
      kind: "loro",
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

    await expect(handler(remove)(state.ctx, { ...args, expectedEpoch: 1 })).resolves.toEqual({
      deleted: 4,
      isDone: true,
    });

    expect(await crdtValue(state.ctx as never, field as never)).toEqual({
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "loro",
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

    await expect(handler(remove)(state.ctx, { ...args, expectedEpoch: 1 })).resolves.toEqual({
      deleted: 2,
      isDone: true,
    });
    await expect(handler(remove)(state.ctx, { ...args, expectedEpoch: 1 })).resolves.toEqual({
      deleted: 0,
      isDone: true,
    });
    expect(state.deleted).toEqual([
      { table: "crdtPayloads", id: "payload:1" },
      { table: "crdtCheckpoints", id: "checkpoint:1" },
    ]);
  });

  test("rejects the current epoch of an active field and any unreached epoch", async () => {
    const active = context({
      field: { _id: "field:1", detached: false, epoch: 2 },
      payloads: [{ _id: "payload:2", fieldId: "field:1", epoch: 2 }],
      checkpoints: [{ _id: "checkpoint:2", fieldId: "field:1", epoch: 2 }],
    });
    await expect(handler(remove)(active.ctx, { ...args, expectedEpoch: 2 })).rejects.toThrow(
      "detached CRDT epoch",
    );
    expect(active.deleted).toEqual([]);

    const ahead = context({ field: { _id: "field:1", detached: true, epoch: 2 } });
    await expect(handler(remove)(ahead.ctx, { ...args, expectedEpoch: 3 })).rejects.toThrow(
      "detached CRDT epoch",
    );
    expect(ahead.deleted).toEqual([]);
  });

  test("preserves a blob an in-flight revision capture still holds staged", async () => {
    const state = context({
      field: { _id: "field:1", detached: false, epoch: 2 },
      checkpoints: [
        { _id: "checkpoint:1", fieldId: "field:1", epoch: 1, state: "ready", blobId: "blob:1" },
        { _id: "checkpoint:2", fieldId: "field:1", epoch: 2, state: "ready", blobId: "blob:2" },
      ],
      chunks: { "blob:1": ["chunk:1"], "blob:2": ["chunk:2"] },
      blobs: ["blob:1", "blob:2"],
      staging: [
        {
          _id: "revisionStaging:1",
          captureId: "replay:1:0",
          field: "body",
          blobId: "blob:1",
        },
      ],
    });

    await expect(handler(remove)(state.ctx, { ...args, expectedEpoch: 1 })).resolves.toEqual({
      deleted: 1,
      isDone: true,
    });
    expect(state.deleted).toEqual([{ table: "crdtCheckpoints", id: "checkpoint:1" }]);
    expect(state.blobs).toEqual(new Set(["blob:1", "blob:2"]));
    expect(state.chunks.get("blob:1")).toEqual(["chunk:1"]);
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
      handler(remove)(state.ctx, { ...args, expectedEpoch: 1, numItems: 1 }),
    ).resolves.toEqual({ deleted: 1, isDone: false });

    const created = await handler<{ revId: string }>(revisionCreateReplay)(state.ctx, {
      table: "documents",
      rowId: "documents:1",
      value: { title: "draft" },
      deleted: false,
      replay: { mutationId: "mutation:1", ordinal: 0, createdAt: 1 },
      snapshots: [{ field: "body", kind: "loro", bytes, hash }],
    });

    await expect(
      handler(remove)(state.ctx, { ...args, expectedEpoch: 1, numItems: 8 }),
    ).resolves.toEqual({ deleted: 2, isDone: true });

    const snapshots = await handler<Array<{ bytes: ArrayBuffer }>>(revisionRestoreRead)(state.ctx, {
      table: "documents",
      rowId: "documents:1",
      revId: created.revId,
    });
    expect(new Uint8Array(snapshots[0].bytes)).toEqual(new Uint8Array(bytes));
    expect(state.store.table("revisionCrdt")[0].blobId).not.toBe("blob:1");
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
      captureId: "replay:1:0",
      table: "documents",
      rowId: "documents:1",
      snapshots: [{ field: "body", kind: "loro", bytes, hash }],
    };

    await expect(
      handler(remove)(state.ctx, { ...args, expectedEpoch: 1, numItems: 1 }),
    ).resolves.toEqual({ deleted: 1, isDone: false });
    await handler(checkpointWrite)(state.ctx, capture);
    expect(state.store.table("revisionStaging")[0].blobId).not.toBe("blob:1");

    const staging = context({
      field: null,
      blobs: [{ _id: "blob:9", hash, bytes: 3, chunks: 1, state: "staging" }],
    });
    await expect(handler(checkpointWrite)(staging.ctx, capture)).rejects.toThrow(
      "Revision blob is unavailable.",
    );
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
    const store = database({
      crdtFields: [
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
      crdtCheckpoints: [
        {
          _id: "checkpoint:1",
          fieldId: "field:1",
          epoch: 1,
          state: "ready",
          throughCursor: payloads[lifetime - 4].appendCursor,
          blobId: "blob:1",
        },
      ],
      crdtPayloads: payloads,
      blobs: [blobRow("blob:1")],
      blobChunks: [
        { _id: "chunk:1", blobId: "blob:1", ordinal: 0, bytes: new Uint8Array([7, 7]).buffer },
      ],
    });

    // One checkpoint chunk of two bytes plus the three-effect tail of one byte each.
    await expect(
      handler(materialize)(
        { db: store.db },
        { rows: [{ table: "documents", rowId: "documents:1", fields: ["body"] }] },
      ),
    ).resolves.toEqual([
      { table: "documents", rowId: "documents:1", values: { body: { sources: 4, bytes: 5 } } },
    ]);
  });

  test("imports a checkpoint spanning several chunks as one source, not one import per chunk", async () => {
    // A chunk is a fixed-width slice of one Loro update, so importing chunks individually fails the
    // whole-blob checksum as soon as a checkpoint outgrows WIRE_BLOB_CHUNK_BYTES.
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
    const store = database({
      crdtFields: [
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
      crdtCheckpoints: [
        { _id: "checkpoint:1", fieldId: "field:1", epoch: 1, state: "ready", blobId: "blob:1" },
      ],
      crdtPayloads: payloads,
      blobs: [blobRow("blob:1")],
      blobChunks: [0, 1, 2].map((ordinal) => ({
        _id: `chunk:${ordinal}`,
        blobId: "blob:1",
        ordinal,
        bytes: new Uint8Array([ordinal, ordinal]).buffer,
      })),
    });

    // Three two-byte chunks arrive as a single six-byte source, then the three one-byte effects.
    await expect(
      handler(materialize)(
        { db: store.db },
        { rows: [{ table: "documents", rowId: "documents:1", fields: ["body"] }] },
      ),
    ).resolves.toEqual([
      { table: "documents", rowId: "documents:1", values: { body: { sources: 4, bytes: 9 } } },
    ]);
  });
});

// The reserved initialization peer; an `initialize` effect must carry it.
const SEED_PEER = "18446744073709551614";

type CommitEffect = {
  effectId: string;
  peerId: string;
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "set" | "loro";
  payload: ArrayBuffer;
  hash: string;
  intent: unknown;
};

async function commitEffect(input: {
  effectId: string;
  field: string;
  kind: "text" | "count" | "set" | "loro";
  peerId: string;
  intent: unknown;
}): Promise<CommitEffect> {
  const payload = new Uint8Array([1, 2, 3, 4]).buffer;
  return {
    effectId: input.effectId,
    peerId: input.peerId,
    table: "documents",
    rowId: "documents:1",
    field: input.field,
    kind: input.kind,
    payload,
    hash: await bytesHash(payload),
    intent: input.intent,
  };
}

function commitRequest(crdt: CommitEffect[], witnesses: unknown[] = []) {
  return {
    kind: "apply",
    clientId: "client:1",
    replayId: "replay:1",
    fingerprint: "fingerprint:1",
    logicalFingerprint: "logical:1",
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
    crdt,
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

function commitContext() {
  const store = database({});
  return {
    db: { ...store.db, vars: { commitTs: commitTsPlaceholder }, replace: async () => undefined },
    meta: transactionMeta(8 * 1024 * 1024),
  };
}

describe("CRDT verifier artifacts", () => {
  test("verifies a loro initialize effect with the artifact that exports intent verification", async () => {
    wasm.instantiated.length = 0;
    const settlement = await handler<{ crdt: Array<{ effectId: string }> }>(commit)(
      commitContext(),
      {
        request: commitRequest([
          await commitEffect({
            effectId: "effect:1",
            field: "body",
            kind: "loro",
            peerId: SEED_PEER,
            intent: { op: "initialize", value: {} },
          }),
        ]),
      },
    );
    expect(settlement.crdt.map((entry) => entry.effectId)).toEqual(["effect:1"]);
    expect(wasm.instantiated).toEqual(["scalar"]);
  });

  test("shares one scalar instance between a loro initialize and a later scalar effect", async () => {
    wasm.instantiated.length = 0;
    const settlement = await handler<{ crdt: Array<{ effectId: string }> }>(commit)(
      commitContext(),
      {
        request: commitRequest([
          await commitEffect({
            effectId: "effect:1",
            field: "body",
            kind: "loro",
            peerId: SEED_PEER,
            intent: { op: "initialize", value: {} },
          }),
          await commitEffect({
            effectId: "effect:2",
            field: "title",
            kind: "text",
            peerId: "42",
            intent: { op: "splice", index: 0, delete: 0, insert: "hi" },
          }),
        ]),
      },
    );
    expect(settlement.crdt.map((entry) => entry.effectId)).toEqual(["effect:1", "effect:2"]);
    expect(wasm.instantiated).toEqual(["scalar"]);
  });

  test("verifies a loro apply effect with the verify artifact", async () => {
    wasm.instantiated.length = 0;
    await handler(commit)(commitContext(), {
      request: commitRequest([
        await commitEffect({
          effectId: "effect:1",
          field: "body",
          kind: "loro",
          peerId: "42",
          intent: { op: "apply", updateHash: "update:1" },
        }),
      ]),
    });
    expect(wasm.instantiated).toEqual(["verify"]);
  });

  test("advances the append cursor for an effect whose ID sorts below the prior one", async () => {
    const ctx = commitContext();
    const append = async (effectId: string, replay: string, peerId: string, intent: unknown) =>
      await handler<{ crdt: Array<{ effectId: string; cursor: string }> }>(commit)(ctx, {
        request: {
          ...commitRequest([
            await commitEffect({ effectId, field: "body", kind: "text", peerId, intent }),
          ]),
          replayId: replay,
          fingerprint: `fingerprint:${replay}`,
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
    const seeded = await append("effect:b", "replay:1", SEED_PEER, {
      op: "initialize",
      value: "",
    });
    const spliced = await append("effect:a", "replay:2", "42", {
      op: "splice",
      index: 0,
      delete: 0,
      insert: "x",
    });

    expect(seeded.crdt[0]!.cursor < spliced.crdt[0]!.cursor).toBe(true);
    await expect(
      handler(causalRead)(ctx, {
        table: "documents",
        rowId: "documents:1",
        field: "body",
        epoch: 0,
        cursor: seeded.crdt[0]!.cursor,
      }),
    ).resolves.toMatchObject({ effects: [{ effectId: "effect:a" }], isDone: true });
  });

  test("orders two effects appended to one field by a single commit", async () => {
    const ctx = commitContext();
    const settled = await handler<{ crdt: Array<{ effectId: string; cursor: string }> }>(commit)(
      ctx,
      {
        request: commitRequest([
          await commitEffect({
            effectId: "effect:z",
            field: "body",
            kind: "text",
            peerId: SEED_PEER,
            intent: { op: "initialize", value: "" },
          }),
          await commitEffect({
            effectId: "effect:y",
            field: "body",
            kind: "text",
            peerId: "42",
            intent: { op: "splice", index: 0, delete: 0, insert: "x" },
          }),
        ]),
      },
    );

    expect(settled.crdt[0]!.cursor < settled.crdt[1]!.cursor).toBe(true);
    await expect(
      handler(causalRead)(ctx, {
        table: "documents",
        rowId: "documents:1",
        field: "body",
        epoch: 0,
        cursor: settled.crdt[0]!.cursor,
      }),
    ).resolves.toMatchObject({ effects: [{ effectId: "effect:y" }], isDone: true });
  });

  test("accepts a genesis witness whose hosted tail this client authored itself", async () => {
    const ctx = commitContext();
    const commitOne = async (
      clientId: string,
      replay: string,
      effect: CommitEffect,
      witnesses: unknown[] = [],
    ) =>
      await handler<{ crdt: Array<{ effectId: string }> }>(commit)(ctx, {
        request: {
          ...commitRequest([effect], witnesses),
          clientId,
          replayId: replay,
          fingerprint: `fingerprint:${replay}`,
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
      "client:1",
      "replay:1",
      await commitEffect({
        effectId: "effect:1",
        field: "body",
        kind: "text",
        peerId: SEED_PEER,
        intent: { op: "initialize", value: "" },
      }),
    );

    // The device pushed the seed but has not ingested its settlement, so it still witnesses genesis.
    const spliced = await commitOne(
      "client:1",
      "replay:2",
      await commitEffect({
        effectId: "effect:2",
        field: "body",
        kind: "text",
        peerId: "42",
        intent: { op: "splice", index: 0, delete: 0, insert: "x" },
      }),
      genesis,
    );
    expect(spliced.crdt.map((entry) => entry.effectId)).toEqual(["effect:2"]);

    // Its own unsettled splice is in the tail too, and is likewise part of the base it read.
    const again = await commitOne(
      "client:1",
      "replay:3",
      await commitEffect({
        effectId: "effect:3",
        field: "body",
        kind: "text",
        peerId: "42",
        intent: { op: "splice", index: 0, delete: 0, insert: "y" },
      }),
      genesis,
    );
    expect(again.crdt.map((entry) => entry.effectId)).toEqual(["effect:3"]);

    // A second device appends without a witness of its own; its effect is foreign to the first.
    await commitOne(
      "client:2",
      "replay:4",
      await commitEffect({
        effectId: "effect:4",
        field: "body",
        kind: "text",
        peerId: "43",
        intent: { op: "splice", index: 0, delete: 0, insert: "z" },
      }),
    );
    await expect(
      commitOne(
        "client:1",
        "replay:5",
        await commitEffect({
          effectId: "effect:5",
          field: "body",
          kind: "text",
          peerId: "42",
          intent: { op: "splice", index: 0, delete: 0, insert: "w" },
        }),
        genesis,
      ),
    ).rejects.toThrow("EMBEDDED_REBASE");
  });

  test("rejects more CRDT witnesses than one Convex argument array can carry", async () => {
    const witnesses = Array.from({ length: 8_193 }, (_, index) => ({
      table: "documents",
      rowId: `documents:${index}`,
      field: "body",
      epoch: 0,
      genesis: true,
    }));
    await expect(
      handler(commit)(commitContext(), { request: commitRequest([], witnesses) }),
    ).rejects.toThrow("Embedded commit accepts at most 8192 CRDT witnesses");
  });
});

interface FoldOptions {
  checkpointBytes?: number;
  effects?: number;
  headroom?: number;
  tail?: number;
}

describe("CRDT push fold", () => {
  const cursor = (index: number) => String(index).padStart(15, "0");

  function foldSeed(links: Row[] = [], options: FoldOptions = {}) {
    const tail = options.tail ?? 3;
    const checkpointBytes = options.checkpointBytes ?? 2;
    return {
      crdtFields: [
        {
          _id: "field:1",
          table: "documents",
          rowId: "documents:1",
          field: "body",
          kind: "loro",
          epoch: 1,
          detached: false,
        },
      ],
      crdtCheckpoints: [
        {
          _id: "checkpoint:1",
          fieldId: "field:1",
          epoch: 1,
          state: "ready",
          throughCursor: cursor(0),
          blobId: "blob:1",
        },
      ],
      crdtPayloads: Array.from({ length: tail }, (_, index) => ({
        _id: `payload:${index}`,
        state: "applied",
        fieldId: "field:1",
        epoch: 1,
        table: "documents",
        rowId: "documents:1",
        field: "body",
        kind: "loro",
        appendCursor: cursor(index + 1),
        bytes: new Uint8Array([1, 2, 3, 4]).buffer,
      })),
      blobs: [blobRow({ _id: "blob:1", bytes: checkpointBytes, chunks: 1 })],
      blobChunks: [
        {
          _id: "chunk:1",
          blobId: "blob:1",
          ordinal: 0,
          bytes: new Uint8Array(checkpointBytes).fill(9).buffer,
        },
      ],
      revisionCrdt: links,
      revisionStaging: [],
    };
  }

  // A 2-byte checkpoint under a 3-effect tail of 4 bytes each clears `tailBytes * tail >= 2C`.
  async function fold(links: Row[] = [], options: FoldOptions = {}) {
    const store = database(foldSeed(links, options));
    const ctx = {
      db: { ...store.db, vars: { commitTs: commitTsPlaceholder }, replace: async () => undefined },
      meta: transactionMeta(options.headroom ?? 8 * 1024 * 1024),
    };
    await handler(commit)(ctx, {
      request: commitRequest(
        await Promise.all(
          Array.from({ length: options.effects ?? 1 }, (_, index) =>
            commitEffect({
              effectId: `effect:${index + 1}`,
              field: "body",
              kind: "loro",
              peerId: "42",
              intent: { op: "apply", updateHash: `update:${index + 1}` },
            }),
          ),
        ),
      ),
    });
    return store;
  }

  test("replaces the checkpoint it folded from and removes the superseded one", async () => {
    const store = await fold();
    const checkpoints = store.table("crdtCheckpoints");

    expect(checkpoints).toHaveLength(1);
    expect(checkpoints[0]?._id).not.toBe("checkpoint:1");
    expect(checkpoints[0]).toMatchObject({ epoch: 1, fieldId: "field:1", state: "ready" });
    expect(checkpoints[0]?.sourceCheckpointId).toBeUndefined();
    expect(store.table("blobs").map((row) => row._id)).not.toContain("blob:1");
    expect(store.table("blobChunks").map((row) => row._id)).not.toContain("chunk:1");
  });

  test("folds the checkpoint, its tail, and the effect into one causal base", async () => {
    const store = await fold();
    const [blobId] = store
      .table("crdtCheckpoints")
      .map((row) => row.blobId as string | undefined)
      .filter(Boolean);
    const [chunk] = store.table("blobChunks").filter((row) => row.blobId === blobId);

    // The fake verifier encodes what it imported: one checkpoint, three tail effects, this effect.
    expect(new Uint8Array(chunk?.bytes as ArrayBuffer)[0]).toBe(5);
  });

  test("carries the committed effect's cursor as the new causal boundary", async () => {
    const store = await fold();
    const [folded] = store.table("crdtCheckpoints");
    const newest = store
      .table("crdtPayloads")
      .map((row) => row.appendCursor as string)
      .sort()
      .at(-1);

    expect(folded?.throughCursor).toBe(newest);
  });

  test("leaves a tail below the minimum effect count unfolded", async () => {
    const store = await fold([], { tail: 2 });

    expect(store.table("crdtCheckpoints").map((row) => row._id)).toEqual(["checkpoint:1"]);
  });

  test("leaves a tail that has not paid for the rewrite unfolded", async () => {
    const store = await fold([], { checkpointBytes: 100 });

    expect(store.table("crdtCheckpoints").map((row) => row._id)).toEqual(["checkpoint:1"]);
  });

  test("refuses a fold the transaction has no headroom to write", async () => {
    const store = await fold([], { headroom: 1 });

    expect(store.table("crdtCheckpoints").map((row) => row._id)).toEqual(["checkpoint:1"]);
  });

  test("folds once for a batch of effects landing on one field", async () => {
    const store = await fold([], { effects: 3 });
    const checkpoints = store.table("crdtCheckpoints");

    expect(checkpoints).toHaveLength(1);
    expect(checkpoints[0]?._id).not.toBe("checkpoint:1");
    expect(store.table("blobs")).toHaveLength(1);
  });

  test("keeps a checkpoint a retained revision pins and records it as the source", async () => {
    const store = await fold([
      { _id: "link:1", revId: "revision:1", checkpointId: "checkpoint:1" },
    ]);
    const checkpoints = store.table("crdtCheckpoints");
    const folded = checkpoints.find((row) => row._id !== "checkpoint:1");

    expect(checkpoints.map((row) => row._id)).toContain("checkpoint:1");
    expect(folded?.sourceCheckpointId).toBe("checkpoint:1");
    expect(store.table("blobs").map((row) => row._id)).toContain("blob:1");
  });
});
