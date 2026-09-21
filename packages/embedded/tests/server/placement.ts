import { defineTable } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { defineLocal } from "../../src/local/internal";
import { defineEmbeddedSchema, localTable, replicatedTable } from "../../src/schema/define";
import { defineEmbedded } from "../../src/server/define";
import { componentPath, referencePath } from "../../src/server/hosted";
import { e } from "../../src/schema/values";
import { component as componentApi, reference } from "../testkit/component";
import { branded } from "../testkit/id";
import * as fn from "../testkit/registered";
import { at, forged } from "../testkit/value";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    title: v.string(),
    secret: e.remote(v.string()),
    expanded: e.local(v.boolean()),
  }),
  serverNotes: defineTable({ note: v.string() }),
  preferences: localTable({ compact: v.boolean() }),
});

const component = componentApi({ protocol: { installation: {}, pull: reference("embedded") } });

describe("explicit function placement", () => {
  test("exposes placement namespaces without boolean routing", () => {
    const embedded = defineEmbedded({ component, schema });
    expect(
      [
        embedded.pull,
        embedded.push,
        embedded.remote,
        embedded.replicated,
        embedded.revisions,
        embedded.upload,
      ].map((value) => typeof value),
    ).toEqual(["function", "function", "object", "object", "function", "function"]);

    const replicated = embedded.replicated.query({ args: {}, handler: async () => null });
    const remote = embedded.remote.query({ args: {}, handler: async () => null });
    const remoteAction = embedded.remote.action({ args: {}, handler: async () => null });
    const local = defineLocal(schema).query({ args: {}, handler: async () => null });
    expect(at(replicated, "__embeddedPlacement")).toBe("replicated");
    expect(at(remote, "__embeddedPlacement")).toBe("remote");
    expect(at(remoteAction, "__embeddedPlacement")).toBe("remote");
    expect(at(local, "__embeddedPlacement")).toBe("local");
  });

  test("types handlers with their placement-specific document shape", () => {
    const embedded = defineEmbedded({ component, schema });

    embedded.replicated.query({
      args: { id: v.id("documents") },
      handler: async (ctx, { id }) => {
        const document = await ctx.db.get("documents", id);
        void document?.title;
        // @ts-expect-error Remote-only fields do not exist in replicated handlers.
        void document?.secret;
        // @ts-expect-error Device-only fields do not exist in replicated handlers.
        void document?.expanded;
        // @ts-expect-error Remote tables do not exist in replicated handlers.
        await ctx.db.query("serverNotes").collect();
        return null;
      },
    });

    embedded.remote.query({
      args: { id: v.id("documents") },
      handler: async (ctx, { id }) => {
        const document = await ctx.db.get("documents", id);
        void document?.title;
        void document?.secret;
        // @ts-expect-error Device-only fields do not exist in remote handlers.
        void document?.expanded;
        await ctx.db.query("serverNotes").collect();
        // @ts-expect-error Device-only tables do not exist in remote handlers.
        await ctx.db.query("preferences").collect();
        return null;
      },
    });

    embedded.remote.action({
      args: {},
      handler: async (ctx) => {
        void ctx.auth;
        // @ts-expect-error Actions have no direct database transaction.
        void ctx.db;
        return null;
      },
    });

    defineLocal(schema).query({
      args: { id: v.id("documents") },
      handler: async (ctx, { id }) => {
        const document = await ctx.db.get("documents", id);
        void document?.title;
        void document?.expanded;
        // @ts-expect-error Remote-only fields do not exist in local handlers.
        void document?.secret;
        await ctx.db.query("preferences").collect();
        // @ts-expect-error Remote tables do not exist in local handlers.
        await ctx.db.query("serverNotes").collect();
        return null;
      },
    });
  });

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
