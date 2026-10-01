import { commitTsPlaceholder } from "../../src/runtime/value";
import { Frame, Update } from "../../src/merge/frame";
import { knownOf } from "../../src/component/merge/history";
import { describe, expect, test, vi } from "vitest";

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
  let materialized = 0;
  /** The clock each checkpoint import was handed, `undefined` for a checkpoint folded without one. */
  const clocks: unknown[] = [];
  /**
   * The real engine each fake shadows, so a structural placement is judged by the product's
   * admission: bytes a plumbing test invents never decode, and only real frames reach it.
   */
  const real: {
    engine?: new (
      epoch: bigint,
      lineage?: Uint8Array,
    ) => {
      admit: Function;
      replay: Function;
      import: Function;
      groupHeights: () => unknown[];
      snapshot: () => Uint8Array | null;
    };
  } = {};
  function FieldEngine(epoch: bigint, lineage?: Uint8Array) {
    created.push("field");
    let sources = 0;
    let bytes = 0;
    const inner = real.engine === undefined ? undefined : new real.engine(epoch, lineage);
    const shadow = (feed: () => void) => {
      try {
        feed();
      } catch {
        // A plumbing test's invented bytes are no group; the shadow holds only real frames.
      }
    };
    let author = "mock";
    return {
      import(source: ArrayBuffer) {
        sources += 1;
        bytes += source.byteLength;
        shadow(() => inner?.import(source));
      },
      replay(source: ArrayBuffer) {
        sources += 1;
        bytes += source.byteLength;
        shadow(() => inner?.replay(source));
      },
      importCheckpoint(source: ArrayBuffer, clock: unknown) {
        clocks.push(clock);
        sources += 1;
        bytes += source.byteLength;
        shadow(() => inner?.replay(source));
      },
      exportClock: () => EMPTY_CLOCK,
      // A placed group's id is its author's actor and a counter, as the wire spells it.
      verify: async (request: { actorId: string }) => {
        author = request.actorId;
        return "admitted";
      },
      admit: (...args: unknown[]) => inner?.admit(...args),
      placed: () => {
        const groupId = `${author}:${created.length}${sources}`;
        const known = { id: groupId, actorId: author, counter: "0", operations: [], digest: "" };
        const context = { leaves: [], encode: () => new Uint8Array(0) };
        return { groupId, height: 1n, known, root: "", context };
      },
      groupHeights: () => inner?.groupHeights() ?? [],
      snapshot: () => inner?.snapshot() ?? new Uint8Array([sources, bytes]),
      materialize: () => {
        materialized += 1;
        return { sources, bytes };
      },
    };
  }
  return { created, clocks, real, FieldEngine, materialized: () => materialized };
});

vi.mock("../../src/component/merge/engine", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../src/component/merge/engine")>();
  engines.real.engine = original.FieldEngine;
  return {
    ...original,
    FieldEngine: Object.assign(engines.FieldEngine, {
      carries: original.FieldEngine.carries,
    }),
  };
});

import { Fields } from "../../src/component/merge/field";
import { Reference } from "../../src/lib/reference";
import {
  create as revisionCreate,
  get as revisionGet,
  remove as revisionRemove,
  removePass as revisionRemovePass,
  restore as revisionRestore,
} from "../../src/component/rev";
import type { MutationCtx } from "../../src/component/server";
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
import { finalLineage } from "../testkit/merge/lineage";
import { GroupAuthor } from "../testkit/merge/author";
import { database, EMPTY_CLOCK, type Row } from "../testkit/database";
import {
  commitContext,
  commitRequest,
  transactionMeta,
  type CommitEffect,
} from "../testkit/commit";
import { path } from "../testkit/component";
import * as fn from "../testkit/registered";
import { at, first, forged, pluck, text } from "../testkit/value";
import { Context } from "../../src/merge/clock";
import type { Requirement } from "../../src/merge/requirement";
import {
  SEED_ACTOR,
  identityKey,
  lineageKey,
  provisionalKey,
  unhex,
} from "../../src/merge/identity";
import { ConvexError } from "convex/values";
import { bytesHash } from "../../src/lib/hash";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";

/**
 * One inserted row's field, and the settlements that would name its insert ambiguously; its keys
 * are derived as production derives them, and held to the Rust derivation by the storage lane's
 * `hegel-derivation` property.
 */
const lineageExample = async () => {
  const tokenIdentifier = "https://issuer.example|user:alpha";
  const [mutationId, insertOrdinal, table, rowId, field] = [
    "mutation:alpha",
    0,
    "notes",
    "row-1",
    "body",
  ] as const;
  const identity = unhex((await identityKey(tokenIdentifier)).slice(3));
  const provisional = unhex(
    (await provisionalKey(identity, mutationId, insertOrdinal, table, field)).slice(3),
  );
  return {
    tokenIdentifier,
    mutationId,
    insertOrdinal,
    table,
    rowId,
    conflictingRowId: "row-2",
    field,
    restoredEpoch: 7,
    invalidSettlements: [
      {
        name: "duplicate inserted row",
        inserts: [
          { ordinal: 0, table, id: rowId },
          { ordinal: 1, table, id: rowId },
        ],
      },
      {
        name: "noncanonical insert ordinal",
        inserts: [{ ordinal: 1, table, id: rowId }],
      },
    ],
    expected: {
      finalKey: await lineageKey({ kind: "final", table, rowId, field }),
      provisionalKey: await lineageKey({ kind: "provisional", digest: provisional }),
    },
  };
};

/** Restores schedule their field's collection; these tests run no scheduled work. */
const scheduler = { runAfter: async () => undefined };

const removal = (ref: unknown): boolean =>
  typeof ref === "object" && ref !== null && Reference.read(ref) === "rev:removePass";

/**
 * Removes a revision, then runs every removal pass it schedules, each at `limit` rows when given;
 * answers how many rows each pass deleted.
 */
async function removeAll(
  store: ReturnType<typeof database>,
  target: { table: string; rowId: string; revId: string },
  limit?: number,
): Promise<number[]> {
  const queued: Array<{ revId: string; limit: number }> = [];
  const passes = {
    runAfter: async (_delay: number, ref: unknown, args: { revId: string; limit: number }) => {
      if (removal(ref)) queued.push(args);
    },
  };
  await fn.invoke(revisionRemove, { db: store.db, scheduler: passes }, target);
  const spent: number[] = [];
  for (let next = queued.shift(); next !== undefined; next = queued.shift()) {
    const before = store.deleted.length;
    await fn.invoke(
      revisionRemovePass,
      { db: store.db, scheduler: passes },
      { ...next, limit: limit ?? next.limit },
    );
    spent.push(store.deleted.length - before);
  }
  return spent;
}

type Blob = { _id: string; hash?: string; bytes?: number; chunks?: number; state?: string };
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

describe("merge maintenance", () => {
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
          take: async () => (table === "revisions" ? [existing] : []),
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
    await removeAll(store, { table: "documents", rowId: "documents:1", revId: "revision:1" });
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
    const queued: Array<{ revId: string; limit: number }> = [];
    const passes = {
      runAfter: async (_delay: number, ref: unknown, args: { revId: string; limit: number }) => {
        if (removal(ref)) queued.push(args);
      },
    };

    await expect(
      fn.invoke(revisionRemove, { db: store.db, scheduler: passes }, target),
    ).resolves.toBeNull();
    await expect(fn.invoke(revisionGet, { db: store.db }, target)).resolves.toBeNull();
    await expect(
      fn.invoke(revisionRestore, { db: store.db, scheduler }, target),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });

    await fn.invoke(
      revisionRemovePass,
      { db: store.db, scheduler: passes },
      {
        revId: target.revId,
        limit: 2,
      },
    );
    expect(store.table("blobs")).toEqual([]);
    expect(store.table("chunks")).toHaveLength(1);
    expect(queued.at(-1)).toEqual({ revId: target.revId, limit: 2 });

    await removeAll(store, target);
    expect(store.table("chunks")).toEqual([]);
    expect(store.table("snapshots")).toEqual([]);
    expect(store.table("revisions")).toEqual([]);
  });

  test("a revision removal pass spends at most its limit and reschedules itself", async () => {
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
      blobs: [blobRow({ _id: "blob:1", bytes: 3, chunks: 1 })],
      chunks: [{ _id: "blobChunks:1", blobId: "blob:1", ordinal: 0, bytes, hash: "hash:blob:1" }],
    });
    const target = { table: "documents", rowId: "documents:1", revId: "revision:1" };
    const spent = await removeAll(store, target, 1);
    expect(spent.length).toBeGreaterThan(1);
    for (const deleted of spent) expect(deleted).toBeLessThanOrEqual(1);
    expect(store.table("snapshots")).toEqual([]);
    expect(store.table("chunks")).toEqual([]);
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
      { db, scheduler },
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

  test("restore advances the field epoch and removes nothing from the superseded one", async () => {
    const kept = (
      await structuralEffect({ effectId: "kept", actorId: "aa".repeat(16), counter: 0n, epoch: 1n })
    ).payload;
    const bytes = checkpointOf(kept);
    const hash = await bytesHash(bytes);
    const carried = Update.decode(new Uint8Array(bytes)).rekey(2n).buffer;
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
      // A restore republishes only groups the field admitted: the kept group's own admission.
      groups: [
        {
          _id: "groups:1",
          fieldId: "field:1",
          epoch: 1,
          groupId: `${"aa".repeat(16)}:0`,
          effectId: "kept",
          height: 1n,
          digest: knownOf(Frame.decode(new Uint8Array(kept))).digest,
        },
      ],
    });

    await expect(
      fn.invoke(
        revisionRestore,
        { db: store.db, scheduler },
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
      // The epoch this restore closed is retired and scheduled for collection, which removes
      // nothing now.
      { table: "retired", value: { fieldId: "field:1", epoch: 1 } },
      { table: "passes", value: { fieldId: "field:1", limit: 256 } },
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
          blobId: expect.any(String),
          bytes: carried.byteLength,
          hash: carriedHash,
          clock: expect.any(ArrayBuffer),
          createdAt: expect.any(Number),
          updatedAt: expect.any(Number),
        },
      },
      // The restored group is indexed in the new epoch, so a later restore can prove it too.
      {
        table: "groups",
        value: expect.objectContaining({
          fieldId: "field:1",
          epoch: 2,
          groupId: `${"aa".repeat(16)}:0`,
          height: 1n,
        }),
      },
      // Its cut, so a group standing on it is certified closed from rows.
      {
        table: "contexts",
        value: expect.objectContaining({ fieldId: "field:1", epoch: 2 }),
      },
    ]);
    expect(store.deleted).toEqual([]);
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
            appendCursor: 1n,
            bytes: new Uint8Array([1]).buffer,
          },
          {
            _id: "effect:2",
            fieldId: "field:2",
            epoch: 1,
            state: "applied",
            appendCursor: 2n,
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
      blobs: [{ _id: "blob:1", chunks: 1, state: "ready" }],
      chunks: [{ _id: "chunk:1", blobId: "blob:1", ordinal: 0, bytes: new Uint8Array([7]).buffer }],
      effects: [
        {
          _id: "effect:1",
          fieldId: "field:1",
          epoch: 1,
          state: "applied",
          appendCursor: 1n,
          bytes: new Uint8Array([1]).buffer,
        },
        {
          _id: "effect:3",
          fieldId: "field:1",
          epoch: 1,
          state: "applied",
          appendCursor: 3n,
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
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
    await expect(
      materializeRows(database({}), [
        {
          table: "documents",
          rowId: "documents:1",
          fields: Array.from({ length: 129 }, (_, i) => `field${i}`),
        },
      ]),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
  });

  test("rejects effect and byte bounds", async () => {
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
      appendCursor: BigInt(index),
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
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVARIANT" } });
    const oversized = new Uint8Array(2048).buffer;
    await expect(
      materializeRows(
        database({
          fields: [field],
          effects: Array.from({ length: 8190 }, (_, i) => effect(i, oversized)),
        }),
        [{ table: "documents", rowId: "documents:1", fields: ["body"] }],
      ),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVARIANT" } });

    const domainOversized = new Uint8Array(13 * 1024 * 1024).buffer;
    await expect(
      materializeRows(
        database(
          { fields: [field], effects: [effect(0, domainOversized)] },
          { transactionBytes: 16 * 1024 * 1024 },
        ),
        [{ table: "documents", rowId: "documents:1", fields: ["body"] }],
      ),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVARIANT" } });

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
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });

    const dualOverflow = new Uint8Array(13 * 1024 * 1024).buffer;
    await expect(
      materializeRows(
        database({
          fields: [field, titleField],
          effects: [effect(0, dualOverflow), effect(0, dualOverflow, "field:2")],
        }),
        [{ table: "documents", rowId: "documents:1", fields: ["body", "title"] }],
      ),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVARIANT" } });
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
      appendCursor: BigInt(index + 1),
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

  test("carries no recent window when the newest commit's run overflows it", async () => {
    const effect = (index: number, appendCursor: bigint, ordinal: number, bytes = 1) => ({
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
      appendCursor,
      ordinal,
      _creationTime: Date.now(),
      bytes: new Uint8Array(bytes).buffer,
    });
    const request = {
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
          mergeKinds: ["text"],
        },
      ],
    };
    const field = {
      _id: "field:1",
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "text",
      epoch: 1,
      detached: false,
    };
    const manifest = async (effects: Row[]) =>
      at(
        await fn.invoke(pull, { db: database({ fields: [field], effects }).db }, request),
        "merge",
        0,
      );
    // A tail that fits the listed bound travels whole; past it, the newest commit's run is what
    // overflows the recent window, so only the cursor is carried.
    const run = Array.from({ length: 33 }, (_, index) => effect(index, 2n, index));
    const lineage = await lineageKey({
      kind: "final",
      table: "documents",
      rowId: "documents:1",
      field: "body",
    });
    expect(await manifest([effect(33, 1n, 0), ...run])).toEqual({
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "text",
      epoch: 1,
      lineage,
      latestCursor: "00000000000000000002",
    });
    const oversized = [effect(0, 1n, 0), effect(1, 2n, 0), effect(2, 2n, 1, 16 * 1024)];
    expect(await manifest(oversized)).toEqual({
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind: "text",
      epoch: 1,
      lineage,
      latestCursor: "00000000000000000002",
    });
    expect(await manifest([effect(0, 1n, 0), effect(1, 2n, 0), effect(2, 2n, 1)])).toMatchObject({
      recent: {
        after: null,
        effects: [{ effectId: "effect:0" }, { effectId: "effect:1" }, { effectId: "effect:2" }],
      },
    });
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

async function commitEffect(input: {
  effectId: string;
  field: string;
  kind: "text" | "count" | "set" | "doc";
  actorId: string;
  intent: unknown;
  paged?: boolean;
}): Promise<CommitEffect> {
  const payload = new Uint8Array([1, 2, 3, 4]).buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: input.effectId,
    actorId: input.actorId,
    table: "documents",
    rowId: "documents:1",
    field: input.field,
    kind: input.kind,
    paged: input.paged ?? false,
    payload,
    hash,
    intent: input.intent === "merge" ? { op: "merge", updateHash: hash } : input.intent,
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
  requirements?: readonly Requirement[];
  paged?: boolean;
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
      authorContextRoot: unhex(new Context(context).root(epoch)),
      lineage: await finalLineage("documents", "documents:1", input.field ?? "body"),
      authorContext: context,
      requirements: input.requirements,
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
    paged: input.paged ?? false,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

async function settleEffects(effects: CommitEffect[]) {
  engines.created.length = 0;
  return await fn.invoke(commit, commitContext(), {
    request: commitRequest(effects),
  });
}

describe("merge verification engine", () => {
  test("records paged field updates without deriving the full value", async () => {
    const store = database({});
    const before = engines.materialized();
    const effect = await commitEffect({
      effectId: "paged:first",
      field: "body",
      kind: "doc",
      paged: true,
      actorId: SEED_ACTOR,
      intent: { op: "initialize", value: {} },
    });
    await fn.invoke(commit, commitContext(store), { request: commitRequest([effect]) });
    expect(engines.materialized()).toBe(before);
    expect(store.table("fields")).toEqual([
      expect.objectContaining({ field: "body", paged: true }),
    ]);
    expect(store.table("fields")[0]).not.toHaveProperty("value");
    expect(store.table("effects")).toHaveLength(1);
  });

  test("does not let a later effect change a field's storage placement", async () => {
    const store = database({});
    const first = await structuralEffect({
      effectId: "paged:first",
      actorId: "00000000000000000000000000000042",
      counter: 0n,
      paged: true,
    });
    await fn.invoke(commit, commitContext(store), { request: commitRequest([first]) });
    const next = await structuralEffect({
      effectId: "inline:next",
      actorId: "00000000000000000000000000000042",
      counter: 1n,
    });
    await expect(
      fn.invoke(commit, commitContext(store), { request: commitRequest([next], [], 2) }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
  });

  test("persists derived hosted lineages and reconciles each provisional identity once", async () => {
    const fixture = await lineageExample();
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
    }
  });
  test("rejects ambiguous or noncanonical settlement insert ordinals atomically", async () => {
    const fixture = await lineageExample();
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
      ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
      expect([store.table("lineages"), store.table("fields"), store.table("mutations")]).toEqual([
        [],
        [],
        [],
      ]);
    }
  });
  test("rejects lineage epoch rollback and overflow without patching", async () => {
    const fixture = await lineageExample();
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
      new Fields(forged<MutationCtx>({ db: store.db })).lineage(address, fixture.restoredEpoch - 1),
    ).rejects.toThrow("cannot go backwards");
    await expect(
      new Fields(forged<MutationCtx>({ db: store.db })).lineage(
        address,
        Number.MAX_SAFE_INTEGER + 1,
      ),
    ).rejects.toThrow("epoch is invalid");
    expect(store.table("lineages")).toEqual([lineage]);
    expect(store.patched).toEqual([]);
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
            intent: "merge",
          }),
        ]),
      ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
    },
  );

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
      expect.objectContaining({ appendCursor: store.commitTs(), ordinal: 0 }),
    ]);
  });

  test.each([
    ["places", true],
    ["refuses", false],
  ] as const)(
    "%s a structural update by its map requirement, judged from slot rows and never the folded field",
    async (_verdict, holding) => {
      const store = database({});
      const ctx = commitContext(store);
      const writer = "00000000000000000000000000000042";
      await fn.invoke(commit, ctx, {
        request: commitRequest([
          await structuralEffect({ effectId: "effect:k0", actorId: writer, counter: 0n }),
        ]),
      });
      store.beginCommit();
      engines.created.length = 0;
      const assigned = new Uint8Array(25);
      assigned.set(unhex(writer));
      const effect = await structuralEffect({
        effectId: "effect:required",
        actorId: "00000000000000000000000000000043",
        counter: 0n,
        context: [{ actorId: writer, counter: 0n, height: 1n }],
        requirements: [
          {
            address: null,
            selector: { kind: "map", key: "k0" },
            holds: "operation",
            operation: holding ? assigned : null,
          },
        ],
      });
      const committed = fn.invoke(commit, ctx, { request: commitRequest([effect], [], 2) });
      if (holding) {
        await committed;
        expect(store.table("groups")).toHaveLength(2);
      } else {
        await expect(committed).rejects.toSatisfy(
          (error: unknown) =>
            error instanceof ConvexError &&
            at(error.data, "code") === "EMBEDDED_INADMISSIBLE" &&
            at(error.data, "refusal") === "requirementNotHeld",
        );
        expect(store.table("groups")).toHaveLength(1);
      }
      expect(engines.created).toEqual([]);
    },
  );

  test("replays an accepted push by its settlement after its requirement stops holding", async () => {
    const store = database({});
    const ctx = commitContext(store);
    const request = commitRequest([
      await structuralEffect({
        effectId: "effect:replayed",
        actorId: "00000000000000000000000000000043",
        counter: 0n,
        requirements: [
          {
            address: null,
            selector: { kind: "map", key: "k0" },
            holds: "operation",
            operation: null,
          },
        ],
      }),
    ]);
    await fn.invoke(commit, ctx, { request });
    store.beginCommit();
    await fn.invoke(commit, ctx, {
      request: {
        ...commitRequest(
          [
            await structuralEffect({
              effectId: "effect:k0",
              actorId: "00000000000000000000000000000044",
              counter: 0n,
            }),
          ],
          [],
          2,
        ),
        replicaId: "00000000000000000000000000000002",
      },
    });
    const replayed = await fn.invoke(commit, ctx, { request }).then(
      () => undefined,
      (error: unknown) => (error instanceof ConvexError ? at(error.data, "code") : error),
    );
    expect(replayed).toBe("EMBEDDED_DUPLICATE");
    expect(store.table("groups")).toHaveLength(2);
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

  test("types every structural append refusal instead of describing it", async () => {
    const actorId = "00000000000000000000000000000042";
    const refusal = async (effect: CommitEffect) => {
      const store = database({});
      const error = await fn
        .invoke(commit, commitContext(store), { request: commitRequest([effect]) })
        .then(
          () => undefined,
          (thrown: unknown) => thrown,
        );
      expect(store.table("groups")).toEqual([]);
      return error instanceof ConvexError
        ? { code: at(error.data, "code"), refusal: at(error.data, "refusal") }
        : { thrown: String(error) };
    };
    const valid = await structuralEffect({ effectId: "effect:typed", actorId, counter: 0n });
    const truncated = new Uint8Array(valid.payload).slice(0, 40).buffer;
    expect(
      await refusal({
        ...valid,
        payload: truncated,
        hash: await bytesHash(truncated),
        intent: { op: "merge", updateHash: await bytesHash(truncated) },
      }),
    ).toEqual({ code: "EMBEDDED_INADMISSIBLE", refusal: "truncated" });
    expect(
      await refusal({ ...valid, intent: { op: "merge", updateHash: "0".repeat(64) } }),
    ).toEqual({ code: "EMBEDDED_INADMISSIBLE", refusal: "intentMismatch" });
    expect(await refusal({ ...valid, actorId: "00000000000000000000000000000043" })).toEqual({
      code: "EMBEDDED_INADMISSIBLE",
      refusal: "actorMismatch",
    });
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
    ).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError && at(error.data, "refusal") === "contextMismatch",
    );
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

  test("a duplicate answers with the settlement as stored, not the retry's rolled-back row", async () => {
    // A retried insert runs the handler again and binds its seed effect to a fresh hosted row
    // that the duplicate refusal rolls back; the stored settlement names the row that exists.
    const stored = {
      mutationId: "mutation:1",
      outcome: "applied",
      result: null,
      inserts: [{ ordinal: 0, table: "documents", id: "documents:hosted-1" }],
      schedules: [],
      uploads: [],
      revisions: [],
      merge: [
        {
          effectId: "effect:seed",
          table: "documents",
          rowId: "documents:hosted-1",
          field: "body",
          kind: "doc",
          hash: "hash:seed",
        },
      ],
      authoritative: [],
    };
    const store = database({
      mutations: [
        {
          _id: "mutation:row",
          replicaId: "00000000000000000000000000000001",
          commitSeq: 1n,
          mutationId: "mutation:1",
          replayId: "replay:1",
          fingerprint: "fingerprint:1",
          logicalFingerprint: "logical:1",
          settlement: stored,
        },
      ],
    });
    const seed = {
      ...(await commitEffect({
        effectId: "effect:seed",
        field: "body",
        kind: "doc",
        actorId: SEED_ACTOR,
        intent: { op: "initialize", value: {} },
      })),
      rowId: "documents:hosted-2",
      hash: "hash:seed",
    };
    const request = {
      ...commitRequest([seed]),
      settlement: {
        ...stored,
        inserts: [{ ordinal: 0, table: "documents", id: "documents:hosted-2" }],
      },
    };
    const refused = await fn.invoke(commit, commitContext(store), { request }).then(
      () => undefined,
      (error: unknown) => (error instanceof ConvexError ? error.data : undefined),
    );
    expect(refused).toEqual({
      code: "EMBEDDED_DUPLICATE",
      message: "Mutation was already applied.",
      settlement: stored,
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
        kind: "doc",
        actorId: SEED_ACTOR,
        intent: { op: "initialize", value: { seed: "s" } },
      }),
    );

    // The device pushed the seed but has not ingested its settlement, so it still witnesses genesis.
    const spliced = await commitOne(
      "00000000000000000000000000000001",
      "replay:2",
      await structuralEffect({
        effectId: "effect:2",
        actorId: "00000000000000000000000000000042",
        counter: 0n,
        context: [],
      }),
      genesis,
    );
    expect(pluck(at(spliced, "merge"), "effectId")).toEqual(["effect:2"]);

    // Its own unsettled splice is in the tail too, and is likewise part of the base it read.
    const again = await commitOne(
      "00000000000000000000000000000001",
      "replay:3",
      await structuralEffect({
        effectId: "effect:3",
        actorId: "00000000000000000000000000000042",
        counter: 1n,
        context: [{ actorId: "00000000000000000000000000000042", counter: 0n, height: 1n }],
      }),
      genesis,
    );
    expect(pluck(at(again, "merge"), "effectId")).toEqual(["effect:3"]);

    // A second device appends without a witness of its own; its effect is foreign to the first.
    await commitOne(
      "00000000000000000000000000000002",
      "replay:4",
      await structuralEffect({
        effectId: "effect:4",
        actorId: "00000000000000000000000000000043",
        counter: 0n,
        context: [],
      }),
    );
    await expect(
      commitOne(
        "00000000000000000000000000000001",
        "replay:5",
        await structuralEffect({
          effectId: "effect:5",
          actorId: "00000000000000000000000000000042",
          counter: 2n,
          context: [{ actorId: "00000000000000000000000000000042", counter: 1n, height: 2n }],
        }),
        genesis,
      ),
    ).rejects.toThrow("EMBEDDED_REBASE");
  });
});

interface FoldOptions {
  effects?: number;
  headroom?: number;
  tail?: number;
}

describe("merge fold", () => {
  const FIELD_ID = "field:1";

  function foldSeed(links: Row[] = [], options: FoldOptions = {}) {
    const tail = options.tail ?? 4;
    const checkpointBytes = 2;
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

  test("leaves a tail below the minimum effect count unfolded", async () => {
    const store = await fold([], { tail: 3 });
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
      from: 0,
      chunks: [{ bytes: new Uint8Array([1]).buffer, hash: "hash:chunk" }],
      hash: "hash:late",
      state: new Uint8Array(32).buffer,
      clock: new Uint8Array([0]).buffer,
    });
    expect(store.table("checkpoints").map((row) => row._id)).toEqual(["checkpoint:1"]);
    expect(store.table("blobs").map((row) => row._id)).toEqual(["blob:1"]);
  });
});

/** One frame as the checkpoint that folds it: its length, then the frame. */
function checkpointOf(frame: ArrayBuffer): ArrayBuffer {
  const out = new Uint8Array(4 + frame.byteLength);
  new DataView(out.buffer).setUint32(0, frame.byteLength, false);
  out.set(new Uint8Array(frame), 4);
  return out.buffer;
}
