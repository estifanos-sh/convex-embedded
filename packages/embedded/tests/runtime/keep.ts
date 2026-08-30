/**
 * The data-lifecycle cluster of `AGENTS.md`, written from the specification rather than from the
 * code.
 *
 * @remarks
 * Every assertion here is derived from the law text alone. The subject is what a device keeps and
 * what it is allowed to destroy, and none of it is observable below the client: dormancy and seeded
 * conversion happen inside the candidate migration `client.open` drives, and the no-removal laws
 * are statements about a runtime nobody asked to maintain anything. So the lane is `runtime` and
 * the vehicle is a real client over the native store, reopened afterwards as a bare store to read
 * the durable records the client never publishes.
 *
 * Where a test fails, the failure is the deliverable: it is the comparison between the
 * specification and the implementation that the law registry says nothing has been performing.
 *
 * @internal
 */
import { rmSync } from "node:fs";

import { type DataModelFromSchemaDefinition, makeFunctionReference } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { createConvexEmbeddedClientForTest } from "../../src/node/client";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { defineFunctions } from "../../src/runtime/functions";
import type { StoreBinding } from "../../src/storage/binding";
import { defineEmbeddedSchema, replicatedTable, toStoreSchema } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { nativeModule } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";

/** The release under which the collaborative history is authored. */
const textSchema = defineEmbeddedSchema({
  documents: replicatedTable({ body: e.text(), title: v.string() }).index("by_title", ["title"]),
});
/** `body` dropped outright and nothing put in its place: the field set changes and nothing else. */
const droppedSchema = defineEmbeddedSchema({
  documents: replicatedTable({ title: v.string() }).index("by_title", ["title"]),
});
/** A new required CRDT field declared on a table whose rows predate it. */
const addedSchema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    note: e.doc(v.any()),
    title: v.string(),
  }).index("by_title", ["title"]),
});
/** The remedy the refusal names: the same new field, declared optional. */
const optionalAddedSchema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    note: v.optional(e.doc(v.any())),
    title: v.string(),
  }).index("by_title", ["title"]),
});
/** `body` demoted from a CRDT field to a plain one, the law's other dropped disposition. */
const demotedSchema = defineEmbeddedSchema({
  documents: replicatedTable({ body: v.optional(v.string()), title: v.string() }).index(
    "by_title",
    ["title"],
  ),
});
/** The release `textSchema` converts from: `body` is an ordinary string column. */
const plainSchema = defineEmbeddedSchema({
  documents: replicatedTable({ body: v.string(), title: v.string() }).index("by_title", ["title"]),
});

type TextModel = DataModelFromSchemaDefinition<typeof textSchema>;
const text = defineFunctions<TextModel>().replicated;
const textModules = {
  create: text.mutation({
    args: { body: v.string(), title: v.string() },
    handler: (ctx, args) => ctx.db.insert("documents", args),
  }),
  splice: text.mutation({
    args: { id: v.id("documents"), index: v.number(), insert: v.string() },
    returns: v.null(),
    handler: async (ctx, args) => {
      await ctx.db.text.splice("documents", args.id, "body", {
        index: args.index,
        delete: 0,
        insert: args.insert,
      });
      return null;
    },
  }),
  list: text.query({ args: {}, handler: (ctx) => ctx.db.query("documents").collect() }),
};

type DroppedModel = DataModelFromSchemaDefinition<typeof droppedSchema>;
const droppedModules = {
  list: defineFunctions<DroppedModel>().replicated.query({
    args: {},
    handler: (ctx) => ctx.db.query("documents").collect(),
  }),
};

type AddedModel = DataModelFromSchemaDefinition<typeof addedSchema>;
const addedModules = {
  list: defineFunctions<AddedModel>().replicated.query({
    args: {},
    handler: (ctx) => ctx.db.query("documents").collect(),
  }),
};

type OptionalAddedModel = DataModelFromSchemaDefinition<typeof optionalAddedSchema>;
const optionalAddedModules = {
  list: defineFunctions<OptionalAddedModel>().replicated.query({
    args: {},
    handler: (ctx) => ctx.db.query("documents").collect(),
  }),
};

type DemotedModel = DataModelFromSchemaDefinition<typeof demotedSchema>;
const demotedModules = {
  list: defineFunctions<DemotedModel>().replicated.query({
    args: {},
    handler: (ctx) => ctx.db.query("documents").collect(),
  }),
};

type PlainModel = DataModelFromSchemaDefinition<typeof plainSchema>;
const plain = defineFunctions<PlainModel>().replicated;
const plainModules = {
  create: plain.mutation({
    args: { body: v.string(), title: v.string() },
    handler: (ctx, args) => ctx.db.insert("documents", args),
  }),
  list: plain.query({ args: {}, handler: (ctx) => ctx.db.query("documents").collect() }),
};

const create = makeFunctionReference<"mutation", { body: string; title: string }, string>(
  "documents:create",
);
const splice = makeFunctionReference<
  "mutation",
  { id: string; index: number; insert: string },
  null
>("documents:splice");
const listDocuments = makeFunctionReference<
  "query",
  Record<string, never>,
  Array<{ _id: string; body?: string; title: string }>
>("documents:list");

type Row = { _id: string; body?: string; title: string };
type ClientOptions = Parameters<typeof createConvexEmbeddedClientForTest>[0];
type Client = ReturnType<typeof createConvexEmbeddedClientForTest>;
function openStore(path: string): Promise<StoreBinding> {
  return nativeModule().Store.open(
    path,
    EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
  ) as Promise<StoreBinding>;
}

function client(
  path: string,
  schema: ClientOptions["schema"],
  modules: ClientOptions["modules"][string],
): Client {
  return createConvexEmbeddedClientForTest(
    { schema, modules: { documents: modules }, path },
    nativeModule(),
  );
}

/**
 * Opens a client on `path` under `schema`, runs `body`, and always closes. Reopening one path under
 * a different schema is how a release upgrade reaches the candidate migration.
 */
async function opened<T>(
  path: string,
  schema: ClientOptions["schema"],
  modules: ClientOptions["modules"][string],
  body: (open: Client) => Promise<T>,
): Promise<T> {
  const open = client(path, schema, modules);
  try {
    await open.open();
    return await body(open);
  } finally {
    await open.close();
  }
}

const rows = (open: Client): Promise<Row[]> => open.query(listDocuments, {});

/** Authors one document with a collaborative body and one further operation on it. */
async function authored(path: string): Promise<string> {
  return opened(path, textSchema, textModules, async (open) => {
    const id = await open.mutation(create, {
      body: "history",
      title: "one",
    });
    await open.mutation(splice, { id, index: 7, insert: "!" });
    return id;
  });
}

/** Reads durable records the client never publishes. The client must be closed: one store owner. */
async function durable<T>(path: string, read: (store: StoreBinding) => Promise<T>): Promise<T> {
  const store = await openStore(path);
  try {
    return await read(store);
  } finally {
    await store.close();
  }
}

/** The bytes of every stored causal effect of one field, oldest first. */
async function effects(store: StoreBinding, rowId: string, field: string): Promise<number[][]> {
  const manifest = await store.crdtManifestRead({ table: "documents", rowId, field });
  if (manifest === null || manifest === undefined) return [];
  const page = await store.crdtEffectPageRead({
    table: "documents",
    rowId,
    field,
    epoch: manifest.epoch,
    limit: 4_096,
  });
  return page.entries.map((entry) => [...entry.bytes]);
}

describe("a CRDT field the target schema no longer declares", () => {
  test("law:dropped-field-dormant — a schema that stops declaring the field opens the store rather than refusing", async () => {
    const path = temporaryPath("keep_dropped_opens");
    try {
      await authored(path);
      const upgraded = client(path, droppedSchema, droppedModules);
      try {
        await expect(upgraded.open()).resolves.toBeUndefined();
      } finally {
        await upgraded.close();
      }

      const demotion = client(path, demotedSchema, demotedModules);
      try {
        await expect(demotion.open()).resolves.toBeUndefined();
      } finally {
        await demotion.close();
      }
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("law:dropped-field-dormant — the field's causal state stays durable through the generation that dropped it", async () => {
    const path = temporaryPath("keep_dropped_dormant");
    try {
      const id = await authored(path);
      const before = await durable(path, (store) => effects(store, id, "body"));
      expect(before.length).toBeGreaterThan(0);

      await opened(path, droppedSchema, droppedModules, rows);
      expect(await durable(path, (store) => effects(store, id, "body"))).toEqual(before);
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("law:dropped-field-dormant — a later release that declares the same field and kind again reclaims it", async () => {
    const path = temporaryPath("keep_dropped_reclaims");
    try {
      const id = await authored(path);
      await opened(path, droppedSchema, droppedModules, rows);
      const reclaimed = await opened(path, textSchema, textModules, rows);
      expect(reclaimed.find((row) => row._id === id)?.body).toBe("history!");
    } finally {
      rmSync(path, { force: true });
    }
  });

  // The law names demotion to a plain field as the same disposition as an outright drop, so it gets
  // its own pin: fixing one route must not leave the other silently red.
  test("law:dropped-field-dormant — a field demoted to a plain field is reclaimed when it is declared again", async () => {
    const path = temporaryPath("keep_demoted_reclaims");
    try {
      const id = await authored(path);
      await opened(path, demotedSchema, demotedModules, rows);
      const reclaimed = await opened(path, textSchema, textModules, rows);
      expect(reclaimed.find((row) => row._id === id)?.body).toBe("history!");
    } finally {
      rmSync(path, { force: true });
    }
  });
});

describe("a CRDT field a live table did not declare before", () => {
  test("law:validation-message — a new required CRDT field is refused by name, and the active generation is preserved", async () => {
    const path = temporaryPath("keep_added_refused");
    try {
      const id = await authored(path);
      const upgraded = client(path, addedSchema, addedModules);
      let failure: Error | undefined;
      try {
        failure = await upgraded.open().then(
          () => undefined,
          (error: unknown) => error as Error,
        );
      } finally {
        await upgraded.close();
      }
      expect(failure?.message).toMatch(/Candidate migration generation \d+ rejected documents row/);
      expect(failure?.message).toContain(JSON.stringify(id));
      expect(failure?.message).toContain("documents.note is required but absent");

      const preserved = await opened(path, textSchema, textModules, rows);
      expect(preserved.find((row) => row._id === id)?.body).toBe("history!");
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("law:validation-message — declaring the same new field optional opens, keeps every row, and keeps the field collaborative", async () => {
    const path = temporaryPath("keep_added_optional");
    try {
      const id = await authored(path);
      const kept = await opened(path, optionalAddedSchema, optionalAddedModules, rows);
      expect(kept.find((row) => row._id === id)?.body).toBe("history!");

      const documents = toStoreSchema(optionalAddedSchema).tables.find(
        (table) => table.name === "documents",
      );
      expect(documents?.crdtFields?.map((field) => field.field)).toContain("note");
    } finally {
      rmSync(path, { force: true });
    }
  });
});

describe("a plain field that becomes a CRDT field", () => {
  test("law:seeded-conversion — migration carries the row's stored plain value through the conversion", async () => {
    const path = temporaryPath("keep_seed_carried");
    try {
      await opened(path, plainSchema, plainModules, (open) =>
        open.mutation(create, { body: "history", title: "one" }),
      );
      const converted = await opened(path, textSchema, textModules, rows);
      expect(converted.map((row) => row.body)).toEqual(["history"]);
    } finally {
      rmSync(path, { force: true });
    }
  });

  // The byte-identical half of the law, checked on the seeding path that is still reachable: a
  // plain value written into a declared CRDT field. Two devices author the same value and their
  // seed effects must agree byte for byte, because a seed authored under a device-specific peer
  // would merge as a second copy of the text rather than as the same one.
  test("law:seeded-conversion — two devices seed the same value byte-identically", async () => {
    const paths = [temporaryPath("keep_seed_device_a"), temporaryPath("keep_seed_device_b")];
    try {
      const seeds: Array<number[] | undefined> = [];
      for (const path of paths) {
        const id = await opened(path, textSchema, textModules, (open) =>
          open.mutation(create, {
            body: "history",
            title: "one",
          }),
        );
        seeds.push((await durable(path, (store) => effects(store, id, "body")))[0]);
      }
      // The two fallbacks differ so that a pair of missing seeds fails rather than agrees.
      expect(seeds[0] ?? null).toEqual(seeds[1] ?? undefined);
    } finally {
      for (const path of paths) rmSync(path, { force: true });
    }
  });
});

describe("a runtime nobody asked to maintain anything", () => {
  const edits = 64;
  const chunk = "x".repeat(1_024);

  /**
   * Authors one document and `edits` further operations on its CRDT field, then reopens the store.
   * The reopen matters: a startup sweep is the other place a background heuristic would run.
   */
  async function load(path: string): Promise<string> {
    const id = await opened(path, textSchema, textModules, async (open) => {
      const rowId = await open.mutation(create, {
        body: "history",
        title: "one",
      });
      for (let index = 0; index < edits; index += 1) {
        await open.mutation(splice, { id: rowId, index: 0, insert: chunk });
      }
      return rowId;
    });
    await opened(path, textSchema, textModules, rows);
    return id;
  }

  test("law:no-removal-policy — no write count or byte threshold removes a stored causal effect", async () => {
    const path = temporaryPath("keep_no_removal");
    try {
      const id = await load(path);
      // One effect seeds the inserted value and every splice authors one more. A store that dropped
      // any of them removed application data on a threshold no application asked it to apply.
      expect((await durable(path, (store) => effects(store, id, "body"))).length).toBe(edits + 1);
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("law:no-removal-policy — the authored text is whole after the same load", async () => {
    const path = temporaryPath("keep_no_removal_value");
    try {
      await load(path);
      const body = await opened(
        path,
        textSchema,
        textModules,
        async (open) => (await rows(open))[0]?.body,
      );
      expect(body).toBe(`${chunk.repeat(edits)}history`);
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("law:no-automatic-maintenance — a runtime the application never scheduled against schedules nothing", async () => {
    const path = temporaryPath("keep_no_schedule");
    try {
      await load(path);
      expect(await durable(path, (store) => store.scheduleRead())).toEqual([]);
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("law:compaction-internal — a runtime that never pushes writes no checkpoint", async () => {
    const path = temporaryPath("keep_no_checkpoint");
    try {
      const id = await load(path);
      // The fold is bounded to a push that has already read the field's checkpoint and tail. A
      // local-only runtime never pushes, so nothing may fold and no checkpoint may exist.
      const checkpoint = await durable(path, (store) =>
        store.crdtCheckpointRead({ table: "documents", rowId: id, field: "body", epoch: 0 }),
      );
      expect(checkpoint ?? null).toBeNull();
    } finally {
      rmSync(path, { force: true });
    }
  });
});
