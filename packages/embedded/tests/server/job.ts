import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { api } from "../../src/component/_generated/api";
import { hostedWriter } from "../../src/merge/identity";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { component as componentApi, path, protocol, reference } from "../testkit/component";
import { Host } from "../testkit/hosted";
import * as fn from "../testkit/registered";

const schema = defineEmbeddedSchema({
  counters: replicatedTable({ owner: v.string(), value: e.count(), members: e.set(v.string()) }),
});

const component = componentApi({
  protocol: {
    author: protocol("author"),
    materialize: protocol("materialize"),
    causalRead: protocol("causalRead"),
    pull: protocol("pull"),
  },
  rows: { changed: reference("components/embedded/rows:changed") },
  rev: { restore: reference("components/embedded/rev:restore") },
});

const row = { _id: "counters:1", _creationTime: 1, owner: "o", value: 0, members: [] };

/** A job's context: an internal mutation whose component calls land on the real component. */
function jobCtx(host: Host, name = "jobs:tally", changed: unknown[] = []) {
  return {
    auth: { getUserIdentity: async () => null },
    db: {
      get: async (_table: string, id?: string) => ((id ?? _table) === row._id ? row : null),
      normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
    },
    meta: {
      getFunctionMetadata: async () => ({
        name,
        componentPath: "",
        type: "mutation" as const,
        visibility: "internal" as const,
      }),
      getRequestMetadata: async () => ({ requestId: "request-1" }),
    },
    runQuery: async (reference: unknown, args: never) =>
      path(reference)?.endsWith("materialize")
        ? await host.convex.query(api.protocol.materialize, args)
        : [],
    runMutation: async (reference: unknown, args: never) => {
      if (path(reference)?.endsWith("rows:changed")) {
        changed.push(args);
        return null;
      }
      if (!path(reference)?.endsWith("author")) throw new Error(`unexpected ${path(reference)}`);
      return await host.convex.mutation(api.protocol.author, args);
    },
  };
}

describe("field.author from application server code", () => {
  test("an internal job mutation authors through ctx.db.field.author, and its retry authors nothing", async () => {
    const host = new Host();
    const embedded = defineEmbedded({ component, schema });
    const tally = embedded.replicated.internalMutation({
      args: { action: v.string(), delta: v.number() },
      handler: async (ctx, args) =>
        await ctx.db.field.author("counters", row._id, "value", {
          action: args.action,
          intent: { op: "add", delta: args.delta },
        }),
    });
    const first = await fn.invoke(tally, jobCtx(host), { action: "nightly:1", delta: 4 });
    expect(first).toMatchObject({ applied: true });
    const retry = await fn.invoke(tally, jobCtx(host), { action: "nightly:1", delta: 4 });
    expect(retry).toEqual({ ...(first as object), applied: false });
    const hosted = await hostedWriter({ table: "counters", rowId: row._id, field: "value" }, 0);
    expect(String((first as { id: string }).id).startsWith(hosted)).toBe(true);
  });

  test("a job's authored group dirties the pages that hold its row, by id alone", async () => {
    const host = new Host();
    const embedded = defineEmbedded({ component, schema });
    const tally = embedded.replicated.internalMutation({
      args: {},
      handler: async (ctx) =>
        await ctx.db.field.author("counters", row._id, "value", {
          action: "nightly:2",
          intent: { op: "add", delta: 1 },
        }),
    });
    const changed: unknown[] = [];
    await fn.invoke(tally, jobCtx(host, "jobs:tally", changed), {});
    expect(changed).toEqual([{ rows: [{ table: "counters", id: row._id, keys: [] }] }]);
  });

  test("a job authoring on a missing row or a plain field is refused before the component", async () => {
    const host = new Host();
    const embedded = defineEmbedded({ component, schema });
    const tally = embedded.replicated.internalMutation({
      args: { id: v.string(), field: v.string() },
      handler: async (ctx, args) =>
        await ctx.db.field.author("counters", args.id, args.field, {
          action: "a",
          intent: { op: "add", delta: 1 },
        }),
    });
    await expect(
      fn.invoke(tally, jobCtx(host), { id: "counters:404", field: "value" }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
    await expect(
      fn.invoke(tally, jobCtx(host), { id: row._id, field: "owner" }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
  });
});

describe("revisions from application server code", () => {
  test("a restore dirties the pages that hold its row, as a replicated write would", async () => {
    const embedded = defineEmbedded({ component, schema });
    const { restore } = embedded.revisions("counters");
    const changed: unknown[] = [];
    const ctx = {
      auth: { getUserIdentity: async () => null },
      db: {
        get: async (_table: string, id?: string) => ((id ?? _table) === row._id ? row : null),
        replace: async () => undefined,
        normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
      },
      runQuery: async () => null,
      runMutation: async (reference: unknown, args: never) => {
        if (path(reference)?.endsWith("rows:changed")) {
          changed.push(args);
          return null;
        }
        return { deleted: false, value: { owner: "o", value: 0, members: [] } };
      },
    };
    await fn.invoke(restore, ctx, { id: row._id, revId: "rev" });
    expect(changed).toMatchObject([{ rows: [{ table: "counters", id: row._id }] }]);
  });
});
