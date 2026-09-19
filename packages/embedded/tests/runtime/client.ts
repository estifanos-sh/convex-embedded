import { emptyRemoteTick, prebuiltClient } from "../testkit/runtime";
import { messages as messageFunctions } from "../testkit/messages";
import { existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { type DataModelFromSchemaDefinition, makeFunctionReference } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import { EmbeddedClient } from "../../src/runtime/client";
import { readDevtoolsBridge } from "../../src/runtime/bridge";
import { createEmbeddedDevtoolsSource } from "../../src/devtools/core/source";
import { ConvexEmbeddedClient } from "../../src/node/client";
import type { LedgerReader } from "../../src/runtime/ledger";
import type { DiagnosticEvent } from "../../src/runtime/events";
import { REMOTE_REPLICATE_ERROR_DELAY_MS } from "../../src/runtime/replicate";
import { createConvexEmbeddedUploadFetch, createUploadUrl } from "../../src/runtime/upload";
import type { Runner } from "../../src/runtime/runner";
import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
} from "../../src/contract/wire";
import { defineFunctions } from "../testkit/functions";
import type { StoreBinding } from "../../src/storage/binding";
import type { RemoteSurface } from "../../src/storage/types";
import { defineLocal, stampLocal } from "../../src/local/internal";
import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
  runtimeStoreSchema,
} from "../../src/schema/define";
import { hashValue } from "../../src/lib/hash";
import { e } from "../../src/schema/values";
import { getTimerTime } from "../../src/lib/time";
import { nativeModule, openNativeStore } from "../testkit/native";
import { withScriptedSocketServer } from "../testkit/socket";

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
  scheduleLater: mutation({
    args: { delayMs: v.number() },
    handler: (ctx, args) =>
      (
        ctx.scheduler as { runAfter(ms: number, ref: string, args: unknown): Promise<string> }
      ).runAfter(args.delayMs, "messages:send", { body: "scheduled", channel: "teardown" }),
  }),
};

const send = makeFunctionReference<"mutation", { channel: string; body: string }, string>(
  "messages:send",
);
const edit = makeFunctionReference<"mutation", { id: string; body: string }, null>("messages:edit");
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
    await ctx.runMutation(
      makeFunctionReference("messages:send") as never,
      {
        body: "seeded",
        channel: "general",
      } as never,
    );
    return null;
  },
});
const replicatedSetupModule = { readCompact: prefs.readCompact, setup: replicatedFromSetup };

const setupModule = { ensureCompact, readCompact: prefs.readCompact, setup };
stampLocal("local/setup", "setup-graph-prior", setupModule);
stampLocal("local/setup", "setup-graph-replicated", replicatedSetupModule);

const currentSetup = device.internalAction({
  args: {},
  returns: v.null(),
  handler: async () => null,
});
const currentSetupModule = { currentSetup };
stampLocal("local/setup", "setup-graph-current", currentSetupModule);

const writeThenFail = device.internalAction({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await ctx.runMutation(ensureCompact, {});
    throw new Error("setup failed after a durable batch");
  },
});
const failingSetupModule = { ensureCompact, writeThenFail };
stampLocal("local/failing", "setup-graph-failing", failingSetupModule);

const nestedLeaf = device.internalAction({
  args: {},
  returns: v.null(),
  handler: () => null,
});
const nestedSetup = device.internalAction({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    await (
      ctx as unknown as {
        runAction(action: typeof nestedLeaf, args: Record<string, never>): Promise<unknown>;
      }
    ).runAction(nestedLeaf, {});
    return null;
  },
});
const nestedSetupModule = { nestedLeaf, nestedSetup };
stampLocal("local/nested", "setup-graph-nested", nestedSetupModule);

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
stampLocal("local/narrowed", "setup-graph-narrowed", narrowedSetupModule);

const legacyPreferencesSchema = defineEmbeddedSchema({
  legacy_preferences: localTable({ compact: v.boolean() }),
});
const legacyPreferences = defineLocal(legacyPreferencesSchema);
const writeLegacyPreference = legacyPreferences.mutation({
  args: { compact: v.boolean() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await ctx.db.insert("legacy_preferences", { compact: args.compact });
    return null;
  },
});
const legacyPreferencesModule = { writeLegacyPreference };
stampLocal("local/legacy", "legacy-preferences-prior", legacyPreferencesModule);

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
let completedSetupLedger: LedgerReader | undefined;
export const migrateDroppedPreferences = device.internalAction({
  args: {},
  returns: v.null(),
  handler: async (ctx) => {
    completedSetupLedger = ctx.ledger;
    let cursor: string | null = null;
    do {
      const page: { cursor: string | null; docs: readonly { _id: string; compact: boolean }[] } =
        await ctx.ledger.read({
          cursor,
          table: "legacy_preferences",
          validator: v.object({ compact: v.boolean() }),
        });
      for (const preference of page.docs) {
        await ctx.runMutation(writeCurrentPreference, { compact: preference.compact });
        await ctx.ledger.delete({ id: preference._id, table: "legacy_preferences" });
      }
      cursor = page.cursor;
    } while (cursor !== null);
    return null;
  },
});
const droppedPreferencesModule = {
  migrateDroppedPreferences,
  writeCurrentPreference,
};
stampLocal("local/upgrade", "dropped-preferences-current", droppedPreferencesModule);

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
};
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

describe("current embedded client", () => {
  test("devtools resets only a failed local store before reopening the client", async () => {
    let starts = 0;
    let resets = 0;
    const client = new EmbeddedClient({
      resetLocalStore: async () => {
        resets += 1;
      },
      start: async () => {
        starts += 1;
        if (starts === 1) throw new Error("incompatible local store");
        return { runner: prebuiltRunner(false) };
      },
    });
    await expect(client.open()).rejects.toThrow("incompatible local store");
    const source = createEmbeddedDevtoolsSource(client);
    try {
      await source.refresh();
      await new Promise<void>((resolve) => queueMicrotask(resolve));
      expect(source.getSnapshot("storage").runtime.status).toBe("error");
      await Promise.all([source.resetFailedLocalStore(), source.resetFailedLocalStore()]);
      expect(resets).toBe(1);
      expect(starts).toBe(2);
      expect(source.getSnapshot("storage").runtime.status).toBe("ready");
    } finally {
      source.dispose();
      await client.close();
    }
  });
  test("devtools permits another local-store reset after a failed reopen", async () => {
    let starts = 0;
    let resets = 0;
    const client = new EmbeddedClient({
      resetLocalStore: async () => {
        resets += 1;
      },
      start: async () => {
        starts += 1;
        if (starts < 3) throw new Error(`incompatible local store ${starts}`);
        return { runner: prebuiltRunner(false) };
      },
    });
    await expect(client.open()).rejects.toThrow("incompatible local store 1");
    const source = createEmbeddedDevtoolsSource(client);
    try {
      await source.refresh();
      await expect(source.resetFailedLocalStore()).rejects.toThrow("incompatible local store 2");
      expect(source.getSnapshot("storage").runtime).toMatchObject({
        error: "incompatible local store 2",
        status: "error",
      });
      expect(source.canResetFailedLocalStore()).toBe(true);
      await source.resetFailedLocalStore();
      expect(resets).toBe(2);
      expect(starts).toBe(3);
      expect(source.getSnapshot("storage").runtime.status).toBe("ready");
    } finally {
      source.dispose();
      await client.close();
    }
  });
  test("does not acquire the runtime and rejects operations before explicit open", async () => {
    const path = join(tmpdir(), `convex-embedded-not-open-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
      native: nativeModule(),
    });
    try {
      expect(client.connectionState()).toMatchObject({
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
    const path = join(tmpdir(), `convex-embedded-unstamped-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
      native: nativeModule(),
    });
    const unstamped = device.internalAction({
      args: {},
      returns: v.null(),
      handler: () => null,
    });
    try {
      await expect(client.open(unstamped)).rejects.toThrow("bundled local module");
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

  test("reacts through watchQuery", async () => {
    const client = await createClient("watch");
    try {
      const watch = client.watchQuery(list, { channel: "general" });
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

  test("does not expose document or revision side channels", async () => {
    const client = await createClient("surface");
    try {
      expect(typeof (client as unknown as { doc: unknown }).doc).toBe("function");
      expect("rev" in client).toBe(false);
      expect("sync" in client).toBe(false);
    } finally {
      await client.close();
    }
  });

  test("reopens the cached accepted identity and clears it offline", async () => {
    const path = join(tmpdir(), `convex-embedded-auth-${crypto.randomUUID()}.sqlite3`);
    const native = nativeModule();
    const anonymousKey = await hashValue("anonymous");
    const accepted = {
      issuer: "https://issuer.example",
      subject: "cached",
      tokenIdentifier: "issuer|cached",
    };
    const binding = (await native.Store.open(path, path, anonymousKey)) as StoreBinding;
    await binding.setup(runtimeStoreSchema(schema));
    if (!binding.identityWrite) throw new Error("Native binding is missing identityWrite.");
    await binding.identityWrite("accepted-key", JSON.stringify(accepted));
    await binding.close();

    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
      native,
    });
    try {
      await client.open();
      await expect(client.query(identityRead, {})).resolves.toBe("issuer|cached");
      client.clearAuth();
      await expect(client.query(identityRead, {})).resolves.toBeNull();
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("runs a compatible schema upgrade through the candidate protocol without app setup", async () => {
    const path = join(tmpdir(), `convex-embedded-automatic-upgrade-${crypto.randomUUID()}.sqlite3`);
    const native = nativeModule();
    const first = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
      native,
    });
    const upgradedSchema = defineEmbeddedSchema({
      messages: replicatedTable({
        channel: v.string(),
        body: v.string(),
      }).index("by_channel", ["channel"]),
      preferences: localTable({ compact: v.boolean() }),
      notices: localTable({ read: v.boolean() }),
    });
    try {
      await first.open();
      await first.close();
      const second = new ConvexEmbeddedClient({
        schema: upgradedSchema,
        modules: { messages: modules },
        path,
        native,
      });
      try {
        await expect(second.open()).resolves.toBeUndefined();
      } finally {
        await second.close();
      }
    } finally {
      await first.close();
      rmSync(path, { force: true });
    }
  });

  test("carries merge field state through a compatible schema upgrade", async () => {
    const path = join(tmpdir(), `convex-embedded-merge-upgrade-${crypto.randomUUID()}.sqlite3`);
    const native = nativeModule();
    const first = new ConvexEmbeddedClient({
      schema: mergeSchema,
      modules: { documents: mergeModules },
      path,
      native,
    });
    try {
      await first.open();
      await first.mutation(createMergeDocument, { body: "abc", title: "one" });
      await first.close();
      const second = new ConvexEmbeddedClient({
        schema: upgradedMergeSchema,
        modules: { documents: mergeModules },
        path,
        native,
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
          native,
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

  test("moves a removed local table through the candidate ledger", async () => {
    const path = join(tmpdir(), `convex-embedded-dropped-table-${crypto.randomUUID()}.sqlite3`);
    const native = nativeModule();
    const original = new ConvexEmbeddedClient({
      schema: legacyPreferencesSchema,
      modules: {},
      local: { legacy: async () => legacyPreferencesModule },
      path,
      native,
    });
    try {
      await original.open();
      await original.mutation(writeLegacyPreference, { compact: true });
      await original.close();

      const upgraded = new ConvexEmbeddedClient({
        schema,
        modules: { messages: modules },
        local: {
          prefs: async () => prefs,
          upgrade: async () => droppedPreferencesModule,
        },
        path,
        native,
      });
      try {
        await upgraded.open(migrateDroppedPreferences);
        await expect(upgraded.query(prefs.readCompact, {})).resolves.toEqual([true]);
        await expect(
          completedSetupLedger?.read({
            table: "legacy_preferences",
            validator: v.object({ compact: v.boolean() }),
          }),
        ).rejects.toThrow("ctx.ledger is available only while client.open(setup) is running.");
      } finally {
        await upgraded.close();
      }
    } finally {
      await original.close();
      rmSync(path, { force: true });
    }
  });

  test("plain open does not expose a candidate ledger", async () => {
    const path = join(
      tmpdir(),
      `convex-embedded-plain-compatibility-${crypto.randomUUID()}.sqlite3`,
    );
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      local: {
        prefs: async () => prefs,
        upgrade: async () => droppedPreferencesModule,
      },
      path,
      native: nativeModule(),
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
    const path = join(tmpdir(), `convex-embedded-invalid-upgrade-${crypto.randomUUID()}.sqlite3`);
    const native = nativeModule();
    const originalOptions = {
      schema,
      modules: { messages: modules },
      local: { prefs: async () => prefs },
      path,
    };
    const original = new ConvexEmbeddedClient({ ...originalOptions, native: native });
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
        native,
      });
      await expect(incompatible.open()).rejects.toThrow("preferences.compact must be a string");
      await incompatible.close();

      const reopened = new ConvexEmbeddedClient({ ...originalOptions, native: native });
      await reopened.open();
      await expect(reopened.query(prefs.readCompact, {})).resolves.toEqual([false]);
      await reopened.close();
    } finally {
      await original.close();
      rmSync(path, { force: true });
    }
  });

  test("a setup action cannot write a replicated row", async () => {
    const path = join(tmpdir(), `convex-embedded-setup-placement-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      local: { setup: async () => replicatedSetupModule },
      path,
      native: nativeModule(),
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
    const path = join(tmpdir(), `convex-embedded-setup-${crypto.randomUUID()}.sqlite3`);
    const native = nativeModule();
    const options = {
      schema,
      modules: { messages: modules },
      local: { setup: async () => setupModule },
      path,
    };
    const first = new ConvexEmbeddedClient({ ...options, native: native });
    try {
      await Promise.all([first.open(setup), first.open(setup)]);
      await expect(first.open(writeThenFail)).rejects.toMatchObject({
        code: "EMBEDDED_OPEN_MISMATCH",
      });
      await expect(first.query(prefs.readCompact, {})).resolves.toEqual([true]);
      await first.close();

      const second = new ConvexEmbeddedClient({ ...options, native: native });
      await expect(second.open(setup)).resolves.toBeUndefined();
      await expect(second.query(prefs.readCompact, {})).resolves.toEqual([true]);
      await second.close();

      const omitted = new ConvexEmbeddedClient({ ...options, native: native });
      await expect(omitted.open()).resolves.toBeUndefined();
      await expect(omitted.query(prefs.readCompact, {})).resolves.toEqual([true]);
      await omitted.close();
    } finally {
      await first.close();
      rmSync(path, { force: true });
    }
  });

  test("quarantines a validator-incompatible queued suffix before setup materialization", async () => {
    const path = join(tmpdir(), `convex-embedded-queue-setup-${crypto.randomUUID()}.sqlite3`);
    const native = nativeModule();
    const original = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
      native,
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
        native,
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
    const path = join(tmpdir(), `convex-embedded-stale-setup-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      local: { setup: async () => currentSetupModule },
      path,
      native: nativeModule(),
    });
    try {
      await expect(client.open(setup)).rejects.toThrow(
        "does not match the loaded local module graph",
      );
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("rejects nested local actions at runtime even through an untyped setup context", async () => {
    const path = join(tmpdir(), `convex-embedded-nested-setup-${crypto.randomUUID()}.sqlite3`);
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      local: { nested: async () => nestedSetupModule },
      path,
      native: nativeModule(),
    });
    try {
      await expect(client.open(nestedSetup)).rejects.toThrow(
        "Local actions cannot call nested actions",
      );
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("keeps the published generation unchanged and makes a failed setup open terminal", async () => {
    const path = join(tmpdir(), `convex-embedded-setup-failure-${crypto.randomUUID()}.sqlite3`);
    const native = nativeModule();
    const baselineOptions = {
      schema,
      modules: { messages: modules },
      local: { prefs: async () => prefs },
      path,
    };
    const baseline = new ConvexEmbeddedClient({ ...baselineOptions, native: native });
    try {
      await baseline.open();
      await baseline.mutation(prefs.setCompact, { compact: false });
      await baseline.close();

      const failing = new ConvexEmbeddedClient({
        ...baselineOptions,
        local: { failing: async () => failingSetupModule },
        native,
      });
      await expect(failing.open(writeThenFail)).rejects.toThrow(
        "setup failed after a durable batch",
      );
      await expect(failing.open(writeThenFail)).rejects.toThrow(
        "setup failed after a durable batch",
      );
      await failing.close();

      const reopened = new ConvexEmbeddedClient({ ...baselineOptions, native: native });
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
    const path = join(tmpdir(), `convex-embedded-pump-stop-${crypto.randomUUID()}.sqlite3`);
    const counts = { lease: 0 };
    const client = new ConvexEmbeddedClient({
      schema,
      modules: { messages: modules },
      path,
      native: leaseCountingNative(counts),
    });
    try {
      await client.open();
      await client.mutation(scheduleLater, { delayMs: 200 });
      await client.close();
      const atClose = counts.lease;

      await new Promise((resolve) => setTimeout(resolve, 2_500));
      expect(counts.lease - atClose).toBe(0);
    } finally {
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
      const watch = client.watchQuery(prefs.readCompact, {});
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
        "This device-only function is not registered under the configured local directories, or the embedded client has not finished starting.",
      );
    } finally {
      await client.close();
    }
  });

  test("reports an unconfigured local directory before an unregistered name", async () => {
    const orphan = device.query({
      args: {},
      handler: async (ctx) => (await ctx.db.query("preferences").collect()).length,
    });
    const client = await createClient("device-only-unconfigured");
    try {
      await expect(client.query(orphan, {})).rejects.toThrow(
        "No local directory is configured; pass the local option to the bundler adapter.",
      );
    } finally {
      await client.close();
    }
  });

  test("refuses an internal registration at the app surface", async () => {
    const client = await createClient("device-only-internal", {
      "sync/prefs": () => Promise.resolve(prefs),
    });
    try {
      await expect(
        // @ts-expect-error internal device-only functions are not part of the app surface
        client.mutation(prefs.wipe, {}),
      ).rejects.toThrow("Internal local functions are only callable from other local functions.");
    } finally {
      await client.close();
    }
  });

  test("reads the local directory configuration of a prebuilt runtime it does not own", async () => {
    const orphan = device.query({
      args: {},
      handler: async (ctx) => (await ctx.db.query("preferences").collect()).length,
    });
    const configured = prebuiltClient({ runner: prebuiltRunner(true) });
    const unconfigured = prebuiltClient({ runner: prebuiltRunner(false) });
    try {
      await expect(configured.query(orphan, {})).rejects.toThrow(
        "This device-only function is not registered under the configured local directories, or the embedded client has not finished starting.",
      );
      await expect(unconfigured.query(orphan, {})).rejects.toThrow(
        "No local directory is configured; pass the local option to the bundler adapter.",
      );
    } finally {
      await configured.close();
      await unconfigured.close();
    }
  });

  test("the upload fetch reaches the client's upload", async () => {
    const uploaded: Array<{ url: string; size: number }> = [];
    const client = prebuiltClient({
      runner: {
        ...prebuiltRunner(true),
        upload: async (url, blob) => {
          uploaded.push({ url, size: blob.size });
          return { storageId: "_storage|1" };
        },
      },
    });
    try {
      const upload = createConvexEmbeddedUploadFetch(client);
      const url = createUploadUrl("token");
      const response = await upload(url, { body: new Blob(["hello"]), method: "POST" });
      expect(response.status).toBe(200);
      await expect(response.json()).resolves.toEqual({ storageId: "_storage|1" });
      expect(uploaded).toEqual([{ url, size: 5 }]);
    } finally {
      await client.close();
    }
  });

  test("watches one subscription for separate copies of the same registration", async () => {
    const client = await createClient("device-only-copies", {
      "sync/prefs": () => Promise.resolve(prefs),
    });
    try {
      await client.mutation(prefs.setCompact, { compact: true });
      const copy = { ...prefs.readCompact };
      const watch = client.watchQuery(prefs.readCompact, {});
      let stop: (() => void) | undefined;
      await new Promise<void>((resolve) => {
        stop = watch.onUpdate(resolve);
      });
      try {
        expect(client.watchQuery(copy, {}).localQueryResult()).toEqual([true]);
        expect(devtoolsQueries(client)).toEqual([
          { key: expect.any(String), name: "local/sync/prefs:readCompact" },
        ]);
      } finally {
        stop?.();
      }
    } finally {
      await client.close();
    }
  });

  test("imports device modules while the store sets up", async () => {
    const path = join(tmpdir(), `convex-embedded-device-setup-${crypto.randomUUID()}.sqlite3`);
    const store = await openNativeStore(nativeModule().Store, path, {
      defaultIdentityKey: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      selectorKey: path,
    });
    let setupStarted!: () => void;
    const setupRunning = new Promise<void>((resolve) => {
      setupStarted = resolve;
    });
    const setup = store.setup.bind(store);
    store.setup = async (storeSchema) => {
      setupStarted();
      await setup(storeSchema);
    };
    const client = new EmbeddedClient({
      start: async () => ({
        schema,
        modules: { messages: modules },
        localModules: {
          "local/sync/prefs": async () => {
            await setupRunning;
            return prefs;
          },
        },
        store,
      }),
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
      expect(client.connectionState()).toMatchObject({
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
      const deadline = getTimerTime() + 2_000;
      while (client.connectionState().replication.status !== "error" && getTimerTime() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 5));
      }
      const state = client.connectionState();
      expect(state.replication.status).toBe("error");
      if (state.replication.status === "error") {
        expect(state.replication.error.message).toContain("handshake refused");
      }
      await expect(client.query(list, { channel: "general" })).resolves.toEqual([]);
      expect(client.connectionState().local.status).toBe("ready");
    } finally {
      await client.close();
      rmSync(path, { force: true });
    }
  });

  test("close settles cleanly while the remote start is still in flight", async () => {
    const control = pendingRemote();
    const { client, path } = await createRemoteClient("close-in-flight", control.remote);
    try {
      await expect(client.query(list, { channel: "general" })).resolves.toEqual([]);
      expect(control.startCalls()).toBe(1);
      const closing = client.close();
      control.resolveStart();
      await closing;
      expect(client.connectionState().local.status).toBe("closed");
      expect(control.startCalls()).toBe(1);
    } finally {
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
      expect(client.connectionState().local.status).toBe("closed");
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("holds no live host timer once close resolves on a retrying replication start", async () => {
    const timers = spyHostTimers();
    const control = failingRemote();
    let path: string | undefined;
    try {
      const created = await createRemoteClient("retry-timer", control.remote);
      path = created.path;
      await waitUntil(() => created.client.connectionState().replication.status === "error");
      await waitUntil(() =>
        timers.live().some((timer) => timer.delayMs === REMOTE_REPLICATE_ERROR_DELAY_MS),
      );
      expect(control.startCalls()).toBe(1);
      await created.client.close();
      expect(timers.live()).toEqual([]);
    } finally {
      timers.restore();
      if (path !== undefined) rmSync(path, { force: true });
    }
  });

  test("an armed replication retry timer does not hold the host process open", async () => {
    const timers = spyHostTimers();
    const control = failingRemote();
    let path: string | undefined;
    let client: EmbeddedClient | undefined;
    try {
      const created = await createRemoteClient("retry-timer-unref", control.remote);
      path = created.path;
      client = created.client;
      await waitUntil(() => created.client.connectionState().replication.status === "error");
      await waitUntil(() =>
        timers.live().some((timer) => timer.delayMs === REMOTE_REPLICATE_ERROR_DELAY_MS),
      );
      expect(
        timers.live().filter((timer) => timer.delayMs === REMOTE_REPLICATE_ERROR_DELAY_MS),
      ).toEqual([{ delayMs: REMOTE_REPLICATE_ERROR_DELAY_MS, holdsProcess: false }]);
    } finally {
      await client?.close();
      timers.restore();
      if (path !== undefined) rmSync(path, { force: true });
    }
  });

  test("does not resolve close while a remote start is still in flight", async () => {
    const control = notifyingRemote();
    const events: DiagnosticEvent[] = [];
    let unsubscribe: (() => void) | undefined;
    const { client, path } = await createRemoteClient(
      "close-awaits-start",
      control.remote,
      (created) => {
        unsubscribe = readDevtoolsBridge(created).subscribe((event) => events.push(event));
      },
    );
    try {
      await waitUntil(() => control.startCalls() === 1);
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
      await waitUntil(() => client.connectionState().replication.status === "error");
      await expect(client.close()).resolves.toBeUndefined();
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("stops the replication loop on a deployment mismatch instead of retrying it", async () => {
    const control = mismatchedRemote("pull");
    const events: DiagnosticEvent[] = [];
    let unsubscribe: (() => void) | undefined;
    const { client, path } = await createRemoteClient(
      "mismatch-pull",
      control.remote,
      (created) => {
        unsubscribe = readDevtoolsBridge(created).subscribe((event) => events.push(event));
      },
    );
    try {
      await client.mutation(send, { channel: "general", body: "wake the loop" });
      await waitUntil(() => control.pullCalls() >= 1, 12_000);
      await waitUntil(() => client.connectionState().replication.status === "error");
      const remoteEvents = events.flatMap((event) => (event.type === "remote" ? [event] : []));
      expect(remoteEvents.filter((event) => event.status === "error")).not.toEqual([]);
      expect(remoteEvents.filter((event) => event.nextRunAt !== undefined)).toEqual([]);
    } finally {
      unsubscribe?.();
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
        await waitUntil(() => client.connectionState().replication.status === "error");
        expect(control.startCalls()).toBe(1);
        await new Promise((resolve) =>
          setTimeout(resolve, REMOTE_REPLICATE_ERROR_DELAY_MS + 2_000),
        );
        expect(control.startCalls()).toBe(1);
        expect(client.connectionState().replication.status).toBe("error");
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
        await waitUntil(() => client.connectionState().replication.status === "error");
        expect(control.startCalls()).toBe(1);
        await waitUntil(() => control.startCalls() >= 2, 12_000);
        await waitUntil(() => control.pullCalls() >= 1, 12_000);
        await waitUntil(() => client.connectionState().replication.status !== "error", 12_000);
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
        start: async () => ({ runner }),
      });
      let stop: (() => void) | undefined;
      try {
        await client.open();
        stop = client.watchQuery(list, { channel: "general" }).onUpdate(() => undefined);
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

function prebuiltRunner(localConfigured: boolean): Runner {
  return {
    identity: { read: async () => undefined, write: async () => undefined },
    local: { configured: localConfigured },
    route: async () => ({ execution: "local", placement: "local" }),
    query: async () => undefined,
    mutation: async () => undefined,
    action: async () => undefined,
    upload: async () => ({ storageId: "unused" }),
    devtools: async () => ({
      merge: [],
      data: [],
      functions: [],
      runtime: { role: "client", tableCount: 0 },
      scheduler: { jobs: [] },
      schema: [],
      storage: { dirtyHeads: [], files: [], idMappings: [], projections: [], uploads: [] },
    }),
    invalidate: () => undefined,
    rerun: () => undefined,
    watch: () => () => undefined,
  };
}

function devtoolsQueries(client: EmbeddedClient): Array<{ key: string; name: string }> {
  const snapshot = readDevtoolsBridge(client).snapshot();
  return snapshot.queries.map((query) => ({ key: query.key, name: query.name }));
}

/**
 * The packaged artifact with one method of the real binding counted.
 *
 * @remarks
 * The real addon, the real store, one own property shadowing one prototype method — a scheduler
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
        const binding = (await native.Store.open(path, selectorKey, defaultIdentityKey)) as {
          scheduleLeaseWrite(nowMs: number): Promise<unknown>;
        };
        const issue = binding.scheduleLeaseWrite.bind(binding);
        Object.defineProperty(binding, "scheduleLeaseWrite", {
          configurable: true,
          value: (nowMs: number) => {
            counts.lease += 1;
            return issue(nowMs);
          },
          writable: true,
        });
        return binding;
      },
    },
  };
}

async function createClient(name: string, local?: Record<string, () => Promise<unknown>>) {
  const path = join(tmpdir(), `convex-embedded-${name}-${crypto.randomUUID()}.sqlite3`);
  const options = { schema, local, modules: { messages: modules }, path };
  const client = new ConvexEmbeddedClient({ ...options, native: nativeModule() });
  const close = client.close.bind(client);
  client.close = async () => {
    await close();
    rmSync(path, { force: true });
  };
  await client.open();
  return client;
}

async function createRemoteClient(
  name: string,
  remote: RemoteSurface,
  observe?: (client: EmbeddedClient) => void,
): Promise<{ client: EmbeddedClient; path: string }> {
  const path = join(tmpdir(), `convex-embedded-remote-${name}-${crypto.randomUUID()}.sqlite3`);
  const store = await openNativeStore(nativeModule().Store, path, {
    defaultIdentityKey: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
    selectorKey: path,
  });
  (store as unknown as { remote: RemoteSurface }).remote = remote;
  const client = new EmbeddedClient({
    hosted: { url: "http://remote.invalid" },
    start: async () => ({ schema, modules: { messages: modules }, store }),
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
    doc: { push: async () => ({ state: "settled" as const, tick: emptyRemoteTick() }) },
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
        holdsProcess: (handle as { hasRef?(): boolean }).hasRef?.() !== false,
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

async function waitUntil(predicate: () => boolean, timeoutMs = 2_000): Promise<void> {
  await vi.waitFor(
    () => {
      if (!predicate()) throw new Error("waitUntil condition was not met in time");
    },
    { timeout: timeoutMs },
  );
}
