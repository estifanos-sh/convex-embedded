import { commitTsPlaceholder } from "../../src/runtime/value";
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
  /**
   * The real engine each fake shadows, so a structural placement is judged by the product's
   * admission: bytes a plumbing test invents never decode, and only real frames reach it.
   */
  const real: {
    engine?: new (lineage?: Uint8Array) => {
      admit: Function;
      replay: Function;
      import: Function;
      groupHeights: () => unknown[];
    };
  } = {};
  function FieldEngine(lineage?: Uint8Array) {
    created.push("field");
    let sources = 0;
    let bytes = 0;
    const inner = real.engine === undefined ? undefined : new real.engine(lineage);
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
        // The empty context: a trie with no branch to file and an empty summary.
        const context = {
          trie: () => ({ summary: new Uint8Array(0), fresh: () => [] }),
        };
        return { groupId, height: 1n, known, root: "", context };
      },
      groupHeights: () => inner?.groupHeights() ?? [],
      materialize: () => {
        materialized += 1;
        return { sources, bytes };
      },
    };
  }
  return { created, real, FieldEngine, materialized: () => materialized };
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

import {
  create as revisionCreate,
  get as revisionGet,
  remove as revisionRemove,
  restore as revisionRestore,
} from "../../src/component/rev";
import { causalRead, commit, detach, materialize } from "../../src/component/protocol";
import { finalLineage } from "../testkit/merge/lineage";
import { GroupAuthor } from "../testkit/merge/author";
import { database, EMPTY_CLOCK } from "../testkit/database";
import {
  commitContext,
  commitRequest,
  transactionMeta,
  type CommitEffect,
} from "../testkit/commit";
import * as fn from "../testkit/registered";
import { at, pluck, text } from "../testkit/value";
import { Context } from "../../src/merge/clock";
import {
  SEED_ACTOR,
  identityKey,
  lineageKey,
  provisionalKey,
  unhex,
} from "../../src/merge/identity";
import { ConvexError } from "convex/values";
import { bytesHash } from "../../src/lib/hash";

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
    invalidSettlements: [
      {
        name: "duplicate inserted row",
        inserts: [
          { ordinal: 0, table, id: rowId },
          { ordinal: 1, table, id: rowId },
        ],
      },
      {
        name: "descending insert ordinals",
        inserts: [
          { ordinal: 1, table, id: rowId },
          { ordinal: 0, table, id: `${rowId}2` },
        ],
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

  test("removing a retained revision deletes its row alone, and the active one stays", async () => {
    const revision = {
      groupId: "group:1",
      table: "documents",
      rowId: "documents:1",
      origin: "savepoint",
      deleted: false,
      value: { title: "draft", body: "kept by value" },
      createdAt: 1,
    };
    const store = database({
      revisions: [
        { ...revision, _id: "revisions:1", revId: "revision:1", status: "retained" },
        { ...revision, _id: "revisions:2", revId: "revision:2", status: "active" },
      ],
    });
    const at = { table: "documents", rowId: "documents:1" };
    await expect(
      fn.invoke(revisionRemove, { db: store.db, scheduler }, { ...at, revId: "revision:1" }),
    ).resolves.toBeNull();
    expect(store.deleted).toEqual([{ table: "revisions", id: "revisions:1" }]);
    await expect(
      fn.invoke(revisionGet, { db: store.db }, { ...at, revId: "revision:1" }),
    ).resolves.toBeNull();
    await expect(
      fn.invoke(revisionRemove, { db: store.db, scheduler }, { ...at, revId: "revision:2" }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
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
        withIndex: () => ({ collect: async () => (table === "fields" ? [field] : []) }),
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

  test("restore marks the revision active and hands back its value, touching no field", async () => {
    const revision = {
      _id: "revisions:1",
      revId: "revision:1",
      groupId: "group:1",
      table: "documents",
      rowId: "documents:1",
      origin: "savepoint",
      status: "retained",
      deleted: false,
      value: { title: "draft", body: "saved" },
      createdAt: 1,
    };
    const store = database({
      revisions: [revision],
      fields: [
        {
          _id: "field:1",
          table: "documents",
          rowId: "documents:1",
          field: "body",
          kind: "text",
          detached: false,
        },
      ],
    });
    await expect(
      fn.invoke(
        revisionRestore,
        { db: store.db, scheduler },
        { table: "documents", rowId: "documents:1", revId: "revision:1" },
      ),
    ).resolves.toMatchObject({
      revId: "revision:1",
      status: "active",
      value: { title: "draft", body: "saved" },
    });
    expect(store.patched).toEqual([
      { table: "revisions", id: "revisions:1", value: { status: "active" } },
    ]);
    expect(store.inserted).toEqual([]);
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
            detached: true,
          },
          {
            _id: "field:2",
            table: "documents",
            rowId: "documents:2",
            field: "body",
            kind: "text",
            detached: true,
          },
        ],
      },
      {
        beforeFieldsRead: (rowId) => {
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
            detached: false,
          },
          {
            _id: "field:2",
            table: "documents",
            rowId: "documents:1",
            field: "title",
            kind: "text",
            detached: false,
          },
        ],
      },
      { beforeFieldsRead: (rowId) => void started.push(rowId) },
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
          body: "",
          title: "",
        },
      },
    ]);
    expect(started).toEqual(["documents:1"]);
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
});

function materializeRows(
  store: ReturnType<typeof database>,
  rows: Array<{ table: string; rowId: string; fields: string[] }>,
) {
  return fn.invoke(materialize, { db: store.db }, { rows });
}

async function commitEffect(input: {
  effectId: string;
  field: string;
  kind: "text" | "count" | "set" | "doc";
  actorId: string;
  intent: unknown;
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
  context?: Array<{ actorId: string; counter: bigint; height: bigint }>;
  field?: string;
}): Promise<CommitEffect> {
  const context = (input.context ?? []).map((leaf) => ({
    actor: unhex(leaf.actorId),
    counter: leaf.counter,
    height: leaf.height,
  }));
  const lineage = await finalLineage("documents", "documents:1", input.field ?? "body");
  const groupId = new Uint8Array(24);
  groupId.set(unhex(input.actorId));
  new DataView(groupId.buffer).setBigUint64(16, input.counter, false);
  const author = new GroupAuthor(
    {
      groupId,
      authorContextRoot: unhex(new Context(context).root(lineage)),
      lineage,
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

async function settleEffects(effects: CommitEffect[]) {
  engines.created.length = 0;
  return await fn.invoke(commit, commitContext(), {
    request: commitRequest(effects),
  });
}

describe("merge verification engine", () => {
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
        scheduler,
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
      });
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
  test("rejects ambiguous or unordered settlement insert ordinals atomically", async () => {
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
        scheduler,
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

  test("replays an accepted push by its settlement after later groups land", async () => {
    const store = database({});
    const ctx = commitContext(store);
    const request = commitRequest([
      await structuralEffect({
        effectId: "effect:replayed",
        actorId: "00000000000000000000000000000043",
        counter: 0n,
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
            outcome: "applied",
            result: null,
          },
        },
      });
    const genesis = [{ table: "documents", rowId: "documents:1", field: "body", genesis: true }];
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
