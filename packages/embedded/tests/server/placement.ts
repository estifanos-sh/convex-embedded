import { defineTable } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { defineEmbeddedSchema, localTable, replicatedTable } from "../../src/schema/define";
import { defineEmbedded } from "../../src/server/define";
import { componentPath, referencePath } from "../../src/server/hosted";
import { e } from "../../src/schema/values";
import { component as componentApi, reference } from "../testkit/component";
import { branded } from "../testkit/id";
import * as fn from "../testkit/registered";
import { forged } from "../testkit/value";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    title: v.string(),
    secret: e.remote(v.string()),
    expanded: e.local(v.boolean()),
  }),
  serverNotes: defineTable({ note: v.string() }),
  preferences: localTable({ compact: v.boolean() }),
});

const component = componentApi({
  protocol: { installation: {}, pull: reference("embedded") },
  rows: { changed: reference("embedded/rows:changed") },
});

describe("explicit function placement", () => {
  test("projects omitted fields before replicated query control flow", async () => {
    const embedded = defineEmbedded({ component, schema });
    const query = embedded.replicated.query({
      args: {},
      handler: async (ctx) => await ctx.db.get("documents", branded("documents", "documents:1")),
    });
    const result = await fn.invoke(
      query,
      {
        db: {
          get: async () => ({
            _id: "documents:1",
            _creationTime: 1,
            title: "visible",
            secret: "server-only",
          }),
          normalizeId: () => "documents:1",
        },
      },
      {},
    );
    expect(result).toEqual({
      _id: "documents:1",
      _creationTime: 1,
      title: "visible",
    });
  });

  test("replicated replace preserves omitted server fields", async () => {
    const embedded = defineEmbedded({ component, schema });
    let replaced: unknown;
    const mutation = embedded.replicated.mutation({
      args: {},
      handler: async (ctx) => {
        const current = await ctx.db.get("documents", branded("documents", "documents:1"));
        expect(current).not.toHaveProperty("secret");
        await ctx.db.replace(
          "documents",
          branded("documents", "documents:1"),
          forged({ title: "next" }),
        );
      },
    });
    await fn.invoke(
      mutation,
      {
        auth: { getUserIdentity: async () => null },
        db: {
          get: async () => ({
            _id: "documents:1",
            _creationTime: 1,
            title: "before",
            secret: "keep",
          }),
          normalizeId: () => "documents:1",
          replace: async (_table: string, _id: string, value: unknown) => {
            replaced = value;
          },
        },
        meta: {
          getFunctionMetadata: async () => ({ name: "documents:write", visibility: "public" }),
          getRequestMetadata: async () => ({ requestId: "request" }),
        },
        runMutation: async () => null,
      },
      {},
    );
    expect(replaced).toEqual({ title: "next", secret: "keep" });
  });
});

describe("component reference paths", () => {
  test("a Convex component proxy, which traps only get, still names its path", () => {
    const proxy: unknown = new Proxy(
      {},
      {
        get: (_, prop) =>
          prop === Symbol.for("toReferencePath")
            ? "_reference/childComponent/embedded/merge/remove"
            : undefined,
      },
    );
    expect(componentPath(proxy)).toBe("_reference/childComponent/embedded/merge/remove");
    expect(componentPath({ [Symbol.for("toReferencePath")]: "components/other:fn" })).toBe(
      undefined,
    );
    expect(referencePath(null)).toBe(undefined);
  });
});
