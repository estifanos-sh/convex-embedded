import { emptyMergeStorage, idStorage } from "../testkit/storage";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { EmbeddedError } from "../../src/lib/error";
import { defineLocal } from "../../src/local/internal";
import { tables, Writer } from "../../src/runtime/database";
import { Staged } from "../../src/runtime/transaction";
import { Ids } from "../../src/runtime/doc";
import { defineFunctions } from "../testkit/functions";
import { LocalRunner, type Runner } from "../../src/runtime/runner";
import type { LocalModuleMap } from "../../src/runtime/registry";
import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
  type ReplicatedDataModel,
} from "../../src/schema/define";
import type { RuntimeStorageWriter, StoreSchema } from "../../src/storage/types";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";
import { branded } from "../testkit/id";
import { at } from "../testkit/value";
import { scheduler } from "../testkit/context";

const unsupported = (error: unknown): error is EmbeddedError =>
  error instanceof EmbeddedError && error.code === "EMBEDDED_UNSUPPORTED";

const schema: StoreSchema = {
  hash: "0".repeat(64),
  tables: [
    {
      name: "documents",
      placement: "replicated",
      columns: [],
      indexes: [],
    },
    {
      name: "preferences",
      placement: "device",
      columns: [],
      indexes: [],
    },
  ],
};

test("a write naming a document that does not exist is refused as an invalid argument", async () => {
  const writer = new Writer(fakeStore(), tables(schema), new Ids(), new Staged());
  const missing = branded("documents", "documents|00000000000040008000000000000002");

  await expect(writer.patch("documents", missing, { title: "x" })).rejects.toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
  await expect(writer.delete("documents", missing)).rejects.toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
});

test("routes a remote function from the trusted manifest without loading a device module", async () => {
  const runner = new LocalRunner({}, fakeStore(), schema, {
    manifest: {
      remote: {
        read: { kind: "query", placement: "remote", visibility: "public" },
        write: { kind: "mutation", placement: "remote", visibility: "public" },
      },
    },
  });

  await expect(runner.route("remote:read", {}, "query")).resolves.toEqual({
    execution: "hosted",
    args: {},
  });
  await expect(runner.route("remote:write", {}, "mutation")).resolves.toEqual({
    execution: "hosted",
    args: {},
  });
});

test("the devtools id mapping page reads only replicated tables", async () => {
  const runner = new LocalRunner({ docs }, await deviceStore(), deviceStoreSchema);

  expect(await runner.rows.read("_id_mappings", null)).toEqual({ cursor: null, rows: [] });
});

describe("device-only function modules", () => {
  test("names every registration and dispatches it by that name", async () => {
    const module = draftsModule();
    const runner = await localRunner({ "local/sync/drafts": () => Promise.resolve(module) });

    expect(at(module.setCompact, "__embeddedLocalReference")).toBe("local/sync/drafts:setCompact");
    expect(at(module.readCompact, "__embeddedLocalReference")).toBe(
      "local/sync/drafts:readCompact",
    );
    await expect(runner.route(module.setCompact, { compact: true }, "mutation")).resolves.toEqual({
      execution: "local",
      placement: "local",
    });
    await runner.mutation(module.setCompact, { compact: true });
    await expect(runner.query(module.readCompact, {})).resolves.toEqual([true]);
    await expect(runner.query("local/sync/drafts:readCompact", {})).resolves.toEqual([true]);
  });

  test("ignores non-registration exports", async () => {
    const helper = () => 1;
    const module = { ...draftsModule(), helper, label: "drafts" };
    const runner = await localRunner({ "local/sync/drafts": () => Promise.resolve(module) });

    expect(module.helper).toBe(helper);
    expect(module.label).toBe("drafts");
    expect(at(module.helper, "__embeddedLocalReference")).toBe(undefined);
    await runner.mutation(module.setCompact, { compact: true });
    await expect(runner.query(module.readCompact, {})).resolves.toEqual([true]);
    await expect(runner.query("local/sync/drafts:label", {})).rejects.toThrow(
      "local/sync/drafts:label is not registered under the configured local directories.",
    );
  });

  test("imports every configured module at once instead of one after another", async () => {
    const started = new Set<string>();
    let bothStarted!: () => void;
    const barrier = new Promise<void>((resolve) => {
      bothStarted = resolve;
    });
    const load = (moduleId: string) => async () => {
      started.add(moduleId);
      if (started.size === 2) bothStarted();
      await barrier;
      return draftsModule();
    };
    const runner = new LocalRunner({}, fakeStore(), deviceStoreSchema, {
      localModules: {
        "local/sync/drafts": load("local/sync/drafts"),
        "local/sync/notes": load("local/sync/notes"),
      },
    });

    await runner.local.ready;
    expect(started.size).toBe(2);
    await expect(runner.route("local/sync/notes:readCompact", {}, "query")).resolves.toEqual({
      execution: "local",
      placement: "local",
    });
  });

  test("rejects a module whose top level throws", async () => {
    const runner = new LocalRunner({}, await deviceStore(), deviceStoreSchema, {
      localModules: {
        "local/sync/drafts": () => Promise.reject(new Error("drafts module failed to load")),
      },
    });

    await expect(runner.local.ready).rejects.toThrow("drafts module failed to load");
  });

  test("refuses an internal registration at the app surface and allows it from a local caller", async () => {
    const module = draftsModule();
    const runner = await localRunner({ "local/sync/drafts": () => Promise.resolve(module) });

    await expect(runner.route(module.clear, {}, "mutation")).rejects.toThrow(
      "Internal local functions are only callable from other local functions.",
    );
    await expect(runner.mutation(module.clear, {})).rejects.toThrow(
      "Internal local functions are only callable from other local functions.",
    );
    await runner.mutation(module.setCompact, { compact: true });
    await runner.mutation(module.reset, {});
    await expect(runner.query(module.readCompact, {})).resolves.toEqual([]);
  });

  /**
   * A patch that changes no indexed field is staged as a data-only write, which is replication
   * metadata: a device commit refuses it, so a device table's patch must never carry it.
   */
  test("patches a device row's unindexed fields, one row or several in one mutation", async () => {
    const module = draftsModule();
    const runner = await localRunner({ "local/sync/drafts": () => Promise.resolve(module) });

    await runner.mutation(module.setCompact, { compact: true });
    await runner.mutation(module.flipCompact, {});
    await expect(runner.query(module.readCompact, {})).resolves.toEqual([false]);

    await runner.mutation(module.setCompact, { compact: false });
    await runner.mutation(module.flipCompact, {});
    await expect(runner.query(module.readCompact, {})).resolves.toEqual([true, true]);
  });

  test("refuses file storage in a local query and a local mutation", async () => {
    const module = {
      read: device.query({
        args: {},
        handler: async (ctx) => Boolean(at(ctx, "storage")),
      }),
      write: device.mutation({
        args: {},
        handler: async (ctx) => Boolean(at(ctx, "storage")),
      }),
    };
    const runner = await localRunner({ "local/sync/files": () => Promise.resolve(module) });

    await expect(runner.query(module.read, {})).rejects.toSatisfy(unsupported);
    await expect(runner.mutation(module.write, {})).rejects.toSatisfy(unsupported);
  });

  test("reports the kind a registration actually has", async () => {
    const module = draftsModule();
    const runner = await localRunner({ "local/sync/drafts": () => Promise.resolve(module) });

    await expect(runner.route(module.readCompact, {}, "mutation")).rejects.toThrow(
      "local/sync/drafts:readCompact is a local query and cannot be called as a mutation.",
    );
    await expect(runner.route(module.setCompact, { compact: true }, "query")).rejects.toThrow(
      "local/sync/drafts:setCompact is a local mutation and cannot be called as a query.",
    );
  });

  test("refuses a name no configured module registered", async () => {
    const runner = await localRunner({
      "local/sync/drafts": () => Promise.resolve(draftsModule()),
    });

    await expect(runner.route("local/sync/missing:read", {}, "query")).rejects.toThrow(
      "local/sync/missing:read is not registered under the configured local directories.",
    );
  });

  test("serializes identity switches behind local mutation commits", async () => {
    for (const source of ["local", "remote"] as const) {
      let mutationStarted!: () => void;
      let releaseMutation!: () => void;
      const started = new Promise<void>((resolve) => {
        mutationStarted = resolve;
      });
      const release = new Promise<void>((resolve) => {
        releaseMutation = resolve;
      });
      const module = {
        setCompact: device.mutation({
          args: {},
          handler: async (ctx) => {
            await ctx.db.insert("preferences", { compact: true });
            mutationStarted();
            await release;
          },
        }),
      };
      const base = fakeStore();
      let identityKey = "identity-a";
      const order: string[] = [];
      const writeIdentity = async () => {
        order.push(`identity:${source}:identity-b`);
        identityKey = "identity-b";
      };
      const store: RuntimeStorageWriter = {
        ...base,
        commit: async (batch: Parameters<RuntimeStorageWriter["commit"]>[0]) => {
          order.push(`commit:${identityKey}:${batch.docWrites.length}`);
          return { changedTables: [], changes: [], commitSeq: 1 };
        },
        identity: {
          read: async () => ({ identity: null, identityKey }),
          write: writeIdentity,
        },
        remote: {
          close: async () => undefined,
          identity: async () => {
            await writeIdentity();
            return { identity: null, identityKey, contractId: "sha256:test-contract" };
          },
          start: async () => undefined,
          pull: () => Promise.reject(new Error("placement remote does not pull")),
          scope: { write: async () => undefined },
        },
      };
      const runner = new LocalRunner({}, store, deviceStoreSchema, {
        localModules: { "local/identity": () => Promise.resolve(module) },
      });
      await runner.local.ready;

      const mutation = runner.mutation(module.setCompact, {});
      await started;
      const switched =
        source === "local"
          ? runner.identity.write("identity-b")
          : runner.remote?.identity.read().then(() => undefined);
      await Promise.resolve();
      expect(order).toEqual([]);

      releaseMutation();
      await Promise.all([mutation, switched]);
      expect(order).toEqual(["commit:identity-a:1", `identity:${source}:identity-b`]);
    }
  });

  test("a local mutation schedules local functions with its commit and is refused a job of the deployment", async () => {
    const ping = device.mutation({ args: {}, handler: async () => null });
    const module = {
      ping,
      later: device.mutation({
        args: {},
        handler: async (ctx) => {
          const jobId = await ctx.scheduler.runAfter(60_000, ping, {});
          await ctx.scheduler.cancel(jobId);
          return jobId;
        },
      }),
      cancel: device.mutation({
        args: { jobId: v.id("_scheduled_functions") },
        handler: async (ctx, args) => {
          await ctx.scheduler.cancel(args.jobId);
        },
      }),
    };
    const runner = await localRunner({ "local/jobs": () => Promise.resolve(module) });
    const hosted = await runner.mutation("docs:later", { title: "later" });

    await expect(runner.mutation(module.later, {})).resolves.toEqual(expect.any(String));
    await expect(runner.mutation(module.cancel, { jobId: hosted })).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
    );
  });

  test("a local action cancelling a job of the deployment is refused", async () => {
    const module = {
      cancel: device.action({
        args: { jobId: v.id("_scheduled_functions") },
        handler: async (ctx, args) => {
          await ctx.scheduler.cancel(args.jobId);
        },
      }),
    };
    const runner = await localRunner({ "local/jobs": () => Promise.resolve(module) });
    const jobId = await runner.mutation("docs:later", { title: "later" });

    await expect(runner.action(module.cancel, { jobId })).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
    );
  });

  test("separates an unconfigured local directory from an unregistered name", async () => {
    const unconfigured = new LocalRunner({}, await deviceStore(), deviceStoreSchema);
    const empty = new LocalRunner({}, await deviceStore(), deviceStoreSchema, { localModules: {} });

    for (const runner of [unconfigured, empty]) {
      await expect(runner.route("local/sync/drafts:readCompact", {}, "query")).rejects.toThrow(
        "No local directory is configured; pass the local option to the bundler adapter.",
      );
    }
  });
});

const deviceSchema = defineEmbeddedSchema({
  documents: replicatedTable({
    title: v.string(),
  }),
  preferences: localTable({ compact: v.boolean() }),
});
const deviceStoreSchema = deviceSchema.runtime;
const device = defineLocal(deviceSchema);

const docs = {
  seed: defineFunctions<ReplicatedDataModel<typeof deviceSchema>>().replicated.mutation({
    args: { title: v.string() },
    handler: async (ctx, args) => await ctx.db.insert("documents", { title: args.title }),
  }),
  later: defineFunctions<ReplicatedDataModel<typeof deviceSchema>>().replicated.mutation({
    args: { title: v.string() },
    handler: async (ctx, args) => await scheduler(ctx).runAfter(60_000, "docs:seed", args),
  }),
};

function draftsModule() {
  const clear = device.internalMutation({
    args: {},
    handler: async (ctx) => {
      for (const row of await ctx.db.query("preferences").collect()) {
        await ctx.db.delete("preferences", row._id);
      }
    },
  });
  return {
    clear,
    readCompact: device.query({
      args: {},
      handler: async (ctx) =>
        (await ctx.db.query("preferences").collect()).map((row) => row.compact),
    }),
    reset: device.mutation({
      args: {},
      handler: async (ctx) => {
        await ctx.runMutation(clear, {});
      },
    }),
    setCompact: device.mutation({
      args: { compact: v.boolean() },
      handler: async (ctx, args) => {
        await ctx.db.insert("preferences", { compact: args.compact });
      },
    }),
    flipCompact: device.mutation({
      args: {},
      handler: async (ctx) => {
        for (const row of await ctx.db.query("preferences").collect()) {
          await ctx.db.patch("preferences", row._id, { compact: !row.compact });
        }
      },
    }),
  };
}

async function deviceStore(): Promise<RuntimeStorageWriter> {
  const store = await openNativeStore(nativeModule().Store, temporaryPath("placement"));
  await store.setup(deviceStoreSchema);
  return store;
}

async function localRunner(localModules: LocalModuleMap): Promise<Runner> {
  const runner = new LocalRunner({ docs }, await deviceStore(), deviceStoreSchema, {
    localModules,
  });
  await runner.local.ready;
  return runner;
}

function fakeStore(): RuntimeStorageWriter {
  const id = "documents|00000000000040008000000000000001";
  return {
    clock: { read: () => 10 },
    commit: async () => ({ changedTables: [], changes: [], commitSeq: 1 }),
    doc: {
      read: async (table: string, rowId: string) =>
        table === "documents" && rowId === id
          ? { _id: id, _creationTime: 1, title: "wire" }
          : undefined,
      version: { read: async () => 1 },
      page: {
        read: async () => ({ docs: [], cursor: null }),
      },
      count: { read: async () => 0 },
    },
    merge: emptyMergeStorage(),
    id: idStorage(new Map()),
  };
}
