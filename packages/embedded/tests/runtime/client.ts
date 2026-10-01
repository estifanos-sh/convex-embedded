import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { emptyRemoteTick } from "../testkit/fake/remote";
import { storeWindow } from "../testkit/window";
import { prebuiltClient, until } from "../testkit/runtime";
import { messages as messageFunctions } from "../testkit/messages";
import { existsSync, rmSync } from "node:fs";
import { join } from "node:path";

import { type DataModelFromSchemaDefinition, makeFunctionReference } from "convex/server";
import { ConvexError, v, type Value } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import { EmbeddedClient } from "../../src/runtime/client";
import { EmbeddedError } from "../../src/lib/error";
import type { ContainerRef } from "../../src/merge/binding";
import type { MergeDocScope } from "../../src/runtime/field";
import { ConvexEmbeddedClient } from "../../src/node/client";
import { Trace, type Span } from "../../src/runtime/trace";
import { REMOTE_REPLICATE_ERROR_DELAY_MS } from "../../src/runtime/replicate";
import { UploadFetch } from "../../src/runtime/upload";
import { UploadToken } from "../../src/runtime/upload-token";
import { handle } from "../../src/runtime/handle";
import type { Runner } from "../../src/runtime/runner";
import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
} from "../../src/contract/wire";
import { defineFunctions } from "../testkit/functions";
import type { RemoteSurface, StoreSchema } from "../../src/storage/types";
import { defineLocal, stampLocal } from "../../src/local/internal";
import { defineEmbeddedSchema, localTable, replicatedTable } from "../../src/schema/define";
import { hashValue } from "../../src/lib/hash";
import {
  docField,
  textField,
  type DocFieldCapability,
  type TextFieldCapability,
} from "../../src/schema/document";
import { e } from "../../src/schema/values";
import { Codec } from "../../src/storage/call";
import { NativeStore } from "../../src/storage/native";
import { nativeClient, nativeModule, openBinding, openNativeStore } from "../testkit/native";
import { scheduler } from "../testkit/context";
import { at, fields, forged, method } from "../testkit/value";
import { withScriptedSocketServer } from "../testkit/socket";
import { Scratch } from "../testkit/scratch";
import { settings } from "../testkit/merge/history";

const schema = defineEmbeddedSchema({
  messages: replicatedTable({
    channel: v.string(),
    body: v.string(),
  }).index("by_channel", ["channel"]),
  preferences: localTable({ compact: v.boolean() }),
});
type DataModel = DataModelFromSchemaDefinition<typeof schema>;
const { query, mutation } = defineFunctions<DataModel>().replicated;

const modules = {
  send: messageFunctions.send,
  edit: mutation({
    args: { id: v.id("messages"), body: v.string() },
    handler: (ctx, args) => ctx.db.patch("messages", args.id, { body: args.body }),
  }),
  list: messageFunctions.list,
  identity: query({
    args: {},
    handler: async (ctx) => (await ctx.auth.getUserIdentity())?.tokenIdentifier ?? null,
  }),
  count: mutation({
    args: { by: v.int64() },
    handler: (_ctx, args) => args.by + 1n,
  }),
  scheduleLater: mutation({
    args: { delayMs: v.number() },
    handler: (ctx, args) =>
      scheduler(ctx).runAfter(args.delayMs, "messages:send", {
        body: "scheduled",
        channel: "teardown",
      }),
  }),
};

const send = makeFunctionReference<"mutation", { channel: string; body: string }, string>(
  "messages:send",
);
const edit = makeFunctionReference<"mutation", { id: string; body: string }, null>("messages:edit");
const hostedAction = makeFunctionReference<"action", Record<string, never>, null>("hosted:act");
const list = makeFunctionReference<"query", { channel: string }, Array<{ body: string }>>(
  "messages:list",
);
const identityRead = makeFunctionReference<"query", Record<string, never>, string | null>(
  "messages:identity",
);
const scheduleLater = makeFunctionReference<"mutation", { delayMs: number }, string>(
  "messages:scheduleLater",
);

const device = defineLocal(schema);
const prefs = {
  readCompact: device.query({
    args: {},
    handler: async (ctx) => (await ctx.db.query("preferences").collect()).map((row) => row.compact),
  }),
  setCompact: device.mutation({
    args: { compact: v.boolean() },
    handler: async (ctx, args) => {
      await ctx.db.insert("preferences", { compact: args.compact });
    },
  }),
  wipe: device.internalMutation({
    args: {},
    handler: async (ctx) => {
      for (const row of await ctx.db.query("preferences").collect()) {
        await ctx.db.delete("preferences", row._id);
      }
    },
  }),
};

const ensureCompact = device.internalMutation({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    if ((await ctx.db.query("preferences").first()) === null) {
      await ctx.db.insert("preferences", { compact: true });
    }
    return null;
  },
});
const setup = device.internalAction({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await ctx.runMutation(ensureCompact, {});
    return null;
  },
});
const replicatedFromSetup = device.internalAction({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await ctx.runMutation(makeFunctionReference<"mutation">("messages:send"), {
      body: "seeded",
      channel: "general",
    });
    return null;
  },
});
const replicatedSetupModule = { readCompact: prefs.readCompact, setup: replicatedFromSetup };

const setupModule = { ensureCompact, readCompact: prefs.readCompact, setup };
stampLocal("local/setup", setupModule, "setup-graph-prior");
stampLocal("local/setup", replicatedSetupModule, "setup-graph-replicated");

const currentSetup = device.internalAction({
  args: {},
  returns: v.null(),
  handler: async () => null,
});
const currentSetupModule = { currentSetup };
stampLocal("local/setup", currentSetupModule, "setup-graph-current");

const writeThenFail = device.internalAction({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await ctx.runMutation(ensureCompact, {});
    throw new Error("setup failed after a durable batch");
  },
});
const failingSetupModule = { ensureCompact, writeThenFail };
stampLocal("local/failing", failingSetupModule, "setup-graph-failing");

const nestedLeaf = device.internalAction({
  args: {},
  returns: v.null(),
  handler: () => null,
});
const nestedSetup = device.internalAction({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await method(ctx, "runAction")(nestedLeaf, {});
    return null;
  },
});
const nestedSetupModule = { nestedLeaf, nestedSetup };
stampLocal("local/nested", nestedSetupModule, "setup-graph-nested");

const narrowedSchema = defineEmbeddedSchema({
  messages: replicatedTable({
    channel: v.string(),
    body: v.number(),
  }).index("by_channel", ["channel"]),
  preferences: localTable({ compact: v.boolean() }),
});
const narrowedDevice = defineLocal(narrowedSchema);
const narrowedSetup = narrowedDevice.internalAction({
  args: {},
  returns: v.null(),
  handler: async () => null,
});
const narrowedSetupModule = { narrowedSetup };
stampLocal("local/narrowed", narrowedSetupModule, "setup-graph-narrowed");

export const writeCurrentPreference = device.internalMutation({
  args: { compact: v.boolean() },
  returns: v.null(),
  handler: async (ctx, args) => {
    if ((await ctx.db.query("preferences").first()) === null) {
      await ctx.db.insert("preferences", { compact: args.compact });
    }
    return null;
  },
});
const droppedPreferencesModule = { writeCurrentPreference };
stampLocal("local/upgrade", droppedPreferencesModule, "dropped-preferences-current");

const mergeSchema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    title: v.string(),
  }).index("by_title", ["title"]),
  preferences: localTable({ compact: v.boolean() }),
});
const upgradedMergeSchema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    title: v.string(),
  }).index("by_title", ["title"]),
  preferences: localTable({ compact: v.boolean() }),
  notices: localTable({ read: v.boolean() }),
});
const twiceUpgradedMergeSchema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    title: v.string(),
  }).index("by_title", ["title"]),
  preferences: localTable({ compact: v.boolean() }),
  notices: localTable({ read: v.boolean() }),
  drafts: localTable({ text: v.string() }),
});
type MergeDataModel = DataModelFromSchemaDefinition<typeof mergeSchema>;
const mergeFunctions = defineFunctions<MergeDataModel>().replicated;
const mergeModules = {
  create: mergeFunctions.mutation({
    args: { body: v.string(), title: v.string() },
    handler: (ctx, args) => ctx.db.insert("documents", args),
  }),
  list: mergeFunctions.query({
    args: {},
    handler: (ctx) => ctx.db.query("documents").collect(),
  }),
  body: mergeFunctions.query({
    merge: { documents: [] },
    args: { id: v.id("documents") },
    handler: (_ctx, { id }) => textField("documents", id, "body"),
  }),
  remove: mergeFunctions.mutation({
    args: { id: v.id("documents") },
    handler: (ctx, { id }) => ctx.db.delete("documents", id),
  }),
};
const removeMergeDocument = makeFunctionReference<"mutation", { id: string }, null>(
  "documents:remove",
);
const mergeBody = makeFunctionReference<"query", { id: string }, TextFieldCapability>(
  "documents:body",
);
const createMergeDocument = makeFunctionReference<
  "mutation",
  { body: string; title: string },
  string
>("documents:create");
const listMergeDocuments = makeFunctionReference<
  "query",
  Record<string, never>,
  Array<{ body: string; title: string }>
>("documents:list");

const pagedSchema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.doc(v.object({ body: v.any().optional() }), { storage: "paged" }),
    title: v.string(),
  }),
});
type PagedDataModel = DataModelFromSchemaDefinition<typeof pagedSchema>;
const pagedFunctions = defineFunctions<PagedDataModel>().replicated;
const pagedModules = {
  create: pagedFunctions.mutation({
    args: { title: v.string() },
    handler: (ctx, args) => ctx.db.insert("documents", { title: args.title }),
  }),
  createPair: pagedFunctions.mutation({
    args: { first: v.string(), second: v.string() },
    handler: async (ctx, args) => {
      await ctx.db.insert("documents", { title: args.first });
      return ctx.db.insert("documents", { title: args.second });
    },
  }),
  list: pagedFunctions.query({
    args: {},
    handler: (ctx) => ctx.db.query("documents").collect(),
  }),
  get: pagedFunctions.query({
    args: { id: v.id("documents") },
    handler: (ctx, { id }) => ctx.db.get("documents", id),
  }),
  body: pagedFunctions.query({
    merge: { documents: [] },
    args: { id: v.id("documents") },
    handler: (_ctx, { id }) => docField("documents", id, "body"),
  }),
  writeBody: pagedFunctions.mutation({
    merge: { documents: [] },
    args: { id: v.id("documents"), text: v.string() },
    handler: async (ctx, { id, text }) => {
      const field = ctx.db.field("documents", id, "body");
      const body = await field.text();
      await field.assign({ key: "body", value: body });
      await field.text.insert({ target: body, at: { type: "start" }, text });
      return { body };
    },
  }),
};
const createPagedDocument = makeFunctionReference<"mutation", { title: string }, string>(
  "documents:create",
);
const createPagedPair = makeFunctionReference<
  "mutation",
  { first: string; second: string },
  string
>("documents:createPair");
const listPagedDocuments = makeFunctionReference<
  "query",
  Record<string, never>,
  Array<{ body: DocFieldCapability<{ body?: Value }>; title: string }>
>("documents:list");
const pagedBody = makeFunctionReference<
  "query",
  { id: string },
  DocFieldCapability<{ body?: Value }>
>("documents:body");
const getPagedDocument = makeFunctionReference<
  "query",
  { id: string },
  { body: DocFieldCapability<{ body?: Value }>; title: string }
>("documents:get");
const pagedWriteBody = makeFunctionReference<
  "mutation",
  { id: string; text: string },
  { body: ContainerRef<MergeDocScope<{ body?: Value }>, "text"> }
>("documents:writeBody");

describe("current embedded client", () => {
  test("a reset of a failed local store shares one deletion and reopens the client", async () => {
    let starts = 0;
    let resets = 0;
    const client = new EmbeddedClient({
      runner: {
        ...prebuiltRunner(false),
        open: async () => {
          starts += 1;
          if (starts === 1) throw new Error("incompatible local store");
        },
        reset: async () => {
          resets += 1;
        },
      },
    });
    await expect(client.open()).rejects.toThrow("incompatible local store");
    try {
      await Promise.all([client.reset(), client.reset()]);
      expect(resets).toBe(1);
      expect(starts).toBe(2);
      expect(client.connection.get().local.status).toBe("ready");
    } finally {
      await client.close();
    }
  });
  test("a reset leaves the store empty and usable, with no pending write", async () => {
    await hegel.testAsync(async (tc) => {
      const bodies = tc.draw(gs.arrays(gs.text({ maxSize: 8 }), { maxSize: 6 }));
      const compacts = tc.draw(gs.arrays(gs.booleans(), { maxSize: 4 }));
      const client = await createClient("reset", { prefs: async () => prefs });
      try {
        for (const body of bodies) await client.mutation(send, { channel: "reset", body });
        for (const compact of compacts) await client.mutation(prefs.setCompact, { compact });
        const pending = await storeWindow(client).rows("_id_mappings", null);
        expect(pending.rows).toHaveLength(bodies.length);

        await Promise.all([client.reset(), client.reset()]);

        expect(client.connection.get().local.status).toBe("ready");
        await expect(client.query(list, { channel: "reset" })).resolves.toEqual([]);
        await expect(client.query(prefs.readCompact, {})).resolves.toEqual([]);
        await expect(storeWindow(client).rows("_id_mappings", null)).resolves.toMatchObject({
          rows: [],
        });
        await client.mutation(send, { channel: "reset", body: "after" });
        const after = await client.query(list, { channel: "reset" });
        expect(after.map((row) => row.body)).toEqual(["after"]);
      } finally {
        await client.close();
      }
    }, settings(8));
  });
  test("a reset whose reopen failed can be reset again", async () => {
    let starts = 0;
    let resets = 0;
    const client = new EmbeddedClient({
      runner: {
        ...prebuiltRunner(false),
        open: async () => {
          starts += 1;
          if (starts < 3) throw new Error(`incompatible local store ${starts}`);
        },
        reset: async () => {
          resets += 1;
        },
      },
    });
    await expect(client.open()).rejects.toThrow("incompatible local store 1");
    try {
      await expect(client.reset()).rejects.toThrow("incompatible local store 2");
      expect(client.connection.get().local).toMatchObject({
        error: { message: "incompatible local store 2" },
        status: "failed",
      });
      await client.reset();
      expect(resets).toBe(2);
      expect(starts).toBe(3);
      expect(client.connection.get().local.status).toBe("ready");
    } finally {
      await client.close();
    }
  });
  test("close rejects with the failure that kept the runtime from closing", async () => {
    const failure = new EmbeddedError("EMBEDDED_STORAGE", "the shutdown checkpoint failed");
    const client = new EmbeddedClient({
      runner: {
        ...prebuiltRunner(false),
        close: () => {
          throw failure;
        },
      },
    });
    await client.open();
    await expect(client.close()).rejects.toBe(failure);
    await expect(client.close()).rejects.toBe(failure);
  });
  test("a devtools read issued before client.open() answers once the runtime is ready", async () => {
    const runner = prebuiltRunner(false);
    const client = new EmbeddedClient({ runner });
    const schema = client[handle].store.schema();
    let settled = false;
    void schema.then(() => (settled = true));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(settled).toBe(false);
    await client.open();
    await expect(schema).resolves.toMatchObject([{ name: "messages" }]);
    await client.close();
    await expect(client[handle].store.rows("messages", null)).rejects.toThrow("closed");
  });
  test("an int64 argument is a bigint: a fraction, an integral float and NaN are refused", async () => {
    const path = Scratch.path(`convex-embedded-int64-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
    });
    const count = makeFunctionReference<"mutation", { by: bigint }, bigint>("messages:count");
    try {
      await client.open();
      expect(await client.mutation(count, { by: 2n })).toBe(3n);
      for (const by of [2.5, 3, Number.NaN])
        await expect(client.mutation(count, { by: forged<bigint>(by) })).rejects.toMatchObject({
          code: "EMBEDDED_INVALID_ARGUMENT",
        });
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("does not acquire the runtime and rejects operations before explicit open", async () => {
    const path = Scratch.path(`convex-embedded-not-open-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
    });
    try {
      expect(client.connection.get()).toMatchObject({
        local: { status: "idle" },
        replication: { status: "disabled" },
      });
      await expect(client.query(list, { channel: "general" })).rejects.toMatchObject({
        code: "EMBEDDED_NOT_OPEN",
      });
      await expect(
        client.mutation(send, { body: "one", channel: "general" }),
      ).rejects.toMatchObject({ code: "EMBEDDED_NOT_OPEN" });
      expect(existsSync(path)).toBe(false);
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("rejects an unstamped setup action before acquiring a native store", async () => {
    const path = Scratch.path(`convex-embedded-unstamped-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
    });
    const unstamped = device.internalAction({
      args: {},
      returns: v.null(),
      handler: () => null,
    });
    try {
      await expect(client.open(unstamped)).rejects.toThrow(
        expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
      );
      expect(existsSync(path)).toBe(false);
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("uses ordinary typed query and mutation methods", async () => {
    const client = await createClient("ordinary");
    try {
      const id = await client.mutation(send, { channel: "general", body: "one" });
      await client.mutation(edit, { id, body: "two" });
      const rows = await client.query(list, { channel: "general" });
      expect(rows.map((row) => row.body)).toEqual(["two"]);
    } finally {
      await client.close();
    }
  });

  test("reacts through watch", async () => {
    const client = await createClient("watch");
    try {
      const watch = client.watch(list, { channel: "general" });
      let observed: string | undefined;
      const update = new Promise<void>((resolve) => {
        const stop = watch.onUpdate(() => {
          if (watch.localQueryResult()?.length === 1) {
            observed = watch.localQueryResult()?.[0]?.body;
            stop();
            resolve();
          }
        });
      });
      await client.mutation(send, { channel: "general", body: "ready" });
      await update;
      expect(observed).toBe("ready");
    } finally {
      await client.close();
    }
  });

  test("reopens the cached accepted identity and clears it offline", async () => {
    const path = Scratch.path(`convex-embedded-auth-${crypto.randomUUID()}.sqlite3`);
    const native = nativeModule();
    const anonymousKey = await hashValue("anonymous");
    const accepted = {
      issuer: "https://issuer.example",
      subject: "cached",
      tokenIdentifier: "issuer|cached",
    };
    const binding = await openBinding(native.Store, path, path, anonymousKey);
    await new NativeStore(binding).setup(schema.runtime);
    await binding.identity().write("accepted-key", JSON.stringify(accepted));
    await binding.close();

    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
    });
    try {
      await client.open();
      await expect(client.query(identityRead, {})).resolves.toBe("issuer|cached");
      client.auth.clear();
      await expect(client.query(identityRead, {})).resolves.toBeNull();
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("opens a text field handle over the store's own field backend", async () => {
    const path = Scratch.path(`convex-embedded-text-field-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema: mergeSchema,
      modules: { documents: mergeModules },
      path,
    });
    try {
      await client.open();
      const id = await client.mutation(createMergeDocument, { body: "abc", title: "one" });
      const field = await client.text({
        args: { id },
        query: mergeBody,
      });
      expect(field.status.get()).toMatchObject({ lifecycle: "ready", error: null });
      const statuses: string[] = [];
      field.status.subscribe({ listener: (status) => statuses.push(status.lifecycle) });
      await field.close();
      expect(statuses).toEqual(["ready", "closed"]);
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("an authorized field names a row the device does not hold, or deleted: every read is targetNotLive", async () => {
    const elsewhere = Scratch.path(`convex-embedded-unheld-source-${crypto.randomUUID()}.sqlite3`);
    const path = Scratch.path(`convex-embedded-unheld-${crypto.randomUUID()}.sqlite3`);
    const source = new ConvexEmbeddedClient({
      schema: mergeSchema,
      modules: { documents: mergeModules },
      path: elsewhere,
    });
    const client = new ConvexEmbeddedClient({
      schema: mergeSchema,
      modules: { documents: mergeModules },
      path,
    });
    const targetNotLive = (error: unknown) =>
      error instanceof ConvexError &&
      error.data.code === "EMBEDDED_INADMISSIBLE" &&
      error.data.refusal === "targetNotLive";
    const page = { paginationOpts: { numItems: 8, cursor: null } };
    try {
      await source.open();
      const unheld = await source.mutation(createMergeDocument, { body: "abc", title: "one" });
      await client.open();
      const foreign = await client.text({
        args: { id: unheld },
        query: mergeBody,
      });
      await expect(foreign.root.list(page)).rejects.toSatisfy(targetNotLive);
      await foreign.close();

      const id = await client.mutation(createMergeDocument, { body: "abc", title: "two" });
      const field = await client.text({
        args: { id },
        query: mergeBody,
      });
      await expect(field.root.list(page)).resolves.toMatchObject({ page: [{ text: "abc" }] });
      await client.mutation(removeMergeDocument, { id });
      await expect(field.root.list(page)).rejects.toSatisfy(targetNotLive);
      await field.close();
    } finally {
      await client.close();
      await source.close();
      rmSync(path, { force: true });
      rmSync(elsewhere, { force: true });
    }
  });

  test("a watched frozen paged row returned directly can cross a worker boundary", async () => {
    const path = Scratch.path(`convex-embedded-paged-proxy-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema: pagedSchema,
      modules: { documents: pagedModules },
      path,
    });
    let stop: (() => void) | undefined;
    try {
      await client.open();
      const id = await client.mutation(createPagedDocument, { title: "paged" });
      const watch = client.watch(getPagedDocument, { id });
      stop = watch.onUpdate(() => undefined);
      await until(() => watch.localQueryResult() !== undefined);
      const row = watch.localQueryResult();
      expect(row?.body).toEqual(docField("documents", id, "body"));
      expect(Object.isFrozen(row)).toBe(true);
      expect(structuredClone(row)).toEqual(row);
      const channel = new MessageChannel();
      try {
        const received = new Promise<unknown>((resolve) => {
          channel.port2.onmessage = (event) => resolve(event.data);
        });
        channel.port1.postMessage(row);
        await expect(received).resolves.toEqual(row);
      } finally {
        channel.port1.close();
        channel.port2.close();
      }
    } finally {
      stop?.();
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("refuses an over-envelope inline row before any write of its mutation lands", async () => {
    const path = Scratch.path(`convex-embedded-inline-envelope-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema: pagedSchema,
      modules: { documents: pagedModules },
      path,
    });
    try {
      await client.open();
      await expect(
        client.mutation(createPagedPair, { first: "kept?", second: "x".repeat(1024 * 1024) }),
      ).rejects.toSatisfy(
        (error) =>
          error instanceof ConvexError &&
          error.data.code === "EMBEDDED_INADMISSIBLE" &&
          error.data.refusal === "limitExceeded",
      );
      await expect(client.query(listPagedDocuments, {})).resolves.toEqual([]);
      await client.mutation(createPagedPair, { first: "a", second: "b" });
      await expect(client.query(listPagedDocuments, {})).resolves.toHaveLength(2);
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("keeps paged field content out of ordinary row reactivity and reopens bounded reads", async () => {
    const path = Scratch.path(`convex-embedded-paged-field-${crypto.randomUUID()}.sqlite3`);
    let client = new ConvexEmbeddedClient({
      schema: pagedSchema,
      modules: { documents: pagedModules },
      path,
    });
    let closeField: (() => Promise<void>) | undefined;
    try {
      await client.open();
      const id = await client.mutation(createPagedDocument, { title: "paged" });
      await expect(client.query(getPagedDocument, { id })).resolves.toMatchObject({
        body: docField("documents", id, "body"),
        title: "paged",
      });
      await expect(client.query(listPagedDocuments, {})).resolves.toEqual([
        {
          _creationTime: expect.any(Number),
          _id: id,
          body: docField("documents", id, "body"),
          title: "paged",
        },
      ]);

      const watch = client.watch(listPagedDocuments, {});
      let rowUpdates = 0;
      const stopRows = watch.onUpdate(() => {
        rowUpdates += 1;
      });
      await until(() => watch.localQueryResult()?.length === 1);
      const beforeContent = rowUpdates;

      const field = await client.doc({
        args: { id },
        query: pagedBody,
      });
      closeField = () => field.close();
      let fieldChanges = 0;
      const stopField = field.change.subscribe({ listener: () => (fieldChanges += 1) });
      const written = await client.mutation(pagedWriteBody, { id, text: "durable text" });
      await field.flush();
      await until(() => fieldChanges > 0);
      await settleHost();
      expect(rowUpdates).toBe(beforeContent);
      const rows = await client.query(listPagedDocuments, {});
      expect(rows).toEqual([
        {
          _creationTime: expect.any(Number),
          _id: id,
          body: docField("documents", id, "body"),
          title: "paged",
        },
      ]);
      expect(JSON.stringify(rows)).not.toContain("durable text");

      const opened = await field.container.get({ ref: { id: written.body.id, kind: "text" } });
      if (!opened || opened.state !== "active") throw new Error("paged text is not active");
      await expect(
        opened.handle.list({ paginationOpts: { numItems: 1, cursor: null } }),
      ).resolves.toMatchObject({ page: [{ text: "durable text" }] });

      stopField();
      stopRows();
      await field.close();
      closeField = undefined;
      await client.close();
      client = new ConvexEmbeddedClient({
        schema: pagedSchema,
        modules: { documents: pagedModules },
        path,
      });
      await client.open();
      const reopenedField = await client.doc({
        args: { id },
        query: pagedBody,
      });
      closeField = () => reopenedField.close();
      const body = await reopenedField.root.get({ key: "body" });
      if (!body?.value || typeof body.value !== "object") {
        throw new Error("reopened paged body is missing");
      }
      const reference = body.value as ContainerRef<MergeDocScope<{ body?: Value }>, "text">;
      const reopened = await reopenedField.container.get({ ref: reference });
      if (!reopened || reopened.state !== "active") throw new Error("reopened text is not active");
      await expect(
        reopened.handle.list({ paginationOpts: { numItems: 1, cursor: null } }),
      ).resolves.toMatchObject({ page: [{ text: "durable text" }] });
    } finally {
      await closeField?.();
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("carries merge field state through a compatible schema upgrade", async () => {
    const path = Scratch.path(`convex-embedded-merge-upgrade-${crypto.randomUUID()}.sqlite3`);
    const first = new ConvexEmbeddedClient({
      schema: mergeSchema,
      modules: { documents: mergeModules },
      path,
    });
    try {
      await first.open();
      await first.mutation(createMergeDocument, { body: "abc", title: "one" });
      await first.close();
      const second = new ConvexEmbeddedClient({
        schema: upgradedMergeSchema,
        modules: { documents: mergeModules },
        path,
      });
      try {
        await expect(second.open()).resolves.toBeUndefined();
        await expect(second.query(listMergeDocuments, {})).resolves.toMatchObject([
          { body: "abc", title: "one" },
        ]);
        await second.close();
        const third = new ConvexEmbeddedClient({
          schema: twiceUpgradedMergeSchema,
          modules: { documents: mergeModules },
          path,
        });
        try {
          await expect(third.open()).resolves.toBeUndefined();
          await expect(third.query(listMergeDocuments, {})).resolves.toMatchObject([
            { body: "abc", title: "one" },
          ]);
        } finally {
          await third.close();
        }
      } finally {
        await second.close();
      }
    } finally {
      await first.close();
      rmSync(path, { force: true });
    }
  });

  test("plain open does not expose a candidate ledger", async () => {
    const path = join(
      Scratch.path(`convex-embedded-plain-compatibility-${crypto.randomUUID()}.sqlite3`),
    );
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      local: {
        prefs: async () => prefs,
        upgrade: async () => droppedPreferencesModule,
      },
      path,
    });
    try {
      await expect(client.open()).resolves.toBeUndefined();
      await expect(client.query(prefs.readCompact, {})).resolves.toEqual([]);
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("blocks cutover when carried local data violates the target validator", async () => {
    const path = Scratch.path(`convex-embedded-invalid-upgrade-${crypto.randomUUID()}.sqlite3`);
    const originalOptions = {
      schema,
      modules: { messages: modules },
      local: { prefs: async () => prefs },
      path,
    };
    const original = new ConvexEmbeddedClient({ ...originalOptions });
    try {
      await original.open();
      await original.mutation(prefs.setCompact, { compact: false });
      await original.close();

      const incompatibleSchema = defineEmbeddedSchema({
        messages: replicatedTable({ channel: v.string(), body: v.string() }).index("by_channel", [
          "channel",
        ]),
        preferences: localTable({ compact: v.string() }),
      });
      const incompatible = new ConvexEmbeddedClient({
        schema: incompatibleSchema,
        modules: { messages: modules },
        path,
      });
      await expect(incompatible.open()).rejects.toThrow("preferences.compact must be a string");
      await incompatible.close();

      const reopened = new ConvexEmbeddedClient({ ...originalOptions });
      await reopened.open();
      await expect(reopened.query(prefs.readCompact, {})).resolves.toEqual([false]);
      await reopened.close();
    } finally {
      await original.close();
      rmSync(path, { force: true });
    }
  });

  test("a setup action cannot write a replicated row", async () => {
    const path = Scratch.path(`convex-embedded-setup-placement-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      local: { setup: async () => replicatedSetupModule },
      path,
    });
    try {
      await expect(client.open(replicatedFromSetup)).rejects.toThrow(
        "Embedded local functions cannot call replicated function",
      );
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("runs a stamped internal local action before first publication and reuses its identity", async () => {
    const path = Scratch.path(`convex-embedded-setup-${crypto.randomUUID()}.sqlite3`);
    const options = {
      schema,
      modules: { messages: modules },
      local: { setup: async () => setupModule },
      path,
    };
    const first = new ConvexEmbeddedClient({ ...options });
    try {
      await Promise.all([first.open(setup), first.open(setup)]);
      await expect(first.open(writeThenFail)).rejects.toMatchObject({
        code: "EMBEDDED_OPEN_MISMATCH",
      });
      await expect(first.query(prefs.readCompact, {})).resolves.toEqual([true]);
      await first.close();

      const second = new ConvexEmbeddedClient({ ...options });
      await expect(second.open(setup)).resolves.toBeUndefined();
      await expect(second.query(prefs.readCompact, {})).resolves.toEqual([true]);
      await second.close();

      const omitted = new ConvexEmbeddedClient({ ...options });
      await expect(omitted.open()).resolves.toBeUndefined();
      await expect(omitted.query(prefs.readCompact, {})).resolves.toEqual([true]);
      await omitted.close();
    } finally {
      await first.close();
      rmSync(path, { force: true });
    }
  });

  test("quarantines a validator-incompatible queued suffix before setup materialization", async () => {
    const path = Scratch.path(`convex-embedded-queue-setup-${crypto.randomUUID()}.sqlite3`);
    const original = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
    });
    try {
      await original.open();
      await original.mutation(send, { body: "old queued shape", channel: "general" });
      await original.close();

      const upgraded = new ConvexEmbeddedClient({
        schema: narrowedSchema,
        modules: { messages: modules },
        local: { narrowed: async () => narrowedSetupModule },
        path,
      });
      await expect(upgraded.open(narrowedSetup)).resolves.toBeUndefined();
      await expect(upgraded.query(list, { channel: "general" })).resolves.toEqual([]);
      await upgraded.close();
    } finally {
      await original.close();
      rmSync(path, { force: true });
    }
  });

  test("rejects a setup reference copied from a different local module graph", async () => {
    const path = Scratch.path(`convex-embedded-stale-setup-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      local: { setup: async () => currentSetupModule },
      path,
    });
    try {
      await expect(client.open(setup)).rejects.toThrow(
        expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
      );
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("rejects nested local actions at runtime even through an untyped setup context", async () => {
    const path = Scratch.path(`convex-embedded-nested-setup-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      local: { nested: async () => nestedSetupModule },
      path,
    });
    try {
      await expect(client.open(nestedSetup)).rejects.toThrow(
        expect.objectContaining({ code: "EMBEDDED_UNSUPPORTED" }),
      );
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("keeps the published generation unchanged and makes a failed setup open terminal", async () => {
    const path = Scratch.path(`convex-embedded-setup-failure-${crypto.randomUUID()}.sqlite3`);
    const baselineOptions = {
      schema,
      modules: { messages: modules },
      local: { prefs: async () => prefs },
      path,
    };
    const baseline = new ConvexEmbeddedClient({ ...baselineOptions });
    try {
      await baseline.open();
      await baseline.mutation(prefs.setCompact, { compact: false });
      await baseline.close();

      const failing = new ConvexEmbeddedClient({
        ...baselineOptions,
        local: { failing: async () => failingSetupModule },
      });
      await expect(failing.open(writeThenFail)).rejects.toThrow(
        "setup failed after a durable batch",
      );
      await expect(failing.open(writeThenFail)).rejects.toThrow(
        "setup failed after a durable batch",
      );
      await failing.close();

      const reopened = new ConvexEmbeddedClient({ ...baselineOptions });
      await reopened.open();
      await expect(reopened.query(prefs.readCompact, {})).resolves.toEqual([false]);
      await reopened.close();
    } finally {
      await baseline.close();
      rmSync(path, { force: true });
    }
  });

  /**
   * The pump's own timer outlives the store it leases against, and its failure path re-arms
   * unconditionally, so the symptom is a lease issued against a closed store rather than a process
   * that will not exit — node unrefs the timer.
   */
  test("issues no scheduler lease after close", async () => {
    const path = Scratch.path(`convex-embedded-pump-stop-${crypto.randomUUID()}.sqlite3`);
    const counts = { lease: 0 };
    const client = nativeClient(
      { schema, modules: { messages: modules }, path },
      leaseCountingNative(counts),
    );
    vi.useFakeTimers();
    try {
      await client.open();
      await client.mutation(scheduleLater, { delayMs: 200 });
      await client.close();
      const atClose = counts.lease;

      await vi.advanceTimersByTimeAsync(2_500);
      expect(counts.lease - atClose).toBe(0);
    } finally {
      vi.useRealTimers();
      await client.close();
      rmSync(path, { force: true });
    }
  });
});

describe("current embedded client device-only functions", () => {
  test("writes and watches a device table through registrations the app imported", async () => {
    const client = await createClient("device-only", {
      "sync/prefs": () => Promise.resolve(prefs),
    });
    try {
      const watch = client.watch(prefs.readCompact, {});
      let observed: boolean[] | undefined;
      const update = new Promise<void>((resolve) => {
        const stop = watch.onUpdate(() => {
          if (watch.localQueryResult()?.length === 1) {
            observed = watch.localQueryResult();
            stop();
            resolve();
          }
        });
      });
      await client.mutation(prefs.setCompact, { compact: true });
      await expect(client.query(prefs.readCompact, {})).resolves.toEqual([true]);
      await update;
      expect(observed).toEqual([true]);
    } finally {
      await client.close();
    }
  });

  test("refuses a registration no configured local module carries", async () => {
    const orphan = device.mutation({
      args: { compact: v.boolean() },
      handler: async (ctx, args) => {
        await ctx.db.insert("preferences", { compact: args.compact });
      },
    });
    const client = await createClient("device-only-orphan", {
      "sync/prefs": () => Promise.resolve(prefs),
    });
    try {
      await expect(client.mutation(orphan, { compact: true })).rejects.toThrow(
        expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
      );
    } finally {
      await client.close();
    }
  });

  test("the upload fetch reaches the client's upload", async () => {
    const uploaded: Array<{ url: string; size: number }> = [];
    const client = prebuiltClient({
      ...prebuiltRunner(true),
      upload: async (url, blob) => {
        uploaded.push({ url, size: blob.size });
        return { storageId: "_storage|1" };
      },
    });
    try {
      const upload = new UploadFetch(client);
      const url = UploadToken.encode("token");
      const response = await upload.fetch(url, { body: new Blob(["hello"]), method: "POST" });
      expect(response.status).toBe(200);
      await expect(response.json()).resolves.toEqual({ storageId: "_storage|1" });
      expect(uploaded).toEqual([{ url, size: 5 }]);
    } finally {
      await client.close();
    }
  });

  test("watches separate copies of the same registration", async () => {
    const client = await createClient("device-only-copies", {
      "sync/prefs": () => Promise.resolve(prefs),
    });
    try {
      await client.mutation(prefs.setCompact, { compact: true });
      const copy = { ...prefs.readCompact };
      const watch = client.watch(prefs.readCompact, {});
      let stop: (() => void) | undefined;
      await new Promise<void>((resolve) => {
        stop = watch.onUpdate(resolve);
      });
      let stopCopy: (() => void) | undefined;
      try {
        const shared = client.watch(copy, {});
        await new Promise<void>((resolve) => {
          stopCopy = shared.onUpdate(resolve);
        });
        expect(shared.localQueryResult()).toEqual([true]);
      } finally {
        stop?.();
        stopCopy?.();
      }
    } finally {
      await client.close();
    }
  });

  test("imports device modules while the store sets up", async () => {
    const path = Scratch.path(`convex-embedded-device-setup-${crypto.randomUUID()}.sqlite3`);
    const store = await openNativeStore(nativeModule().Store, path, {
      defaultIdentityKey: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      selectorKey: path,
    });
    let setupStarted!: () => void;
    const setupRunning = new Promise<void>((resolve) => {
      setupStarted = resolve;
    });
    const prepare = store.migration.prepare.bind(store.migration);
    store.migration.prepare = async (storeSchema: StoreSchema) => {
      setupStarted();
      return await prepare(storeSchema);
    };
    const client = new EmbeddedClient({
      localModules: {
        "local/sync/prefs": async () => {
          await setupRunning;
          return prefs;
        },
      },
      store: {
        delete: async () => undefined,
        modules: { messages: modules },
        open: async () => store,
        schema: schema.runtime,
      },
    });
    try {
      await client.open();
      await expect(client.query(prefs.readCompact, {})).resolves.toEqual([]);
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });
});

describe("current embedded client local-first remote start", () => {
  test("resolves local queries before the background remote start completes", async () => {
    const control = pendingRemote();
    const { client, path } = await createRemoteClient("local-first", control.remote);
    try {
      await expect(client.query(list, { channel: "general" })).resolves.toEqual([]);
      expect(control.startCalls()).toBe(1);
      expect(client.connection.get()).toMatchObject({
        local: { status: "ready" },
        replication: { status: "starting" },
      });
    } finally {
      control.resolveStart();
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("surfaces a failing remote start as a remote error without rejecting local queries", async () => {
    const control = pendingRemote();
    const { client, path } = await createRemoteClient("remote-error", control.remote);
    try {
      await expect(client.query(list, { channel: "general" })).resolves.toEqual([]);
      control.rejectStart(new Error("handshake refused"));
      await until(() => client.connection.get().replication.status === "error");
      const state = client.connection.get();
      expect(state.replication.status).toBe("error");
      if (state.replication.status === "error") {
        expect(state.replication.error.message).toContain("handshake refused");
      }
      await expect(client.query(list, { channel: "general" })).resolves.toEqual([]);
      expect(client.connection.get().local.status).toBe("ready");
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("closing during an in-flight remote start settles without awaiting the start", async () => {
    const control = abortableRemote();
    const { client, path } = await createRemoteClient("close-bounded", control.remote);
    try {
      await expect(client.query(list, { channel: "general" })).resolves.toEqual([]);
      expect(control.startCalls()).toBe(1);
      const closing = client.close();
      const outcome = await Promise.race([
        closing.then(() => "closed" as const),
        new Promise<"hung">((resolve) => setTimeout(() => resolve("hung"), 2_000)),
      ]);
      expect(outcome).toBe("closed");
      await closing;
      expect(client.connection.get().local.status).toBe("closed");
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("an armed replication retry timer neither holds the host process open nor outlives close", async () => {
    const timers = spyHostTimers();
    const control = failingRemote();
    let path: string | undefined;
    try {
      const created = await createRemoteClient("retry-timer-unref", control.remote);
      path = created.path;
      await until(() => created.client.connection.get().replication.status === "error");
      await until(() =>
        timers.live().some((timer) => timer.delayMs === REMOTE_REPLICATE_ERROR_DELAY_MS),
      );
      expect(
        timers.live().filter((timer) => timer.delayMs === REMOTE_REPLICATE_ERROR_DELAY_MS),
      ).toEqual([{ delayMs: REMOTE_REPLICATE_ERROR_DELAY_MS, holdsProcess: false }]);
      expect(control.startCalls()).toBe(1);
      await created.client.close();
      expect(timers.live()).toEqual([]);
    } finally {
      timers.restore();
      if (path !== undefined) rmSync(path, { force: true });
    }
  });

  test("does not resolve close while a remote start is still in flight", async () => {
    const control = notifyingRemote();
    const events: Span[] = [];
    let unsubscribe: (() => void) | undefined;
    const { client, path } = await createRemoteClient(
      "close-awaits-start",
      control.remote,
      (created) => {
        unsubscribe = created.trace.subscribe((span) => events.push(span));
      },
    );
    try {
      await until(() => control.startCalls() === 1);
      let closedAtEvents: number | undefined;
      const closing = client.close();
      void closing.then(() => {
        closedAtEvents = events.length;
      });
      await settleHost();
      expect(control.startSettled()).toBe(false);
      expect(closedAtEvents).toBeUndefined();

      const beforeRelease = events.length;
      control.resolveStart();
      await closing;
      expect(control.startSettled()).toBe(true);
      expect(closedAtEvents).toBeGreaterThan(beforeRelease);
      await settleHost();
      expect(events.length).toBe(closedAtEvents);
    } finally {
      unsubscribe?.();
      rmSync(path, { force: true });
    }
  });

  test("closing after the remote start already rejected does not throw", async () => {
    const control = pendingRemote();
    const { client, path } = await createRemoteClient("reject-then-close", control.remote);
    try {
      await expect(client.query(list, { channel: "general" })).resolves.toEqual([]);
      control.rejectStart(new Error("handshake refused"));
      await until(() => client.connection.get().replication.status === "error");
      await expect(client.close()).resolves.toBeUndefined();
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("stops the replication loop on a deployment mismatch instead of retrying it", async () => {
    const control = mismatchedRemote("pull");
    const events: Span[] = [];
    let unsubscribe: (() => void) | undefined;
    const { client, path } = await createRemoteClient(
      "mismatch-pull",
      control.remote,
      (created) => {
        unsubscribe = created.trace.subscribe((span) => events.push(span));
      },
    );
    try {
      await client.mutation(send, { channel: "general", body: "wake the loop" });
      await until(() => control.pullCalls() >= 1);
      await until(() => client.connection.get().replication.status === "error");
      const ticks = events.filter((span) => span.name === "remote.tick" && span.end !== undefined);
      expect(ticks.filter((span) => span.error !== undefined)).not.toEqual([]);
      expect(ticks.filter((span) => span.attributes.next_run_at !== undefined)).toEqual([]);
    } finally {
      unsubscribe?.();
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("reopens the same native store after an indeterminate page commit and resumes", async () => {
    const indeterminate = "[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed";
    let pulls = 0;
    const remote = fakeRemote({
      pull: async () => {
        pulls += 1;
        if (pulls === 1) throw new Error(indeterminate);
        return emptyRemoteTick();
      },
    });
    const reopening = reopenableClient("indeterminate-resume", remote);
    const frames: string[] = [];
    const { client, path } = reopening;
    const stop = client.connection.subscribe((state) => {
      const { replication } = state;
      frames.push(
        replication.status === "error" ? `error:${replication.error.code}` : replication.status,
      );
    });
    try {
      await client.open();
      await client.mutation(send, { channel: "general", body: "before" });
      const seen: Array<Array<{ body: string }>> = [];
      const watch = client.watch(list, { channel: "general" });
      const release = watch.onUpdate(() => {
        const value = watch.localQueryResult();
        if (Array.isArray(value)) seen.push(value);
      });
      await until(() => reopening.opens() === 2);
      await until(() => client.connection.get().replication.status === "online");
      expect(reopening.closes()).toBe(1);
      expect(frames).toContain("error:EMBEDDED_COMMIT_INDETERMINATE");
      expect(frames.indexOf("error:EMBEDDED_COMMIT_INDETERMINATE")).toBeLessThan(
        frames.lastIndexOf("online"),
      );
      await expect(client.query(list, { channel: "general" })).resolves.toMatchObject([
        { body: "before" },
      ]);
      await client.mutation(send, { channel: "general", body: "after" });
      await until(() =>
        seen.some((value) => value.map(({ body }) => body).join(",") === "before,after"),
      );
      release();
    } finally {
      stop();
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("recovers from repeated indeterminate page commits by reopening each time", async () => {
    const indeterminate = "[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed";
    let pulls = 0;
    const remote = fakeRemote({
      pull: async () => {
        pulls += 1;
        if (pulls <= 2) throw new Error(indeterminate);
        return emptyRemoteTick();
      },
    });
    const reopening = reopenableClient("indeterminate-repeat", remote);
    const { client, path } = reopening;
    try {
      await client.open();
      await client.mutation(send, { channel: "general", body: "kept" });
      await until(() => reopening.opens() === 3);
      await until(() => client.connection.get().replication.status === "online");
      expect(reopening.closes()).toBe(2);
      await expect(client.query(list, { channel: "general" })).resolves.toMatchObject([
        { body: "kept" },
      ]);
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("a failed reopen blocks replication with its error and keeps the store's data", async () => {
    const indeterminate = "[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed";
    const remote = fakeRemote({
      pull: async () => {
        throw new Error(indeterminate);
      },
    });
    const reopening = reopenableClient("indeterminate-open-fails", remote, 2);
    const { client, path } = reopening;
    try {
      await client.open();
      await client.mutation(send, { channel: "general", body: "survives" });
      await until(() => client.connection.get().replication.status === "blocked");
      expect(client.connection.get().replication).toMatchObject({
        status: "blocked",
        error: { message: expect.stringContaining("reopen refused") },
      });
      await client.close();
      const store = await openNativeStore(nativeModule().Store, path, {
        defaultIdentityKey: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        selectorKey: path,
      });
      fields(store).remote = fakeRemote({});
      const reopened = new EmbeddedClient({
        hosted: { url: "http://remote.invalid" },
        store: {
          delete: async () => undefined,
          modules: { messages: modules },
          open: async () => store,
          schema: schema.runtime,
        },
      });
      try {
        await reopened.open();
        await expect(reopened.query(list, { channel: "general" })).resolves.toMatchObject([
          { body: "survives" },
        ]);
      } finally {
        await reopened.close();
      }
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("a store that fails to close is never reopened beside itself and takes no further writes", async () => {
    const indeterminate = "[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed";
    const remote = fakeRemote({
      pull: async () => {
        throw new Error(indeterminate);
      },
    });
    const reopening = reopenableClient("indeterminate-close-fails", remote, undefined, 1);
    const { client, path } = reopening;
    try {
      await client.open();
      await client.mutation(send, { channel: "general", body: "before" });
      await until(() => client.connection.get().replication.status === "blocked");
      expect(client.connection.get().replication).toMatchObject({
        status: "blocked",
        error: { message: expect.stringContaining("close refused") },
      });
      expect(reopening.opens()).toBe(1);
      const late = await Promise.race([
        client.mutation(send, { channel: "general", body: "after" }).then(
          () => "applied" as const,
          () => "refused" as const,
        ),
        new Promise<"hung">((resolve) => setTimeout(() => resolve("hung"), 2_000)),
      ]);
      expect(late).toBe("refused");
      await expect(client.close()).resolves.toBeUndefined();

      const store = await openNativeStore(nativeModule().Store, path, {
        defaultIdentityKey: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        selectorKey: path,
      });
      fields(store).remote = fakeRemote({});
      const reopened = new EmbeddedClient({
        hosted: { url: "http://remote.invalid" },
        store: {
          delete: async () => undefined,
          modules: { messages: modules },
          open: async () => store,
          schema: schema.runtime,
        },
      });
      try {
        await reopened.open();
        await expect(reopened.query(list, { channel: "general" })).resolves.toMatchObject([
          { body: "before" },
        ]);
      } finally {
        await reopened.close();
      }
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("writes issued while the store reopens land exactly once in the reopened store", async () => {
    const indeterminate = "[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed";
    let pulls = 0;
    const remote = fakeRemote({
      pull: async () => {
        pulls += 1;
        if (pulls === 1) throw new Error(indeterminate);
        return emptyRemoteTick();
      },
    });
    const reopening = reopenableClient("indeterminate-concurrent-writes", remote);
    const { client, path } = reopening;
    try {
      await client.open();
      await client.mutation(send, { channel: "general", body: "w-0" });
      const writes: Promise<unknown>[] = [];
      for (let index = 1; index <= 20; index += 1) {
        writes.push(client.mutation(send, { channel: "general", body: `w-${index}` }));
        if (index % 5 === 0) await settleHost();
      }
      const outcomes = await Promise.allSettled(writes);
      await until(() => reopening.opens() === 2);
      await until(() => client.connection.get().replication.status === "online");
      const applied = outcomes.filter((outcome) => outcome.status === "fulfilled").length;
      const rows = (await client.query(list, { channel: "general" })) as Array<{ body: string }>;
      const bodies = rows.map(({ body }) => body);
      expect(new Set(bodies).size).toBe(bodies.length);
      expect(bodies).toContain("w-0");
      expect(bodies.length).toBe(applied + 1);
      for (const [index, outcome] of outcomes.entries()) {
        expect(bodies.includes(`w-${index + 1}`)).toBe(outcome.status === "fulfilled");
      }
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("reopens the same native store after an indeterminate page commit without losing local work", async () => {
    let pulls = 0;
    const remote = fakeRemote({
      pull: async () => {
        pulls += 1;
        throw new Error("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed");
      },
    });
    const { client, path } = await createRemoteClient("indeterminate-reopen", remote);
    try {
      await client.mutation(send, { channel: "general", body: "written before uncertain commit" });
      await until(() => client.connection.get().replication.status === "error");
      expect(pulls).toBe(1);
      await client.close();

      const reopenedStore = await openNativeStore(nativeModule().Store, path, {
        defaultIdentityKey: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        selectorKey: path,
      });
      fields(reopenedStore).remote = fakeRemote({});
      const reopened = new EmbeddedClient({
        hosted: { url: "http://remote.invalid" },
        store: {
          delete: async () => undefined,
          modules: { messages: modules },
          open: async () => reopenedStore,
          schema: schema.runtime,
        },
      });
      try {
        await reopened.open();
        await expect(reopened.query(list, { channel: "general" })).resolves.toMatchObject([
          { body: "written before uncertain commit" },
        ]);
      } finally {
        await reopened.close();
      }
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test(
    "stops restarting a remote the deployment refuses on wire contract",
    { timeout: 20_000 },
    async () => {
      const control = mismatchedRemote("start");
      const { client, path } = await createRemoteClient("mismatch-start", control.remote);
      try {
        await until(() => client.connection.get().replication.status === "error");
        expect(control.startCalls()).toBe(1);
        await new Promise((resolve) =>
          setTimeout(resolve, REMOTE_REPLICATE_ERROR_DELAY_MS + 2_000),
        );
        expect(control.startCalls()).toBe(1);
        expect(client.connection.get().replication.status).toBe("error");
      } finally {
        await client.close();
        rmSync(path, { force: true });
      }
    },
  );

  test(
    "recovers replication after an initial start failure once connectivity returns",
    { timeout: 20_000 },
    async () => {
      const control = recoverableRemote(new Error("offline at launch"));
      const { client, path } = await createRemoteClient("recover", control.remote);
      try {
        await expect(client.query(list, { channel: "general" })).resolves.toEqual([]);
        await until(() => client.connection.get().replication.status === "error");
        expect(control.startCalls()).toBe(1);
        await until(() => control.startCalls() >= 2);
        await until(() => control.pullCalls() >= 1);
        await until(() => client.connection.get().replication.status !== "error");
      } finally {
        await client.close();
        rmSync(path, { force: true });
      }
    },
  );
});

describe("current embedded client hosted transport", () => {
  test("does not install an unload prompt on the page that embeds it", async () => {
    await withScriptedSocketServer(async (server) => {
      const registered: string[] = [];
      vi.stubGlobal("window", {
        addEventListener: (type: string) => registered.push(type),
        removeEventListener: () => undefined,
      });
      const runner: Runner = {
        ...prebuiltRunner(true),
        route: async () => ({ execution: "hosted", args: {} }),
      };
      const client = new EmbeddedClient({
        hosted: { url: server.url.replace("ws://", "http://") },
        runner,
      });
      let stop: (() => void) | undefined;
      try {
        await client.open();
        stop = client.watch(list, { channel: "general" }).onUpdate(() => undefined);
        await server.connection(0);
        expect(registered).toContain("online");
        expect(registered).not.toContain("beforeunload");
      } finally {
        stop?.();
        await client.close();
        vi.unstubAllGlobals();
      }
    });
  });
});

describe("a hosted call with no definitive answer", () => {
  test("a hosted write is EMBEDDED_HOSTED_INDETERMINATE and a hosted read EMBEDDED_OFFLINE", async () => {
    await hegel.testAsync(async (tc) => {
      const calls = tc.draw(
        gs.arrays(gs.sampledFrom(["mutation", "action", "query"] as const), {
          minSize: 1,
          maxSize: 4,
        }),
      );
      await withScriptedSocketServer(async (server) => {
        const runner: Runner = {
          ...prebuiltRunner(true),
          route: async () => ({ execution: "hosted", args: {} }),
        };
        const client = new EmbeddedClient({
          hosted: { url: server.url.replace("ws://", "http://") },
          runner,
        });
        await client.open();
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
        try {
          const settled = calls.map((call) =>
            (call === "mutation"
              ? client.mutation(send, { channel: "c", body: "b" })
              : call === "action"
                ? client.action(hostedAction, {})
                : client.query(list, { channel: "c" })
            ).then(
              () => undefined,
              (error: unknown) => error,
            ),
          );
          const connection = await server.connection(0);
          // The deployment took every call and answers none: a write may or may not have landed.
          const names = { mutation: "messages:send", action: "hosted:act", query: "messages:list" };
          await until(() =>
            calls.every((call) => connection.received.some((frame) => frame.includes(names[call]))),
          );
          await vi.advanceTimersByTimeAsync(30_000);
          const errors = await Promise.all(settled);
          expect(errors).toEqual(
            calls.map((call) =>
              expect.objectContaining({
                code: call === "query" ? "EMBEDDED_OFFLINE" : "EMBEDDED_HOSTED_INDETERMINATE",
              }),
            ),
          );
        } finally {
          vi.useRealTimers();
          await client.close();
        }
      });
    }, settings(5));
  });
});

function prebuiltRunner(localConfigured: boolean): Runner {
  return {
    identity: { read: async () => undefined, write: async () => undefined },
    local: { configured: localConfigured },
    route: async () => ({ execution: "local", placement: "local" }),
    query: async () => undefined,
    mutation: async () => undefined,
    trace: new Trace("test"),
    changes: { subscribe: () => () => undefined },
    upload: async () => ({ storageId: "unused" }),
    schema: {
      read: async () => [{ name: "messages", placement: "replicated", columns: [], indexes: [] }],
    },
    rows: {
      read: async () => ({ cursor: null, rows: [] }),
      write: async () => undefined,
      delete: async () => undefined,
      clear: async () => undefined,
    },
    invalidate: () => undefined,
    rerun: () => undefined,
    watch: () => () => undefined,
  };
}

/**
 * The packaged artifact with one method of the real binding counted.
 *
 * @remarks
 * The real addon, the real store, its one call counted for one operation — a scheduler
 * lease is only observable where it is issued, and a substitute binding would answer for a store
 * that was never closed (the rule).
 */
function leaseCountingNative(counts: { lease: number }): unknown {
  const native = nativeModule();
  return {
    bindingContractId: () => native.bindingContractId(),
    contractId: () => native.contractId(),
    Store: {
      open: async (path: string, selectorKey?: string, defaultIdentityKey?: string) => {
        const addon = await native.Store.open(path, selectorKey, defaultIdentityKey);
        const lease = Codec.call("schedule.leaseWrite", [0])[0];
        const call = addon.call.bind(addon);
        return Object.assign(addon, {
          call: (request: Uint8Array) => {
            if (request[0] === lease) counts.lease += 1;
            return call(request);
          },
        });
      },
    },
  };
}

async function createClient(name: string, local?: Record<string, () => Promise<unknown>>) {
  const path = Scratch.path(`convex-embedded-${name}-${crypto.randomUUID()}.sqlite3`);
  const options = { schema, local, modules: { messages: modules }, path };
  const client = new ConvexEmbeddedClient(options);
  const close = client.close.bind(client);
  client.close = async () => {
    await close();
    rmSync(path, { force: true });
  };
  await client.open();
  return client;
}

/**
 * A client whose store factory opens a fresh native store on one path each call, the way the
 * Node and Expo composition roots do. `refuseAt` makes that numbered open throw.
 */
function reopenableClient(
  name: string,
  remote: RemoteSurface,
  refuseAt?: number,
  failCloseAt?: number,
): { client: EmbeddedClient; path: string; opens: () => number; closes: () => number } {
  const path = Scratch.path(`convex-embedded-remote-${name}-${crypto.randomUUID()}.sqlite3`);
  let opens = 0;
  let closes = 0;
  const client = new EmbeddedClient({
    hosted: { url: "http://remote.invalid" },
    store: {
      delete: async () => undefined,
      modules: { messages: modules },
      schema: schema.runtime,
      open: async () => {
        opens += 1;
        if (opens === refuseAt) throw new Error("reopen refused by the host");
        const store = await openNativeStore(nativeModule().Store, path, {
          defaultIdentityKey: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
          selectorKey: path,
        });
        fields(store).remote = remote;
        const close = store.close.bind(store);
        store.close = async () => {
          closes += 1;
          if (closes === failCloseAt) throw new Error("store close refused by the host");
          await close();
        };
        return store;
      },
    },
  });
  return { client, path, opens: () => opens, closes: () => closes };
}

async function createRemoteClient(
  name: string,
  remote: RemoteSurface,
  observe?: (client: EmbeddedClient) => void,
): Promise<{ client: EmbeddedClient; path: string }> {
  const path = Scratch.path(`convex-embedded-remote-${name}-${crypto.randomUUID()}.sqlite3`);
  const store = await openNativeStore(nativeModule().Store, path, {
    defaultIdentityKey: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
    selectorKey: path,
  });
  fields(store).remote = remote;
  const client = new EmbeddedClient({
    hosted: { url: "http://remote.invalid" },
    store: {
      delete: async () => undefined,
      modules: { messages: modules },
      open: async () => store,
      schema: schema.runtime,
    },
  });
  observe?.(client);
  await client.open();
  return { client, path };
}

function fakeRemote(overrides: Partial<RemoteSurface>): RemoteSurface {
  return {
    start: async () => undefined,
    close: async () => undefined,
    pull: async () => emptyRemoteTick(),
    scope: { write: async () => undefined },
    identity: async () => ({ identity: null, contractId: CURRENT_WIRE_CONTRACT_ID }),
    ...overrides,
  };
}

function pendingRemote(): {
  remote: RemoteSurface;
  resolveStart: () => void;
  rejectStart: (error: unknown) => void;
  startCalls: () => number;
} {
  let resolveGate!: () => void;
  let rejectGate!: (error: unknown) => void;
  const gate = new Promise<void>((resolve, reject) => {
    resolveGate = resolve;
    rejectGate = reject;
  });
  let calls = 0;
  const remote = fakeRemote({
    start: async () => {
      calls += 1;
      await gate;
    },
  });
  return {
    remote,
    resolveStart: () => resolveGate(),
    rejectStart: (error) => rejectGate(error),
    startCalls: () => calls,
  };
}

function abortableRemote(): { remote: RemoteSurface; startCalls: () => number } {
  let calls = 0;
  let abort!: (error: unknown) => void;
  const gate = new Promise<void>((_, reject) => {
    abort = reject;
  });
  gate.catch(() => undefined);
  const remote = fakeRemote({
    start: async () => {
      calls += 1;
      await gate;
    },
    close: async () => {
      abort(new Error("remote transport closed"));
    },
  });
  return { remote, startCalls: () => calls };
}

/**
 * The retry timer the replication start arms is a host timer, so nothing but the host can report
 * whether it outlived the client. Wrapping the two globals is the only observation that survives a
 * `close()` that was supposed to have cleared it (the rule).
 */
function spyHostTimers(): {
  live: () => Array<{ delayMs: number; holdsProcess: boolean }>;
  restore: () => void;
} {
  const realSetTimeout = globalThis.setTimeout;
  const realClearTimeout = globalThis.clearTimeout;
  const armed = new Map<unknown, number>();
  globalThis.setTimeout = ((
    handler: (...args: unknown[]) => void,
    delayMs?: number,
    ...args: unknown[]
  ) => {
    const handle: unknown = realSetTimeout(
      (...called: unknown[]) => {
        armed.delete(handle);
        handler(...called);
      },
      delayMs,
      ...args,
    );
    armed.set(handle, delayMs ?? 0);
    return handle;
  }) as typeof globalThis.setTimeout;
  globalThis.clearTimeout = ((handle: unknown) => {
    armed.delete(handle);
    realClearTimeout(handle as Parameters<typeof globalThis.clearTimeout>[0]);
  }) as typeof globalThis.clearTimeout;
  return {
    live: () =>
      [...armed].map(([handle, delayMs]) => ({
        delayMs,
        holdsProcess: at(handle, "hasRef") === undefined || method(handle, "hasRef")() !== false,
      })),
    restore: () => {
      globalThis.setTimeout = realSetTimeout;
      globalThis.clearTimeout = realClearTimeout;
    },
  };
}

/** A remote whose start never succeeds, so the client stays in its replication retry backoff. */
function failingRemote(): { remote: RemoteSurface; startCalls: () => number } {
  let calls = 0;
  const remote = fakeRemote({
    start: async () => {
      calls += 1;
      throw new Error("replication start refused");
    },
  });
  return { remote, startCalls: () => calls };
}

/** A remote whose start parks until released and then reports one tick through `notify`. */
function notifyingRemote(): {
  remote: RemoteSurface;
  resolveStart: () => void;
  startCalls: () => number;
  startSettled: () => boolean;
} {
  let resolveGate!: () => void;
  const gate = new Promise<void>((resolve) => {
    resolveGate = resolve;
  });
  let calls = 0;
  let settled = false;
  const remote = fakeRemote({
    start: async (options) => {
      calls += 1;
      await gate;
      options.notify?.(emptyRemoteTick());
      settled = true;
    },
  });
  return {
    remote,
    resolveStart: () => resolveGate(),
    startCalls: () => calls,
    startSettled: () => settled,
  };
}

/** Drains the host's microtask and macrotask queues so a promise that can settle already has. */
async function settleHost(): Promise<void> {
  for (let turn = 0; turn < 5; turn += 1) {
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}

function mismatchedRemote(refuse: "start" | "pull"): {
  remote: RemoteSurface;
  startCalls: () => number;
  pullCalls: () => number;
} {
  const mismatch = () =>
    new Error(
      "remote deployment mismatch: embedded:pull failed: Embedded protocol 5 is not supported.",
    );
  let starts = 0;
  let pulls = 0;
  const remote = fakeRemote({
    start: async () => {
      starts += 1;
      if (refuse === "start") throw mismatch();
    },
    pull: async () => {
      pulls += 1;
      throw mismatch();
    },
  });
  return { remote, startCalls: () => starts, pullCalls: () => pulls };
}

function recoverableRemote(firstError: unknown): {
  remote: RemoteSurface;
  startCalls: () => number;
  pullCalls: () => number;
} {
  let starts = 0;
  let pulls = 0;
  let pending: unknown = firstError;
  const remote = fakeRemote({
    start: async () => {
      starts += 1;
      if (pending !== undefined) {
        const error = pending;
        pending = undefined;
        throw error;
      }
    },
    pull: async () => {
      pulls += 1;
      return emptyRemoteTick();
    },
  });
  return { remote, startCalls: () => starts, pullCalls: () => pulls };
}
