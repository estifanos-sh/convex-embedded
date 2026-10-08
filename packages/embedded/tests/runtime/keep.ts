import { forged } from "../testkit/value";
import { rmSync } from "node:fs";

import { type DataModelFromSchemaDefinition, makeFunctionReference } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { ConvexEmbeddedClient, type ConvexEmbeddedClientOptions } from "../../src/node/client";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { defineFunctions } from "../testkit/functions";
import type { NativeBinding } from "../../src/storage/native";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { nativeModule, openBinding } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";

/** The release under which the collaborative history is authored. */
const textSchema = defineEmbeddedSchema({
  documents: replicatedTable({ body: e.text(), title: v.string() }).index("by_title", ["title"]),
});
/** `body` dropped outright and nothing put in its place: the field set changes and nothing else. */
const droppedSchema = defineEmbeddedSchema({
  documents: replicatedTable({ title: v.string() }).index("by_title", ["title"]),
});
/** A new required merge field declared on a table whose rows predate it. */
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
    note: e.doc(v.any()).optional(),
    title: v.string(),
  }).index("by_title", ["title"]),
});
/** `body` demoted from a merge field to a plain one, the law's other dropped disposition. */
const demotedSchema = defineEmbeddedSchema({
  documents: replicatedTable({ body: v.string().optional(), title: v.string() }).index("by_title", [
    "title",
  ]),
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
      // The embedded schema's body is collaborative, which this test model types as absent.
      const db = forged<{
        get(id: string): Promise<{ body: string } | null>;
        patch(id: string, value: { body: string }): Promise<void>;
      }>(ctx.db);
      const document = await db.get(args.id);
      if (document === null) throw new Error("missing");
      const body = Array.from(document.body);
      body.splice(args.index, 0, ...Array.from(args.insert));
      await db.patch(args.id, { body: body.join("") });
      return null;
    },
  }),
  retitle: text.mutation({
    args: { id: v.id("documents"), title: v.string() },
    returns: v.null(),
    handler: async (ctx, args) => {
      await ctx.db.patch(args.id, { title: args.title });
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
const retitle = makeFunctionReference<"mutation", { id: string; title: string }, null>(
  "documents:retitle",
);
const listDocuments = makeFunctionReference<
  "query",
  Record<string, never>,
  Array<{ _id: string; body?: string; title: string }>
>("documents:list");

type Row = { _id: string; body?: string; note?: unknown; title: string };
type ClientOptions = ConvexEmbeddedClientOptions;
type Client = ConvexEmbeddedClient;
function openStore(path: string): Promise<NativeBinding> {
  return openBinding(nativeModule().Store, path, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY);
}

function client(
  path: string,
  schema: ClientOptions["schema"],
  modules: ClientOptions["modules"][string],
): Client {
  return new ConvexEmbeddedClient({
    schema,
    modules: { documents: modules },
    path,
  });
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
async function durable<T>(path: string, read: (store: NativeBinding) => Promise<T>): Promise<T> {
  const store = await openStore(path);
  try {
    return await read(store);
  } finally {
    await store.close();
  }
}

describe("a merge field the target schema no longer declares", () => {
  test("a schema that stops declaring the field opens the store rather than refusing", async () => {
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

  test("a later release that declares the same field and kind again reclaims it", async () => {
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
  test("a field demoted to a plain field is reclaimed when it is declared again", async () => {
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

describe("a merge field a live table did not declare before", () => {
  test("a new required merge field opens and every existing row reads the empty document", async () => {
    const path = temporaryPath("keep_added_required");
    try {
      const id = await authored(path);
      const upgraded = await opened(path, addedSchema, addedModules, rows);
      const row = upgraded.find((entry) => entry._id === id);
      expect(row?.body).toBe("history!");
      expect(row?.note).toEqual({});
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("declaring the same new field optional opens, keeps every row, and keeps the field collaborative", async () => {
    const path = temporaryPath("keep_added_optional");
    try {
      const id = await authored(path);
      const kept = await opened(path, optionalAddedSchema, optionalAddedModules, rows);
      expect(kept.find((row) => row._id === id)?.body).toBe("history!");

      const documents = optionalAddedSchema.analysis.storeSchema.tables.find(
        (table) => table.name === "documents",
      );
      expect(documents?.mergeFields?.map((field) => field.field)).toContain("note");
    } finally {
      rmSync(path, { force: true });
    }
  });
});

describe("a plain field that becomes a merge field", () => {
  test("migration carries the row's stored plain value through the conversion", async () => {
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

  test("a writer that did not disclose the converted field patches the row without dropping it", async () => {
    const path = temporaryPath("keep_seed_undisclosed_patch");
    try {
      const id = await opened(path, plainSchema, plainModules, (open) =>
        open.mutation(create, { body: "history", title: "one" }),
      );
      const patched = await opened(path, textSchema, textModules, async (open) => {
        await open.mutation(retitle, { id, title: "two" });
        return await rows(open);
      });
      expect(patched.map(({ body, title }) => ({ body, title }))).toEqual([
        { body: "history", title: "two" },
      ]);
      const reopened = await opened(path, textSchema, textModules, async (open) => {
        await open.mutation(splice, { id, index: 7, insert: "!" });
        return await rows(open);
      });
      expect(reopened.map(({ body, title }) => ({ body, title }))).toEqual([
        { body: "history!", title: "two" },
      ]);
    } finally {
      rmSync(path, { force: true });
    }
  });
});

describe("a runtime nobody asked to maintain anything", () => {
  const edits = 64;
  const chunk = "x".repeat(1_024);

  /**
   * Authors one document and `edits` further operations on its merge field, then reopens the store.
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

  test("the authored text is whole after the same load", async () => {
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

  test("a runtime the application never scheduled against schedules nothing", async () => {
    const path = temporaryPath("keep_no_schedule");
    try {
      await load(path);
      expect(await durable(path, (store) => store.schedule().list(undefined, 0xffff_ffff))).toEqual(
        [],
      );
    } finally {
      rmSync(path, { force: true });
    }
  });
});
