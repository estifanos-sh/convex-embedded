import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { FieldEngine } from "../../src/component/merge/engine";
import {
  defineTable,
  makeFunctionReference,
  type GenericDataModel,
  type GenericQueryCtx,
} from "convex/server";
import { ConvexError, v } from "convex/values";
import { createHash } from "node:crypto";
import { describe, expect, test } from "vitest";

import { child, component as componentApi, path, protocol } from "../testkit/component";
import * as fn from "../testkit/registered";
import { branded } from "../testkit/id";
import { at, bytes, fields, forged, rows as listed, text } from "../testkit/value";
import { shape } from "../testkit/wire";
import { queryCtx, routedQueryCtx } from "../testkit/context";

import { defineEmbedded } from "../../src/server/define";
import { ACTOR, frame } from "../testkit/merge/group";
import { settings } from "../testkit/merge/history";
import type { MergeValue } from "../../src/merge/value";
import { restore as revisionRestore } from "../../src/component/rev";
import { bytesHash, hashDocument, hashValue } from "../../src/lib/hash";
import { pull as componentPull } from "../../src/component/protocol";
import { completeQueryRows, invokeQueryCapture } from "../../src/server/query";
import { EMBEDDED_PROTOCOL_MISMATCH, CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { WIRE_SURFACE } from "../../src/contract/generated";
import { MAX_MATERIALIZE_ROWS } from "../../src/component/bounds";
import { seedEntropy } from "../../src/lib/entropy";
import type { Editor } from "../../src/merge/editor";
import type { AuthoredOperation } from "../../src/merge/operation";
import { Frame } from "../../src/merge/frame";
import { e } from "../../src/schema/values";
import {
  defineEmbeddedSchema,
  replicatedTable,
  type EmbeddedSchema,
} from "../../src/schema/define";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    owner: v.string(),
    embedding: v.optional(v.array(v.float64())),
    title: v.string(),
    body: e.text(),
  })
    .index("by_owner", ["owner"])
    .vectorIndex("by_embedding", { vectorField: "embedding", dimensions: 3 }),
  counters: replicatedTable({
    owner: v.string(),
    value: e.count(),
    members: e.set(v.string()),
  }),
  receipts: defineTable({ token: v.string() }),
});

const opaqueRootSchema = defineEmbeddedSchema({
  roots: replicatedTable({
    owner: v.string(),
    doc: e.doc(v.any()),
    text: e.text(),
    count: e.count(),
    set: e.set(v.string()),
  }),
});

const componentPullReference = protocol("pull");
/** Capture provenance is the component's own reference path, not a component round trip. */
const installation = "components/embedded/protocol:pull";
const componentCausalReadReference = protocol("causalRead");
const componentMaterializeReference = protocol("materialize");
/** Stands in for any component mutation a handler may run mid-transaction, such as `merge.remove`. */
const componentMergeRemoveReference = child("merge/remove");
/** Receives the rows a replicated mutation wrote, for the fan. */
const componentRowsChangedReference = child("rows/changed");
const component = componentApi({
  protocol: {
    pull: componentPullReference,
    causalRead: componentCausalReadReference,
    materialize: componentMaterializeReference,
  },
});

const pageRuntime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};

/** What a page answers for a query's run: its captured rows, completed against the component. */
async function pageRows(
  ctx: GenericQueryCtx<GenericDataModel>,
  functionName: string,
  args: Record<string, unknown>,
) {
  const { result, rows } = await invokeQueryCapture(ctx, component, functionName, args);
  return await completeQueryRows(ctx, component, pageRuntime, rows, result);
}

/** Stands in for the component's `protocol:materialize` query over a plain row table. */
function documentQueryContext(document: Record<string, unknown>) {
  return {
    db: { get: async () => document, normalizeId: () => null },
    meta: {
      getFunctionMetadata: async () => ({
        name: "documents:read",
        componentPath: "",
        type: "query" as const,
        visibility: "public" as const,
      }),
    },
  };
}

function materializeOverlays(
  read: (rowId: string) => Record<string, unknown> | undefined,
  args: unknown,
): Array<{ table: string; rowId: string; values: Record<string, unknown> }> {
  return listed(at(args, "rows")).map((row) => {
    const rowId = text(at(row, "rowId"));
    return {
      table: text(at(row, "table")),
      rowId,
      values: Object.fromEntries(
        listed(at(row, "fields"))
          .map(text)
          .flatMap((field) => {
            const value = read(rowId)?.[field];
            return value === undefined ? [] : [[field, value]];
          }),
      ),
    };
  });
}

function causalQueryProbe(
  rows: Array<{
    table: string;
    rowId: string;
    fields: Record<string, unknown>;
    mergeFields: string[];
  }>,
) {
  let causalReads = 0;
  return {
    get causalReads() {
      return causalReads;
    },
    ctx: {
      runQuery: async (reference: Record<PropertyKey, unknown>) => {
        if (reference === component.protocol.causalRead) {
          causalReads += 1;
          return { effects: [], continueCursor: null, isDone: true };
        }
        if (path(reference) === "documents:read") {
          return { embeddedResult: "eligible", installation, result: null, rows };
        }
        throw new Error("Unexpected query.");
      },
    },
  };
}

function canonicalWireValidatorJson(value: unknown): string {
  if (value === CURRENT_WIRE_CONTRACT_ID) return JSON.stringify("$CURRENT_WIRE_CONTRACT_ID");
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map(canonicalWireValidatorJson).join(",")}]`;
  const entries = Object.entries(value).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  return `{${entries
    .map(([field, member]) => `${JSON.stringify(field)}:${canonicalWireValidatorJson(member)}`)
    .join(",")}}`;
}

/**
 * What replay handlers reach on the context `embedded.replicated.mutation` hands them. The package
 * keeps that context type (`EmbeddedMutationCtx`) unexported, so the harness names the subset here.
 */
interface ReplayCtx {
  db: {
    get(table: string, id: string): Promise<Record<string, unknown> | null>;
    insert(table: string, value: Record<string, unknown>): Promise<string>;
    patch(table: string, id: string, value: Record<string, unknown>): Promise<void>;
    field(table: string, id: string, field: string): Editor;
  };
  runMutation(reference: unknown, args: Record<string, unknown>): Promise<unknown>;
}

describe("server surface", () => {
  test("selects the sole public wire from an explicit offer", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (ctx: unknown, args: unknown) => fn.invoke(embedded.pull, ctx, args);

    const ctx = {
      auth: {
        getUserIdentity: async () => null,
      },
    };

    await expect(
      handler(ctx, {
        request: {
          kind: "identity",
          contractIds: [CURRENT_WIRE_CONTRACT_ID],
        },
      }),
    ).resolves.toMatchObject({
      identity: null,
      contractId: CURRENT_WIRE_CONTRACT_ID,
    });
  });

  test("rejects an identity offer with no shared wire before reading identity", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (ctx: unknown, args: unknown) => fn.invoke(embedded.pull, ctx, args);
    let reads = 0;

    await expect(
      handler(
        {
          auth: {
            getUserIdentity: async () => {
              reads += 1;
              return null;
            },
          },
        },
        { request: { kind: "identity", contractIds: ["sha256:unknown-a", "sha256:unknown-b"] } },
      ),
    ).rejects.toMatchObject({ data: { code: EMBEDDED_PROTOCOL_MISMATCH } });
    expect(reads).toBe(0);
  });

  test("authorizes causal pages through the captured app-query membership", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (ctx: unknown, callArgs: unknown) => fn.invoke(embedded.pull, ctx, callArgs);
    const causalCalls: Array<Record<string, unknown>> = [];

    await expect(
      handler(
        {
          runQuery: async (
            reference: Record<PropertyKey, unknown>,
            args: Record<string, unknown>,
          ) => {
            if (reference === component.protocol.causalRead) {
              causalCalls.push(args);
              return { effects: [], continueCursor: null, isDone: true };
            }
            if (path(reference) === "documents:read") {
              return {
                embeddedResult: "eligible",
                installation,
                result: null,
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
            }
            throw new Error("Unexpected query.");
          },
        },
        {
          request: {
            kind: "causal",
            functionName: "documents:read",
            args: {},
            runtime: {
              schemaHash: "schema",
              moduleGraphHash: "modules",
              contractId: CURRENT_WIRE_CONTRACT_ID,
            },
            table: "documents",
            rowId: "documents:1",
            field: "body",
            cursor: "cursor:1",
          },
        },
      ),
    ).resolves.toEqual({ effects: [], continueCursor: null, isDone: true });
    expect(causalCalls).toEqual([
      {
        table: "documents",
        rowId: "documents:1",
        field: "body",
        cursor: "cursor:1",
      },
    ]);
  });

  test("delivers a foreign device's effect through pull without an installation round trip", async () => {
    const embedded = defineEmbedded({
      component,
      manifest: {
        documents: { read: { kind: "query", placement: "replicated", visibility: "public" } },
      },
      schema,
    });
    const document = {
      _id: "documents:1",
      _creationTime: 1,
      owner: "owner-1",
      title: "T",
      body: "authored elsewhere",
    };
    const read = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) => await ctx.db.get("documents", branded("documents", document._id)),
    });
    const merge = {
      table: "documents",
      rowId: document._id,
      field: "body",
      kind: "text" as const,
      latestCursor: "000000000000007",
    };
    const componentQueries: string[] = [];
    const ctx = {
      ...documentQueryContext(document),
      runQuery: async (reference: unknown, args: unknown): Promise<unknown> => {
        if (reference === component.protocol.materialize) {
          componentQueries.push("materialize");
          return materializeOverlays(() => document, args);
        }
        if (reference === component.protocol.pull) {
          componentQueries.push("pull");
          return { members: [], changes: [], merge: [merge] };
        }
        if (path(reference) === "documents:read") {
          return await fn.invoke(read, ctx, args);
        }
        throw new Error("Unexpected query.");
      },
    };

    const result = await pageRows(routedQueryCtx(ctx), "documents:read", {});

    expect(result).toMatchObject({ merge: [merge] });
    expect(componentQueries).toEqual(["materialize", "pull"]);
  });

  test("hands the component pull the fields a query disclosed so the rest replicate lazily", async () => {
    const embedded = defineEmbedded({
      component,
      manifest: {
        documents: { read: { kind: "query", placement: "replicated", visibility: "public" } },
      },
      schema,
    });
    const document = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T", body: "" };
    const rowsSeen: unknown[] = [];
    const ctx = {
      ...documentQueryContext(document),
      runQuery: async (reference: unknown, args: unknown): Promise<unknown> => {
        if (reference === component.protocol.materialize) {
          return materializeOverlays(() => document, args);
        }
        if (reference === component.protocol.pull) {
          rowsSeen.push(at(args, "rows"));
          return { members: [], changes: [], merge: [] };
        }
        if (path(reference) === "documents:read") {
          return await fn.invoke(read, ctx, args);
        }
        throw new Error("Unexpected query.");
      },
    };
    const pull = async () => await pageRows(routedQueryCtx(ctx), "documents:read", {});

    let read = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) =>
        (await ctx.db.get("documents", branded("documents", document._id)))?.owner,
    });
    await pull();
    expect(rowsSeen).toEqual([
      [
        expect.objectContaining({
          mergeFields: ["body"],
          mergeKinds: ["text"],
          disclosedFields: [],
        }),
      ],
    ]);

    rowsSeen.length = 0;
    read = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) => await ctx.db.get("documents", branded("documents", document._id)),
    });
    await pull();
    expect(rowsSeen).toEqual([
      [expect.objectContaining({ mergeFields: ["body"], mergeKinds: ["text"] })],
    ]);
    expect(rowsSeen[0]).toEqual([
      expect.not.objectContaining({ disclosedFields: expect.anything() }),
    ]);
  });

  test("reports a causal read outside captured app-query membership as stale", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (ctx: unknown, callArgs: unknown) => fn.invoke(embedded.pull, ctx, callArgs);
    const probe = causalQueryProbe([]);

    await expect(
      handler(probe.ctx, {
        request: {
          kind: "causal",
          functionName: "documents:read",
          args: {},
          runtime: {
            schemaHash: "schema",
            moduleGraphHash: "modules",
            contractId: CURRENT_WIRE_CONTRACT_ID,
          },
          table: "documents",
          rowId: "documents:1",
          field: "body",
          cursor: null,
        },
      }),
    ).resolves.toEqual({ kind: "stale" });
    expect(probe.causalReads).toBe(0);
  });

  test("reports a causal read of an undeclared merge field as stale without reading effects", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (ctx: unknown, callArgs: unknown) => fn.invoke(embedded.pull, ctx, callArgs);
    const probe = causalQueryProbe([
      {
        table: "documents",
        rowId: "documents:1",
        fields: {},
        mergeFields: ["body"],
      },
    ]);

    await expect(
      handler(probe.ctx, {
        request: {
          kind: "causal",
          functionName: "documents:read",
          args: {},
          runtime: {
            schemaHash: "schema",
            moduleGraphHash: "modules",
            contractId: CURRENT_WIRE_CONTRACT_ID,
          },
          table: "documents",
          rowId: "documents:1",
          field: "title",
          cursor: null,
        },
      }),
    ).resolves.toEqual({ kind: "stale" });
    expect(probe.causalReads).toBe(0);
  });

  test("mints an upload URL only for an authenticated exact-current request", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (ctx: unknown, callArgs: unknown) => fn.invoke(embedded.upload, ctx, callArgs);
    let urls = 0;
    await expect(
      handler(
        {
          auth: { getUserIdentity: async () => ({ tokenIdentifier: "user" }) },
          storage: {
            generateUploadUrl: async () => {
              urls += 1;
              return "https://upload.example";
            },
          },
        },
        {
          localStorageId: "local:1",
          sha256: "a".repeat(64),
          size: 0,
          runtime: {
            schemaHash: "schema",
            moduleGraphHash: "modules",
            contractId: CURRENT_WIRE_CONTRACT_ID,
          },
        },
      ),
    ).resolves.toEqual({ uploadUrl: "https://upload.example" });
    expect(urls).toBe(1);
  });

  test("rejects a non-current upload request before authentication or URL allocation", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (ctx: unknown, callArgs: unknown) => fn.invoke(embedded.upload, ctx, callArgs);
    let auth = 0;
    let urls = 0;
    await expect(
      handler(
        {
          auth: {
            getUserIdentity: async () => {
              auth += 1;
              return null;
            },
          },
          storage: {
            generateUploadUrl: async () => {
              urls += 1;
              return "https://upload.example";
            },
          },
        },
        {
          localStorageId: "local:1",
          sha256: "a".repeat(64),
          size: 0,
          runtime: { schemaHash: "schema", moduleGraphHash: "modules", contractId: "sha256:wrong" },
        },
      ),
    ).rejects.toMatchObject({ data: { code: EMBEDDED_PROTOCOL_MISMATCH } });
    expect(auth).toBe(0);
    expect(urls).toBe(0);
  });

  // Waits on main 1bc73fc5 (upload admits an unauthenticated runtime) landing in src/server/define.ts.
  test("allocates an upload URL for an unauthenticated runtime and refuses a malformed request", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (ctx: unknown, callArgs: unknown) => fn.invoke(embedded.upload, ctx, callArgs);
    let urls = 0;
    const ctx = {
      auth: { getUserIdentity: async () => null },
      storage: {
        generateUploadUrl: async () => {
          urls += 1;
          return "https://upload.example";
        },
      },
    };
    const valid = {
      localStorageId: "local:1",
      sha256: "a".repeat(64),
      size: 0,
      runtime: {
        schemaHash: "schema",
        moduleGraphHash: "modules",
        contractId: CURRENT_WIRE_CONTRACT_ID,
      },
    };
    // The wire pushes and pulls for an unauthenticated runtime; the blob its mutation staged is
    // admitted the same way, and the mutation the server replays is what authorizes it.
    await expect(handler(ctx, valid)).resolves.toEqual({ uploadUrl: "https://upload.example" });
    expect(urls).toBe(1);

    for (const request of [
      { ...valid, localStorageId: "" },
      { ...valid, sha256: "A".repeat(64) },
      { ...valid, size: -1 },
      { ...valid, size: 0.5 },
    ]) {
      await expect(handler(ctx, request)).rejects.toMatchObject({
        data: { code: "EMBEDDED_UPLOAD_INVALID" },
      });
    }
    expect(urls).toBe(1);
  });

  test("keeps query transport out of the authored TypeScript surface", () => {
    const embedded = defineEmbedded({ component, schema });
    const query = embedded.replicated.query({
      args: { owner: v.string() },
      returns: v.array(v.string()),
      handler: async (_ctx, args) => [args.owner],
    });
    const mutation = embedded.replicated.mutation({
      args: { title: v.string() },
      returns: v.string(),
      handler: async (_ctx, args) => args.title,
    });

    const queryArgs = JSON.stringify(fn.args(query));
    const mutationArgs = JSON.stringify(fn.args(mutation));
    expect(queryArgs).toContain("owner");
    expect(queryArgs).toContain("embeddedTransport");
    expect(mutationArgs).toContain("title");
    expect(mutationArgs).not.toContain("embeddedTransport");
  });

  test("discloses every row the handler read", async () => {
    const embedded = defineEmbedded({ component, schema });
    const document = {
      _id: "documents:1",
      _creationTime: 1,
      owner: "owner-1",
      title: "Visible",
      body: "body",
    };
    const authorization = {
      _id: "documents:2",
      _creationTime: 2,
      owner: "owner-1",
      title: "Private",
      body: "secret",
    };
    const query = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) => {
        const returned = await ctx.db.get("documents", branded("documents", document._id));
        await ctx.db.get("documents", branded("documents", authorization._id));
        return {
          copied: { ...returned },
          partial: { _id: authorization._id, _creationTime: authorization._creationTime },
        };
      },
    });
    const rows = new Map([
      [document._id, document],
      [authorization._id, authorization],
    ]);
    const result = await fn.invoke(
      query,
      {
        db: {
          get: async (_table: string, id: string) => rows.get(id) ?? null,
          normalizeId: () => null,
        },
        meta: {
          getFunctionMetadata: async () => ({
            name: "documents:read",
            componentPath: "",
            type: "query" as const,
            visibility: "public" as const,
          }),
        },
        runQuery: async (reference: unknown, args: unknown) =>
          reference === component.protocol.materialize
            ? materializeOverlays((id) => rows.get(id), args)
            : "components/embedded",
      },
      {
        embeddedTransport: {
          installation,
          stack: [],
        },
      },
    );

    expect(result).toMatchObject({ embeddedResult: "eligible" });
    expect(at(result, "rows")).toEqual([
      {
        table: "documents",
        rowId: document._id,
        fields: {
          _id: document._id,
          _creationTime: document._creationTime,
          owner: document.owner,
          title: document.title,
          body: document.body,
        },
        mergeFields: ["body"],
        mergeKinds: ["text"],
      },
      {
        table: "documents",
        rowId: authorization._id,
        fields: {
          _id: authorization._id,
          _creationTime: authorization._creationTime,
          owner: authorization.owner,
          title: authorization.title,
          body: authorization.body,
        },
        mergeFields: ["body"],
        mergeKinds: ["text"],
      },
    ]);
  });

  test("builds only the merge fields its handler reads", async () => {
    const hosted = { _id: "documents:1", _creationTime: 1, owner: "owner-1" };
    const hydrated: Record<string, unknown> = { title: "title", body: "body" };
    const materializeCalls: unknown[] = [];
    const run = async (readBody: boolean) => {
      const embedded = defineEmbedded({ component, schema });
      const query = embedded.replicated.query({
        args: {},
        returns: v.any(),
        handler: async (ctx) => {
          const document = await ctx.db.get("documents", branded("documents", hosted._id));
          return readBody ? { body: document?.body } : document?.owner;
        },
      });
      return await fn.invoke(
        query,
        {
          ...documentQueryContext(hosted),
          runQuery: async (reference: unknown, args: unknown) => {
            if (reference !== component.protocol.materialize) return "components/embedded";
            materializeCalls.push(args);
            return materializeOverlays(() => hydrated, args);
          },
        },
        {
          embeddedTransport: { installation, stack: [] },
        },
      );
    };

    const selected = await run(true);
    expect(at(materializeCalls.at(-1), "rows", 0, "fields")).toEqual(["body"]);
    expect(selected).toMatchObject({ result: { body: "body" } });

    const callsBeforeOwner = materializeCalls.length;
    const owner = await run(false);
    expect(materializeCalls.length).toBe(callsBeforeOwner);
    expect(owner).toMatchObject({ result: "owner-1" });

    const listEmbedded = defineEmbedded({ component, schema });
    const listQuery = listEmbedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) =>
        (await ctx.db.query("documents").collect()).map((document) => document.title),
    });
    const largeRows = Array.from({ length: 8 }, (_, index) => ({
      _id: `documents:${index + 1}`,
      _creationTime: index + 1,
      owner: "owner-1",
      title: `title-${index + 1}`,
      body: "body-history-".repeat(10_000),
    }));
    const listResult = await fn.invoke(
      listQuery,
      {
        db: {
          get: async () => null,
          normalizeId: () => null,
          query: () => ({ collect: async () => largeRows }),
        },
        meta: {
          getFunctionMetadata: async () => ({
            name: "documents:list",
            componentPath: "",
            type: "query" as const,
            visibility: "public" as const,
          }),
        },
        runQuery: async (reference: unknown) => {
          if (reference === component.protocol.pull) return { changes: [], merge: [], members: [] };
          throw new Error("title-only list must not hydrate body histories");
        },
      },
      { embeddedTransport: { installation, stack: [] } },
    );
    expect(listResult).toMatchObject({
      result: largeRows.map(({ title }) => title),
      rows: largeRows.map(({ _id, _creationTime, owner, title }) => ({
        table: "documents",
        rowId: _id,
        fields: { _id, _creationTime, owner, title },
        // Replication covers every declared field; the disclosed `fields` above never hydrate body.
        mergeFields: ["body"],
        mergeKinds: ["text"],
        disclosedFields: [],
      })),
    });
  });

  test("completes results without returned documents outside the component", async () => {
    const embedded = defineEmbedded({ component, schema });
    const query = embedded.replicated.query({
      args: {},
      returns: v.string(),
      handler: async () => "ready",
    });
    let componentCalls = 0;
    const ctx = routedQueryCtx({
      db: {
        get: async () => null,
        normalizeId: (table: string, id: string) => (table === "documents" ? id : null),
      },
      meta: {
        getFunctionMetadata: async () => ({
          name: "documents:read",
          componentPath: "",
          type: "query" as const,
          visibility: "public" as const,
        }),
      },
      runQuery: async (reference: unknown, args: unknown) => {
        if (path(reference) === "documents:read") return await fn.invoke(query, ctx, args);
        componentCalls += 1;
        throw new Error("Plain query results must not enter the component.");
      },
    });
    const result = await pageRows(ctx, "documents:read", {});

    expect(componentCalls).toBe(0);
    expect(result).toMatchObject({
      members: [],
      changes: [],
      merge: [],
    });
  });

  test("discloses every row a projecting query read as a page member", async () => {
    const embedded = defineEmbedded({ component, schema });
    const document = {
      _id: "documents:1",
      _creationTime: 1,
      owner: "owner-1",
      title: "Visible",
      body: "body",
    };
    const query = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) => {
        const value = await ctx.db.get("documents", branded("documents", document._id));
        return { id: at(value, "_id"), headline: at(value, "title") };
      },
    });
    const ctx = routedQueryCtx({
      ...documentQueryContext(document),
      runQuery: async (reference: unknown, args: unknown) => {
        if (reference === component.protocol.materialize) {
          return materializeOverlays(() => document, args);
        }
        if (reference === component.protocol.pull) {
          return await fn.invoke(
            componentPull,
            { db: { query: () => ({ withIndex: () => ({ unique: async () => null }) }) } },
            args,
          );
        }
        if (path(reference) === "documents:read") return await fn.invoke(query, ctx, args);
        return "components/embedded";
      },
    });
    const result = await pageRows(ctx, "documents:read", {});

    expect(at(result, "members")).toEqual([{ table: "documents", rowId: document._id }]);
    expect(at(result, "changes")).toMatchObject([
      { op: "put", table: "documents", rowId: document._id },
    ]);
    expect(at(result, "result")).toEqual({ id: document._id, headline: document.title });
    expect(at(result, "resultRows")).toEqual([]);
  });

  test("hydrates collaborative values that are absent from the hosted row", async () => {
    const materializedSchema = defineEmbeddedSchema({
      documents: replicatedTable({
        body: e.doc(v.record(v.string(), v.any())),
        slug: v.string(),
        title: e.text(),
        updatedAt: v.number(),
      }),
    });
    const embedded = defineEmbedded({ component, schema: materializedSchema });
    const hosted = {
      _id: "documents:1",
      _creationTime: 1,
      slug: "untitled",
      updatedAt: 2,
    };
    const query = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) => {
        const document = await ctx.db.get("documents", branded("documents", hosted._id));
        return document === null
          ? null
          : { body: document.body, slug: document.slug, title: document.title };
      },
    });
    const materializeCalls: unknown[] = [];

    const result = await fn.invoke(
      query,
      {
        ...documentQueryContext(hosted),
        runQuery: async (reference: unknown, args: unknown) => {
          if (reference !== component.protocol.materialize) return "components/embedded";
          materializeCalls.push(args);
          return [
            {
              table: "documents",
              rowId: hosted._id,
              values: { body: { blocks: [] }, title: "what" },
            },
          ];
        },
      },
      {
        embeddedTransport: {
          installation,
          stack: [],
        },
      },
    );

    expect(hosted).not.toHaveProperty("title");
    expect(hosted).not.toHaveProperty("body");
    expect(materializeCalls).toEqual([
      {
        rows: [{ table: "documents", rowId: hosted._id, fields: ["body", "title"] }],
      },
    ]);
    expect(result).toMatchObject({
      embeddedResult: "eligible",
      result: { body: { blocks: [] }, slug: "untitled", title: "what" },
      rows: [
        {
          table: "documents",
          rowId: hosted._id,
          fields: { ...hosted, body: { blocks: [] }, title: "what" },
          mergeFields: ["body", "title"],
          mergeKinds: ["doc", "text"],
        },
      ],
    });
  });

  const pullChanges = (
    result: unknown,
  ): { changes: Array<{ plainHash: string; fields: unknown }> } => {
    const changes = at(result, "changes");
    if (!Array.isArray(changes)) throw new Error("component pull returned no changes");
    return {
      changes: changes.map((change) => {
        const plainHash = at(change, "plainHash");
        if (typeof plainHash !== "string") throw new Error("pull change has no plain hash");
        return { plainHash, fields: at(change, "fields") };
      }),
    };
  };
  const runComponentPull = async (
    rows: Array<{
      table: string;
      rowId: string;
      fields: unknown;
      mergeFields: string[];
      mergeKinds: ("count" | "doc" | "set" | "text")[];
    }>,
  ): Promise<{ changes: Array<{ plainHash: string; fields: unknown }> }> =>
    pullChanges(
      await fn.invoke(
        componentPull,
        {
          db: {
            query: () => ({
              withIndex: () => ({ unique: async () => null }),
            }),
          },
        },
        {
          runtime: {
            moduleGraphHash: "modules",
            contractId: CURRENT_WIRE_CONTRACT_ID,
            schemaHash: "schema",
          },
          rows,
        },
      ),
    );

  test("excludes declared merge materializations from the plain pull hash", async () => {
    const base = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T", body: "v1" };
    const [{ plainHash }] = (
      await runComponentPull([
        {
          table: "documents",
          rowId: "documents:1",
          fields: base,
          mergeFields: ["body"],
          mergeKinds: ["text"],
        },
      ])
    ).changes;
    expect(plainHash).toBe(await hashDocument(base, ["body"]));
  });

  test("moves the plain pull hash for a plain or mixed edit", async () => {
    const before = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T", body: "v1" };
    const plainEdit = { ...before, title: "T2" };
    const mixedEdit = { ...before, title: "T2", body: "v2" };
    const hashOf = async (fields: unknown) =>
      (
        await runComponentPull([
          {
            table: "documents",
            rowId: "documents:1",
            fields,
            mergeFields: ["body"],
            mergeKinds: ["text"],
          },
        ])
      ).changes.map((change) => change.plainHash);
    const hashBefore = await hashOf(before);
    expect(hashBefore).toHaveLength(1);
    expect(await hashOf(plainEdit)).not.toEqual(hashBefore);
    expect(await hashOf(mixedEdit)).not.toEqual(hashBefore);
    expect(await hashOf(mixedEdit)).toEqual(await hashOf(plainEdit));
  });

  const cacheRuntime = {
    moduleGraphHash: "modules",
    contractId: CURRENT_WIRE_CONTRACT_ID,
    schemaHash: "schema",
  };
  const cacheCtx = queryCtx({
    runQuery: async () => {
      throw new Error("Retained-result matcher must not enter the component.");
    },
  });
  const skeletonOf = async (
    authored: unknown,
    rows: Array<{ table: string; rowId: string; fields: unknown }>,
  ) =>
    await completeQueryRows(
      cacheCtx,
      component,
      cacheRuntime,
      rows.map((row) => ({ ...row, mergeFields: [], mergeKinds: [] })),
      authored,
    );

  /**
   * A result's skeleton keeps every value as the handler returned it but each complete document a
   * row the query read holds, matched by `_id` and fields, never by shape: that one becomes null
   * and is named by its RFC 6901 pointer (`~` as `~0`, `/` as `~1`), in the order a walk of the
   * result meets it. A partial projection, a scalar, and a hosted id string stay where they are.
   */
  test("a result's skeleton nulls each complete document it read, named by its pointer", async () => {
    type Row = { readonly path: string; readonly table: string; readonly rowId: string };
    type Node = { readonly value: unknown; readonly rows: (pointer: string) => Row[] };
    await hegel.testAsync(async (tc) => {
      const docs = Array.from(
        { length: tc.draw(gs.integers({ minValue: 1, maxValue: 3 })) },
        (_, index) => ({
          _id: `documents:${index + 1}`,
          _creationTime: tc.draw(gs.integers({ minValue: 1, maxValue: 3 })),
          title: tc.draw(gs.sampledFrom(["same", "T", ""])),
        }),
      );
      const keys = gs.sampledFrom(["a", "a/b", "c~d", "~1", "items"]);
      const escape = (key: string) => key.replaceAll("~", "~0").replaceAll("/", "~1");
      const node = (depth: number): Node => {
        const kind = tc.draw(gs.integers({ minValue: 0, maxValue: depth > 0 ? 5 : 3 }));
        if (kind === 0) {
          const value = tc.draw(gs.oneOf<unknown>(gs.integers(), gs.just("documents:zzz")));
          return { value, rows: () => [] };
        }
        if (kind === 1) {
          const doc = tc.draw(gs.sampledFrom(docs));
          return {
            value: doc,
            rows: (pointer) => [{ path: pointer, table: "documents", rowId: doc._id }],
          };
        }
        if (kind === 2) {
          const { title: _, ...projection } = tc.draw(gs.sampledFrom(docs));
          return { value: projection, rows: () => [] };
        }
        if (kind === 3) return { value: null, rows: () => [] };
        const children = Array.from(
          { length: tc.draw(gs.integers({ minValue: 0, maxValue: 3 })) },
          () => node(depth - 1),
        );
        if (kind === 4) {
          return {
            value: children.map((child) => child.value),
            rows: (pointer) =>
              children.flatMap((child, index) => child.rows(`${pointer}/${index}`)),
          };
        }
        const named = new Map(children.map((child) => [tc.draw(keys), child]));
        return {
          value: Object.fromEntries([...named].map(([key, child]) => [key, child.value])),
          rows: (pointer) =>
            [...named].flatMap(([key, child]) => child.rows(`${pointer}/${escape(key)}`)),
        };
      };
      const root = node(3);
      const expected = root.rows("");
      const matched = new Set(expected.map((row) => row.path));
      const nulled = (value: unknown, pointer: string): unknown =>
        matched.has(pointer)
          ? null
          : Array.isArray(value)
            ? value.map((item, index) => nulled(item, `${pointer}/${index}`))
            : typeof value === "object" && value !== null
              ? Object.fromEntries(
                  Object.entries(value).map(([key, item]) => [
                    key,
                    nulled(item, `${pointer}/${escape(key)}`),
                  ]),
                )
              : value;
      const { result, resultRows } = await skeletonOf(
        root.value,
        docs.map((doc) => ({ table: "documents", rowId: doc._id, fields: doc })),
      );
      expect(resultRows).toEqual(expected);
      expect(result).toEqual(nulled(root.value, ""));
    }, settings(200));
  });

  test("fails an oversized encoded result with the member-page bound", async () => {
    const doc = { _id: "documents:1", _creationTime: 1, title: "T" };
    const items = Array.from({ length: 1_025 }, () => doc);
    await expect(
      skeletonOf({ items }, [{ table: "documents", rowId: "documents:1", fields: doc }]),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
  });

  const replayHarness = async (
    effects: Array<Record<string, unknown>>,
    handler: (ctx: ReplayCtx) => Promise<unknown>,
    identity: { tokenIdentifier: string } | null = null,
    seedRows?: Array<Record<string, unknown>>,
    reads: unknown[] = [],
    inserts: Array<{ mutationId: string; ordinal: number; table: string; localId?: string }> = [],
    schemaDefinition: EmbeddedSchema = schema,
    registered?: (embedded: ReturnType<typeof defineEmbedded>) => {
      readonly mutation: Parameters<typeof fn.invoke>[0];
      readonly args: Record<string, unknown>;
    },
    stale = false,
  ) => {
    const commit = protocol("commit");
    const cut = protocol("cut");
    const writer = protocol("writer");
    const edit = protocol("edit");
    const replayComponent = componentApi({
      protocol: {
        installation: {},
        pull: componentPullReference,
        commit,
        cut,
        writer,
        edit,
        materialize: componentMaterializeReference,
      },
      rev: {
        create: child("rev/create"),
        get: {},
      },
      merge: { remove: componentMergeRemoveReference },
      rows: { changed: componentRowsChangedReference },
    });
    const rowId = "counters:1";
    const rows = new Map<string, Record<string, unknown>>(
      (seedRows ?? [{ _id: rowId, _creationTime: 1, owner: "o", value: 0 }]).map((seedRow) => [
        String(seedRow._id),
        { ...seedRow },
      ]),
    );
    const patches: Array<Record<string, unknown>> = [];
    const commits: Array<Record<string, unknown>> = [];
    const edits: Array<Record<string, unknown>> = [];
    let materializes = 0;
    const envelope = {
      replicaId: "0123456789abcdef0123456789abcdef",
      commitSeq: 1n,
      consumedSeq: 0n,
      mutationId: "mutation-1",
      replayId: "replay-1",
      logicalFingerprint: "client-supplied-forged",
      runtime: {
        moduleGraphHash: "modules",
        contractId: CURRENT_WIRE_CONTRACT_ID,
        schemaHash: "schema",
      },
      mutationTime: 1,
      randomSeed: "seed",
      reads,
      inserts,
      schedules: [],
      uploads: [],
      merge: effects,
      revisionCheckpoints: [],
      afterImages: [],
    };
    const settlementStub = {
      mutationId: "mutation-1",
      outcome: "applied",
      result: null,
      inserts: [],
      schedules: [],
      uploads: [],
      merge: [],
      authoritative: [],
    };
    const ctx = {
      auth: { getUserIdentity: async () => identity },
      db: {
        get: async (_table: string, id: string) => {
          const found = rows.get(id);
          return found ? { ...found } : null;
        },
        insert: async (table: string, value: Record<string, unknown>) => {
          const id = `${table}:hosted-${rows.size + 1}`;
          rows.set(id, { ...value, _id: id, _creationTime: rows.size + 1 });
          return id;
        },
        patch: async (table: string, id: string, partial: Record<string, unknown>) => {
          patches.push({ table, id, ...partial });
          Object.assign(rows.get(id) ?? {}, partial);
        },
        normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
        query: (table: string) => ({
          withIndex: () => ({
            order: () => ({
              take: async (limit: number) =>
                [...rows.values()]
                  .filter((row) => String(row._id).startsWith(`${table}:`))
                  .slice(0, limit)
                  .map((row) => ({ ...row })),
            }),
          }),
        }),
      },
      meta: {
        getFunctionMetadata: async () => ({
          name: "counters:bump",
          componentPath: "",
          type: "mutation" as const,
          visibility: "public" as const,
        }),
        getRequestMetadata: async () => ({ requestId: "request-1" }),
      },
      scheduler: {},
      storage: {},
      runQuery: async (reference: unknown, args: unknown) => {
        // A row the run makes that no carried seed names is seeded by the field's hosted writer.
        if (reference === writer) {
          const group = new Uint8Array(24);
          group.fill(0x5e, 0, 16);
          return { group: group.buffer, lineage: new ArrayBuffer(32) };
        }
        if (reference === cut) {
          // Every carried group here names an empty context: its cut is the empty field.
          const { kind, update, indexes, rowId, field } = forged<{
            kind: "count" | "doc" | "set" | "text";
            update: ArrayBuffer | undefined;
            indexes: number[];
            rowId: string;
            field: string;
          }>(args);
          // A write no group carries is judged against the field as the deployment holds it.
          if (update === undefined) return { value: rows.get(rowId)?.[field], scalars: [] };
          const carried = Frame.decode(new Uint8Array(update));
          const base = new FieldEngine(carried.lineage).at(kind, carried);
          return {
            value: base?.value,
            scalars: indexes.map(() => null),
            ...(stale ? { stale } : {}),
          };
        }
        if (reference !== componentMaterializeReference) return null;
        materializes += 1;
        return materializeOverlays((id) => rows.get(id), args);
      },
      runMutation: async (reference: unknown, args: Record<string, unknown>) => {
        if (reference === componentMergeRemoveReference) {
          Object.assign(rows.get(String(args.rowId)) ?? {}, { value: 41 });
          return null;
        }
        if (reference === commit) {
          commits.push(args);
          return settlementStub;
        }
        // The hosted writer's seed of a row the run made that no device seed names.
        if (reference === edit) {
          edits.push(args);
          const added: AuthoredOperation = {
            type: "setAdd",
            address: null,
            value: { kind: "string", value: "a" },
          };
          return { update: frame(ACTOR, 0n, [], [added]).bytes.slice().buffer };
        }
        if (reference === componentRowsChangedReference) return null;
        throw new Error("Unexpected component mutation during replay.");
      },
    };
    const embedded = defineEmbedded({ component: replayComponent, schema: schemaDefinition });
    const target = registered?.(embedded) ?? {
      mutation: embedded.replicated.mutation({
        args: {},
        handler: forged<(ctx: unknown) => Promise<unknown>>(handler),
      }),
      args: {},
    };
    const result = await fn.invoke(target.mutation, ctx, {
      ...target.args,
      embeddedReplay: envelope,
    });
    return { result, patches, commits, edits, materializes, rowId };
  };

  let effectOrdinal = 0;
  /** The group a device authored for one field's edits, carried as the effect a replay consumes. */
  const groupEffect = async (
    table: string,
    rowId: string,
    field: string,
    kind: "doc" | "text" | "count" | "set",
    operations: AuthoredOperation[],
  ) => await applyEffect(table, rowId, field, kind, groupBytes(operations));
  const groupBytes = (operations: AuthoredOperation[]) =>
    frame(ACTOR, BigInt(effectOrdinal), [], operations).bytes;
  const countEffect = async (rowId: string, delta: number) =>
    await groupEffect("counters", rowId, "value", "count", [
      { type: "countAdd", address: null, delta: BigInt(delta) },
    ]);

  const applyEffect = async (
    table: string,
    rowId: string,
    field: string,
    kind: "doc" | "text" | "count" | "set",
    bytes: Uint8Array,
  ) => {
    effectOrdinal += 1;
    const payload = bytes.slice().buffer;
    return {
      effectId: `effect:${effectOrdinal}`,
      actorId: "00000000000000000000000000000007",
      table,
      rowId,
      field,
      kind,
      payload,
      hash: await bytesHash(payload),
      intent: { op: "merge" as const, updateHash: await bytesHash(payload) },
    };
  };

  test("replays each declared root's carried group at its editor's first edit, as the bytes the device authored", async () => {
    const rowId = "roots:1";
    const encoder = new TextEncoder();
    const effects = [
      await groupEffect("roots", rowId, "doc", "doc", [
        {
          type: "mapAssign",
          address: null,
          key: encoder.encode("k"),
          value: { kind: "string", value: "v" },
        },
      ]),
      await groupEffect("roots", rowId, "text", "text", [
        { type: "textInsert", address: null, after: null, text: encoder.encode("t") },
      ]),
      await groupEffect("roots", rowId, "count", "count", [
        { type: "countAdd", address: null, delta: 1n },
      ]),
      await groupEffect("roots", rowId, "set", "set", [
        { type: "setAdd", address: null, value: { kind: "string", value: "m" } },
      ]),
    ];
    const { commits } = await replayHarness(
      effects,
      async (ctx) => {
        await ctx.db.patch("roots", rowId, { doc: { k: "v" }, text: "t", count: 1, set: ["m"] });
        return null;
      },
      null,
      [
        {
          _id: rowId,
          _creationTime: 1,
          owner: "owner",
          doc: {},
          text: "",
          count: 0,
          set: [],
        },
      ],
      [],
      [],
      opaqueRootSchema,
    );
    const request = fields(at(commits, 0, "request"));
    const committed = listed(request.merge);
    expect(committed).toHaveLength(4);
    for (const [index, effect] of effects.entries()) {
      expect(committed[index]).toMatchObject({
        effectId: effect.effectId,
        field: effect.field,
        intent: effect.intent,
        kind: effect.kind,
        actorId: effect.actorId,
      });
      expect(new Uint8Array(bytes(at(committed, index, "payload")))).toEqual(
        new Uint8Array(effect.payload),
      );
    }
  });

  test("refuses a set member outside the declared member schema before it reaches the component", async () => {
    const rowId = "roots:1";
    const seed = [
      { _id: rowId, _creationTime: 1, owner: "owner", doc: {}, text: "", count: 0, set: [] },
    ];
    const member = async (value: MergeValue) => {
      const update = frame(ACTOR, 0n, [], [{ type: "setAdd", address: null, value }]).bytes;
      const effect = await applyEffect("roots", rowId, "set", "set", update);
      return await replayHarness(
        [effect],
        async (ctx) => {
          await ctx.db.patch("roots", rowId, { set: ["ok"] });
          return null;
        },
        null,
        seed,
        [],
        [],
        opaqueRootSchema,
      );
    };
    await expect(
      member({ kind: "object", entries: [{ key: "a", value: { kind: "string", value: "x" } }] }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError &&
        error.data.code === "EMBEDDED_INADMISSIBLE" &&
        error.data.refusal === "memberSchemaMismatch",
    );
    const { commits } = await member({ kind: "string", value: "ok" });
    expect(commits).toHaveLength(1);
  });

  /**
   * A collaborative write the device committed without carrying its group would settle applied
   * and land nowhere: the deployment authors no group for a replay. So a replayed write no group
   * carries is refused `EMBEDDED_MERGE_EFFECT` when it changes the field from what the deployment
   * holds, and applies, authoring nothing, when it leaves the field as it stands.
   */
  test("a replayed collaborative write no group carries is refused unless it leaves the field as it stands", async () => {
    await hegel.testAsync(async (tc) => {
      const field = tc.draw(gs.sampledFrom(["count", "text", "set"] as const));
      const held = {
        count: tc.draw(gs.integers({ minValue: -3, maxValue: 3 })),
        text: tc.draw(gs.text({ alphabet: "ab", maxSize: 3 })),
        set: [...new Set(tc.draw(gs.arrays(gs.sampledFrom(["a", "b", "c"]), { maxSize: 3 })))],
      };
      const keeps = tc.draw(gs.booleans());
      const written = keeps
        ? held[field]
        : field === "count"
          ? held.count + tc.draw(gs.sampledFrom([-2, -1, 1, 2]))
          : field === "text"
            ? `${held.text}${tc.draw(gs.text({ alphabet: "xy", minSize: 1, maxSize: 2 }))}`
            : [...held.set, "d"];
      const rowId = "roots:1";
      const seed = [{ _id: rowId, _creationTime: 1, owner: "owner", doc: {}, ...held }];
      const replay = replayHarness(
        [],
        async (ctx) => {
          await ctx.db.patch("roots", rowId, { [field]: written });
          return null;
        },
        null,
        seed,
        [],
        [],
        opaqueRootSchema,
      );
      if (keeps) {
        const { commits } = await replay;
        expect(commits).toHaveLength(1);
        expect(fields(at(commits, 0, "request")).merge).toHaveLength(0);
      } else
        await expect(replay).rejects.toSatisfy(
          (error: unknown) =>
            error instanceof ConvexError && error.data.code === "EMBEDDED_MERGE_EFFECT",
        );
    }, settings(40));
  });

  test("a carried group must be the one the handler's verbs author: any other is refused, typed", async () => {
    const rowId = "documents:1";
    const encoder = new TextEncoder();
    const insert = (text: string) => ({
      type: "textInsert" as const,
      address: null,
      after: null,
      text: encoder.encode(text),
    });
    const edit = async (ctx: ReplayCtx) => {
      await ctx.db.patch("documents", rowId, { body: "ab" });
      return null;
    };
    const { commits } = await replayHarness(
      [await groupEffect("documents", rowId, "body", "text", [insert("ab")])],
      edit,
      null,
      [documentRow("")],
    );
    expect(commits).toHaveLength(1);
    for (const operations of [[insert("xy")], [insert("ab"), insert("c")]]) {
      await expect(
        replayHarness(
          [await groupEffect("documents", rowId, "body", "text", operations)],
          edit,
          null,
          [documentRow("")],
        ),
      ).rejects.toSatisfy(
        (error: unknown) =>
          error instanceof ConvexError &&
          error.data.code === "EMBEDDED_MERGE_EFFECT" &&
          /not the one the mutation's write authors/.test(String(error.data.message)),
      );
    }
  });

  test("a carried group whose cut predates the checkpoint is judged by its admission alone", async () => {
    const rowId = "documents:1";
    const encoder = new TextEncoder();
    const carried = await groupEffect("documents", rowId, "body", "text", [
      { type: "textInsert", address: null, after: null, text: encoder.encode("xy") },
    ]);
    const edit = async (ctx: ReplayCtx) => {
      await ctx.db.patch("documents", rowId, { body: "ab" });
      return null;
    };
    const stale = async (cutStale: boolean) =>
      await replayHarness(
        [carried],
        edit,
        null,
        [documentRow("")],
        [],
        [],
        schema,
        undefined,
        cutStale,
      ).then(
        ({ commits }) => commits.length,
        (error: unknown) => (error instanceof ConvexError ? error.data.code : String(error)),
      );
    // At or after the checkpoint's cut the group must be the one the handler's write compiles to.
    expect(await stale(false)).toBe("EMBEDDED_MERGE_EFFECT");
    expect(await stale(true)).toBe(1);
  });

  test("a write into an empty text inserts at its start", async () => {
    const rowId = "documents:1";
    const encoder = new TextEncoder();
    const effect = await groupEffect("documents", rowId, "body", "text", [
      { type: "textInsert", address: null, after: null, text: encoder.encode("ab") },
    ]);
    const { commits } = await replayHarness(
      [effect],
      async (ctx) => {
        await ctx.db.patch("documents", rowId, { body: "ab" });
        return null;
      },
      null,
      [documentRow("")],
    );
    expect(commits).toHaveLength(1);
  });

  test("materializes one row once for every read in a mutation transaction", async () => {
    const rowId = "counters:1";
    const { materializes } = await replayHarness([await countEffect(rowId, 1)], async (ctx) => {
      const read = await ctx.db.get("counters", rowId);
      await ctx.db.patch("counters", rowId, { value: Number(at(read, "value")) + 1 });
      await ctx.db.get("counters", rowId);
      return null;
    });
    expect(materializes).toBe(1);
  });

  test("re-materializes after a nested component mutation moves causal state", async () => {
    const rowId = "counters:1";
    const observed: unknown[] = [];
    const { materializes } = await replayHarness([], async (ctx) => {
      observed.push(at(await ctx.db.get("counters", rowId), "value"));
      await ctx.runMutation(componentMergeRemoveReference, { table: "counters", rowId });
      observed.push(at(await ctx.db.get("counters", rowId), "value"));
      return null;
    });
    expect(observed).toEqual([0, 41]);
    expect(materializes).toBe(2);
  });

  test("keeps only plain-write rows in applied authoritative for a mixed mutation", async () => {
    const mergeRow = "counters:1";
    const plainRow = "counters:2";
    const { commits } = await replayHarness(
      [await countEffect(mergeRow, 1)],
      async (ctx) => {
        await ctx.db.patch("counters", mergeRow, { value: 1 });
        await ctx.db.patch("counters", plainRow, { owner: "z" });
        return null;
      },
      null,
      [
        { _id: mergeRow, _creationTime: 1, owner: "o", value: 0 },
        { _id: plainRow, _creationTime: 2, owner: "o", value: 0 },
      ],
    );
    const request = fields(at(commits, 0, "request"));
    expect(request.merge).toHaveLength(1);
    expect(request.changes).toEqual([
      expect.objectContaining({ op: "put", table: "counters", rowId: plainRow }),
    ]);
  });

  /** A client authors an insert's seed effect before any hosted id exists, so it addresses the row
   *  by the local id it allocated. The replay must bind that address to the id `ctx.db.insert`
   *  returned, and commit the effect under the hosted id the component keys its state by. */
  const seedEffect = async (
    table: string,
    rowId: string,
    field: string,
    kind: "text" | "count" | "set",
    value: unknown,
  ) => {
    effectOrdinal += 1;
    const payload = new TextEncoder().encode(`seed:${effectOrdinal}`).buffer;
    return {
      effectId: `effect:${effectOrdinal}`,
      actorId: "73656564000000000000000000000001",
      table,
      rowId,
      field,
      kind,
      payload,
      hash: await bytesHash(payload),
      intent: { op: "initialize" as const, value },
    };
  };

  test("settles a client insert whose merge field is seeded under its local row id", async () => {
    const local = "documents|e8bfe87b057ef60e0000000000000000";
    const { result, commits } = await replayHarness(
      [await seedEffect("documents", local, "body", "text", "seed")],
      async (ctx) => {
        await ctx.db.insert("documents", { owner: "o", title: "T", body: "seed" });
        return null;
      },
      null,
      [],
      [],
      [{ mutationId: "mutation-1", ordinal: 0, table: "documents" }],
    );
    expect(result).toMatchObject({ outcome: "applied", mutationId: "mutation-1" });
    const request = fields(at(commits, 0, "request"));
    const committed = at(request, "merge");
    const inserted = at(request, "settlement", "inserts");
    expect(committed).toHaveLength(1);
    expect(inserted).toHaveLength(1);
    // The component keys mergeFields by rowId, so the effect must arrive under the hosted id.
    expect(at(committed, 0, "rowId")).toBe(at(inserted, 0, "id"));
    expect(at(committed, 0, "rowId")).not.toBe(local);
  });

  test("settles an insert when an empty merge field has no wire initializer", async () => {
    const local = "counters|e8bfe87b057ef60e0000000000000000";
    const { commits, result } = await replayHarness(
      [await seedEffect("counters", local, "members", "set", ["member"])],
      async (ctx) => {
        await ctx.db.insert("counters", { members: ["member"], owner: "o", value: 0 });
        return null;
      },
      null,
      [],
      [],
      [{ mutationId: "mutation-1", ordinal: 0, table: "counters" }],
    );
    expect(result).toMatchObject({ outcome: "applied", mutationId: "mutation-1" });
    const request = fields(at(commits, 0, "request"));
    expect(request.merge).toMatchObject([{ field: "members", rowId: expect.any(String) }]);
    expect(at(request, "settlement", "inserts")).toHaveLength(1);
  });

  /**
   * A run can insert a row the device never did — a block another writer removed, made again —
   * ahead of the device's own insert. The device's seed then binds to the run's row holding the
   * value it seeds, never to whichever comes first, and the run's other row is the deployment's.
   */
  test("binds a seed to the run's row holding its value when the run inserts another first", async () => {
    const local = "counters|cccc0000000000000000000000000000";
    const { result, commits } = await replayHarness(
      [await seedEffect("counters", local, "members", "set", ["mine"])],
      async (ctx) => {
        await ctx.db.insert("counters", { members: [], owner: "o", value: 0 });
        await ctx.db.insert("counters", { members: ["mine"], owner: "o", value: 0 });
        return null;
      },
      null,
      [],
      [],
      [{ mutationId: "mutation-1", ordinal: 0, table: "counters", localId: local }],
    );
    expect(result).toMatchObject({ outcome: "applied", mutationId: "mutation-1" });
    const request = fields(at(commits, 0, "request"));
    const inserted = at(request, "settlement", "inserts");
    expect(inserted).toHaveLength(1);
    // The run's second row, the one holding the value the device seeded.
    expect(at(inserted, 0, "id")).toBe("counters:hosted-2");
    const committed = at(request, "merge");
    expect(committed).toHaveLength(1);
    expect(at(committed, 0, "rowId")).toBe(at(inserted, 0, "id"));
  });

  /**
   * Over drawn runs that insert rows the device never did before, between and after the device's
   * own, with drawn seeded values (two rows may hold equal ones): every device insert binds to a
   * run row holding every value it seeded, no two device inserts bind to one run row, and every
   * row the run made carries the seed of the value it holds, so the device and the deployment
   * converge on the run's rows.
   */
  test("a device's seeds bind to run rows holding their values, one row each, over drawn runs", async () => {
    const MEMBERS = [["a"], ["b"], ["a", "b"]] as const;
    await hegel.testAsync(async (tc) => {
      const member = gs.sampledFrom(MEMBERS.map((each) => [...each]));
      const device = tc.draw(gs.arrays(member, { minSize: 1, maxSize: 3 }));
      const extras = tc.draw(gs.arrays(member, { minSize: 1, maxSize: 3 }));
      // Each extra row lands before the device row at its drawn place, or after them all.
      const places = extras.map(() =>
        tc.draw(gs.integers({ minValue: 0, maxValue: device.length })),
      );
      const run: string[][] = [];
      for (let index = 0; index <= device.length; index += 1) {
        extras.forEach((value, extra) => {
          if (places[extra] === index) run.push(value);
        });
        const own = device[index];
        if (own !== undefined) run.push(own);
      }
      const locals = device.map(
        (_, ordinal) => `counters|${(ordinal + 1).toString(16).padStart(32, "d")}`,
      );
      const seeds = await Promise.all(
        device.map((value, ordinal) =>
          seedEffect("counters", locals[ordinal] ?? "", "members", "set", value),
        ),
      );
      const { result, commits, edits } = await replayHarness(
        seeds,
        async (ctx) => {
          for (const members of run) {
            await ctx.db.insert("counters", { members, owner: "o", value: 0 });
          }
          return null;
        },
        null,
        [],
        [],
        device.map((_, ordinal) => ({
          mutationId: "mutation-1",
          ordinal,
          table: "counters",
          localId: locals[ordinal],
        })),
      );
      expect(result).toMatchObject({ outcome: "applied" });
      const request = fields(at(commits, 0, "request"));
      const inserted = at(request, "settlement", "inserts") as Array<{
        ordinal: number;
        id: string;
      }>;
      const committed = at(request, "merge") as Array<Record<string, unknown>>;
      const runRows = run.map((members, index) => ({
        id: `counters:hosted-${index + 1}`,
        members,
      }));
      expect(inserted).toHaveLength(device.length);
      expect(new Set(inserted.map(({ id }) => id)).size).toBe(inserted.length);
      for (const { ordinal, id } of inserted) {
        const row = runRows.find((each) => each.id === id);
        expect(row?.members).toEqual(device[ordinal]);
        const seed = seeds[ordinal];
        expect(committed.find((effect) => effect.effectId === seed?.effectId)?.rowId).toBe(id);
      }
      // Every row the run made is seeded once: by the device seed it took, else by the hosted
      // writer from the value the run wrote.
      for (const row of runRows) {
        const byDevice = committed.filter(
          (effect) => effect.rowId === row.id && effect.field === "members",
        );
        const byWriter = edits.filter((each) => each.rowId === row.id);
        expect(byDevice.length + byWriter.length, row.id).toBe(1);
      }
    }, settings(60));
  });

  test("binds each seed effect to its own row when one mutation inserts several", async () => {
    const first = "documents|aaaa0000000000000000000000000000";
    const second = "documents|bbbb0000000000000000000000000000";
    const { commits } = await replayHarness(
      [
        await seedEffect("documents", first, "body", "text", "first"),
        await seedEffect("documents", second, "body", "text", "second"),
      ],
      async (ctx) => {
        await ctx.db.insert("documents", { owner: "o", title: "A", body: "first" });
        await ctx.db.insert("documents", { owner: "o", title: "B", body: "second" });
        return null;
      },
      null,
      [],
      [],
      [
        { mutationId: "mutation-1", ordinal: 0, table: "documents" },
        { mutationId: "mutation-1", ordinal: 1, table: "documents" },
      ],
    );
    const request = fields(at(commits, 0, "request"));
    const committed = at(request, "merge");
    const inserted = at(request, "settlement", "inserts");
    expect(inserted).toHaveLength(2);
    expect([at(committed, 0, "rowId"), at(committed, 1, "rowId")]).toEqual([
      at(inserted, 0, "id"),
      at(inserted, 1, "id"),
    ]);
    expect([at(committed, 0, "intent", "value"), at(committed, 1, "intent", "value")]).toEqual([
      "first",
      "second",
    ]);
  });

  test("rejects a seed effect whose value belongs to a different inserted row", async () => {
    const first = "documents|aaaa0000000000000000000000000000";
    const second = "documents|bbbb0000000000000000000000000000";
    await expect(
      replayHarness(
        [
          await seedEffect("documents", first, "body", "text", "second"),
          await seedEffect("documents", second, "body", "text", "first"),
        ],
        async (ctx) => {
          await ctx.db.insert("documents", { owner: "o", title: "A", body: "first" });
          await ctx.db.insert("documents", { owner: "o", title: "B", body: "second" });
          return null;
        },
        null,
        [],
        [],
        [
          { mutationId: "mutation-1", ordinal: 0, table: "documents" },
          { mutationId: "mutation-1", ordinal: 1, table: "documents" },
        ],
      ),
    ).rejects.toThrow(/does not match its logical insert value/);
  });

  test("a write of a field the same mutation inserted is the value its seed carries, as the device's is", async () => {
    const { commits } = await replayHarness(
      [
        await seedEffect(
          "documents",
          "documents|cccc0000000000000000000000000000",
          "body",
          "text",
          "seed!",
        ),
      ],
      async (ctx) => {
        const hosted = await ctx.db.insert("documents", { owner: "o", title: "T", body: "seed" });
        await ctx.db.patch("documents", hosted, { body: "seed!" });
        return null;
      },
      null,
      [],
      [],
      [{ mutationId: "mutation-1", ordinal: 0, table: "documents" }],
    );
    expect(fields(at(commits, 0, "request")).merge).toHaveLength(1);
  });

  test("verifies every merge read witness the device's run carries", async () => {
    const reads = [
      {
        table: "counters",
        rowId: "counters:1",
        merge: [{ field: "value" }, { field: "members" }],
      },
    ];
    const { commits } = await replayHarness([], async () => null, null, undefined, reads);
    const witnesses = at(commits, 0, "request", "witnesses");
    expect(
      Array.isArray(witnesses) ? witnesses.map((witness) => at(witness, "field")) : [],
    ).toEqual(["value", "members"]);
  });

  test("rejects a mutation whose merge read witnesses exceed the component argument cap", async () => {
    const reads = Array.from({ length: 129 }, (_unused, row) => ({
      table: "documents",
      rowId: `documents:${row + 1}`,
      merge: Array.from({ length: 64 }, () => ({ field: "body" })),
    }));
    await expect(replayHarness([], async () => null, null, [], reads)).rejects.toThrow(
      /at most 8192 merge read witnesses; this one carries 8256/,
    );
  });

  const uuidV4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

  test("replays deterministic entropy from the recorded seed", async () => {
    const draws: unknown[] = [];
    const rejections: unknown[] = [];
    await replayHarness([], async () => {
      draws.push(Math.random());
      draws.push(crypto.randomUUID());
      draws.push([...crypto.getRandomValues(new Uint8Array(10))]);
      try {
        crypto.getRandomValues(forged<Uint8Array<ArrayBuffer>>(new Float64Array(2)));
      } catch (error) {
        rejections.push(at(error, "name"));
      }
      try {
        crypto.getRandomValues(new Uint8Array(65_537));
      } catch (error) {
        rejections.push(at(error, "name"));
      }
      draws.push(Math.random());
      draws.push([...crypto.getRandomValues(new Uint8Array(3))]);
      draws.push(crypto.randomUUID());
      return null;
    });
    expect(rejections).toEqual(["TypeMismatchError", "QuotaExceededError"]);
    const stream = seedEntropy("seed");
    expect(draws).toEqual([
      stream.random(),
      stream.uuid(),
      [...stream.fill(new Uint8Array(10))],
      stream.random(),
      [...stream.fill(new Uint8Array(3))],
      stream.uuid(),
    ]);
    expect(draws[1]).toMatch(uuidV4);
  });

  const documentRow = (body: unknown) => ({
    _id: "documents:1",
    _creationTime: 1,
    owner: "o",
    title: "T",
    body,
  });

  test("each written field consumes its own carried group, whatever the order", async () => {
    const rowId = "counters:1";
    const { patches, commits } = await replayHarness(
      [
        await countEffect(rowId, 5),
        await groupEffect("counters", rowId, "members", "set", [
          { type: "setAdd", address: null, value: { kind: "string", value: "a" } },
        ]),
      ],
      async (ctx) => {
        await ctx.db.patch("counters", rowId, { members: ["a"] });
        await ctx.db.patch("counters", rowId, { value: 5 });
        return null;
      },
      null,
      [{ _id: rowId, _creationTime: 1, owner: "o", value: 0, members: [] }, documentRow("hi")],
    );
    expect(patches).toEqual([]);
    const request = fields(at(commits, 0, "request"));
    expect(request.merge).toHaveLength(2);
    expect(at(request, "settlement", "outcome")).toBe("applied");
  });

  test("records the identity attribute only for an authenticated settlement", async () => {
    const unauthenticated = await replayHarness([], async () => null);
    const unauthedRequest = fields(at(unauthenticated.commits, 0, "request"));
    expect(unauthedRequest).not.toHaveProperty("identity");

    const authenticated = await replayHarness([], async () => null, {
      tokenIdentifier: "issuer|subject",
    });
    const authedRequest = fields(at(authenticated.commits, 0, "request"));
    expect(authedRequest.identity).toBe(await hashValue("issuer|subject"));
    expect(authedRequest).not.toHaveProperty("identityKey");
  });

  test("rejects foreign and cyclic query targets", async () => {
    const embedded = defineEmbedded({ component, schema });
    const local = embedded.replicated.query({ args: {}, handler: async () => null });
    const context = (name: string, visibility: "public" | "internal") => ({
      db: {},
      meta: {
        getFunctionMetadata: async () => ({
          name,
          componentPath: "",
          type: "query" as const,
          visibility,
        }),
      },
      runQuery: async () => "components/embedded",
    });
    const transport = (installation: string, stack: string[] = []) => ({
      embeddedTransport: { installation, stack },
    });

    const handler = (registered: unknown) => (ctx: unknown, callArgs: unknown) =>
      fn.invoke(registered, ctx, callArgs);

    await expect(
      handler(local)(context("documents:local", "public"), transport("components/other")),
    ).resolves.toMatchObject({ embeddedResult: "ineligible", reason: "foreign" });
    await expect(
      handler(local)(
        context("documents:local", "public"),
        transport(installation, ["documents:local"]),
      ),
    ).resolves.toMatchObject({ embeddedResult: "ineligible", reason: "cycle" });
  });

  test("keeps nested query disclosures isolated", async () => {
    const nestedSchema = defineEmbeddedSchema({
      documents: replicatedTable({
        body: e.text(),
        owner: v.string(),
        title: e.text(),
      }),
    });
    const embedded = defineEmbedded({
      component,
      manifest: {
        documents: {
          child: { kind: "query", placement: "replicated", visibility: "public" },
          parent: { kind: "query", placement: "replicated", visibility: "public" },
        },
      },
      schema: nestedSchema,
    });
    const childDocument = {
      _id: "documents:child",
      _creationTime: 1,
      owner: "child-owner",
      title: "Child title",
      body: "Child body",
    };
    const parentDocument = {
      _id: "documents:parent",
      _creationTime: 2,
      owner: "parent-owner",
      title: "Parent title",
      body: "Parent body",
    };
    const documents = new Map([
      [childDocument._id, childDocument],
      [parentDocument._id, parentDocument],
    ]);
    const child = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) => {
        const document = await ctx.db.get("documents", branded("documents", childDocument._id));
        return { owner: document?.owner, title: document?.title };
      },
    });
    const childReference = makeFunctionReference<"query">("documents:child");
    const parent = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) => {
        const document = await ctx.db.get("documents", branded("documents", parentDocument._id));
        return {
          child: await ctx.runQuery(childReference, {}),
          owner: document?.owner,
        };
      },
    });
    const registered = (value: unknown) => (ctx: unknown, callArgs: unknown) =>
      fn.invoke(value, ctx, callArgs);
    const context = (name: string, visibility: "public" | "internal"): unknown => ({
      db: {
        get: async (_table: string, id: string) => documents.get(id) ?? null,
        normalizeId: () => null,
      },
      meta: {
        getFunctionMetadata: async () => ({
          name,
          componentPath: "",
          type: "query" as const,
          visibility,
        }),
      },
      runQuery: async (reference: unknown, args: unknown) => {
        if (reference === component.protocol.pull) return { changes: [], merge: [], members: [] };
        if (reference === component.protocol.materialize) {
          return materializeOverlays((id) => documents.get(id), args);
        }
        if (path(reference) === "documents:child") {
          return await registered(child)(context("documents:child", "public"), args);
        }
        throw new Error("Unexpected nested query reference.");
      },
    });

    const result = await registered(parent)(context("documents:parent", "public"), {
      embeddedTransport: { installation, stack: [] },
    });
    expect(result).toMatchObject({
      embeddedResult: "eligible",
      result: { owner: "parent-owner", child: { owner: "child-owner", title: "Child title" } },
    });
    expect(at(result, "rows")).toEqual([
      {
        table: "documents",
        rowId: parentDocument._id,
        fields: {
          _id: parentDocument._id,
          _creationTime: parentDocument._creationTime,
          owner: parentDocument.owner,
        },
        // A query that discloses no field still replicates the table's declared fields, as lazy
        // manifests.
        mergeFields: ["body", "title"],
        mergeKinds: ["text", "text"],
        disclosedFields: [],
      },
      {
        table: "documents",
        rowId: childDocument._id,
        fields: {
          _id: childDocument._id,
          _creationTime: childDocument._creationTime,
          owner: childDocument.owner,
          title: childDocument.title,
        },
        mergeFields: ["body", "title"],
        mergeKinds: ["text", "text"],
        disclosedFields: ["title"],
      },
    ]);
  });

  test("a row inserted then patched in one replay settles as one insert and one change", async () => {
    const { commits, patches } = await replayHarness(
      [],
      async (ctx) => {
        const id = await ctx.db.insert("documents", { owner: "o", title: "first" });
        await ctx.db.patch("documents", id, { title: "second" });
        return null;
      },
      null,
      [],
      [],
      [{ mutationId: "mutation-1", ordinal: 0, table: "documents" }],
    );
    expect(patches).toHaveLength(1);
    const request = fields(at(commits[0], "request"));
    const row = { _id: "documents:hosted-1", _creationTime: 1, owner: "o", title: "second" };
    expect(listed(at(request, "changes"))).toEqual([
      {
        op: "put",
        table: "documents",
        rowId: "documents:hosted-1",
        fields: row,
        plainHash: await hashDocument(row, ["body"]),
      },
    ]);
    expect(listed(at(at(request, "settlement"), "inserts"))).toEqual([
      { ordinal: 0, table: "documents", id: "documents:hosted-1" },
    ]);
  });

  test("a page wider than the component's materialize bound is materialized in bounded reads", async () => {
    const embedded = defineEmbedded({ component, schema });
    const width = MAX_MATERIALIZE_ROWS + 1;
    const documents = Array.from({ length: width }, (_unused, index) => ({
      _id: `documents:${index}`,
      _creationTime: index,
      owner: "o",
      title: `T${index}`,
      body: "",
    }));
    const page = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) =>
        (await ctx.db.query("documents").collect()).map((document) => document.body),
    });
    const reads: number[] = [];
    const result = await fn.invoke(
      page,
      {
        db: { query: () => ({ collect: async () => documents }), normalizeId: () => null },
        meta: {
          getFunctionMetadata: async () => ({ name: "documents:page", visibility: "public" }),
        },
        runQuery: async (reference: unknown, args: unknown) => {
          if (reference !== component.protocol.materialize) throw new Error("Unexpected query.");
          const rows = listed(at(args, "rows"));
          reads.push(rows.length);
          return materializeOverlays(
            (id) => documents.find((document) => document._id === id),
            args,
          );
        },
      },
      { embeddedTransport: { installation, stack: [] } },
    );
    expect(at(result, "result")).toHaveLength(width);
    expect(reads.reduce((total, count) => total + count, 0)).toBe(width);
    expect(Math.max(...reads)).toBeLessThanOrEqual(MAX_MATERIALIZE_ROWS);
  });

  test("a search index over replicated fields is the device's too: a replicated query reaches it", async () => {
    const searched = defineEmbeddedSchema({
      documents: replicatedTable({ title: v.string(), body: e.text() }).searchIndex(
        "search_title",
        { searchField: "title" },
      ),
    });
    expect(searched.analysis.placements.indexes.documents?.replicated).toContain("search_title");
    const embedded = defineEmbedded({ component, schema: searched });
    const search = embedded.replicated.query({
      args: {},
      handler: async (ctx) =>
        await ctx.db
          .query("documents")
          .withSearchIndex(forged<never>("search_title"), (q) => forged(q))
          .first(),
    });
    await expect(
      fn.invoke(
        search,
        {
          db: {
            query: () => ({
              withSearchIndex: () => {
                throw new Error("search index reached the real database");
              },
            }),
          },
          meta: {
            getFunctionMetadata: async () => ({ name: "documents:search", visibility: "public" }),
          },
        },
        {},
      ),
    ).rejects.toThrow(/search index reached the real database/);
  });

  test("rejects unqualified reads of remote tables from replicated queries", async () => {
    const embedded = defineEmbedded({ component, schema });
    const read = embedded.replicated.query({
      args: { id: v.string() },
      handler: async (ctx, args) => await ctx.db.get(branded("documents", args.id)),
    });
    const remoteId = "receipts:remote";
    const handle = (ctx: unknown, args: unknown) => fn.invoke(read, ctx, args);

    await expect(
      handle(
        {
          db: {
            get: async () => ({ _id: remoteId, _creationTime: 1, token: "secret" }),
            normalizeId: (table: string) => (table === "receipts" ? remoteId : null),
          },
          meta: {
            getFunctionMetadata: async () => ({ name: "documents:read", visibility: "public" }),
          },
        },
        { id: remoteId },
      ),
    ).rejects.toThrow(/non-replicated table receipts/);
  });

  test("rejects remote indexes in replicated query and mutation contexts", async () => {
    const embedded = defineEmbedded({ component, schema });
    const query = embedded.replicated.query({
      args: {},
      handler: async (ctx) =>
        await ctx.db
          .query("documents")
          .withIndex(forged<"by_owner">("by_embedding"), () => forged(null))
          .first(),
    });
    const mutation = embedded.replicated.internalMutation({
      args: {},
      handler: async (ctx) =>
        await ctx.db
          .query("documents")
          .withIndex(forged<"by_owner">("by_embedding"), () => forged(null))
          .first(),
    });
    const db = {
      query: () => ({
        withIndex: () => {
          throw new Error("remote index reached the real database");
        },
      }),
    };
    const handle = (value: unknown) => (ctx: unknown, args: unknown) => fn.invoke(value, ctx, args);
    const meta = (visibility: "public" | "internal") => ({
      getFunctionMetadata: async () => ({ name: "documents:index", visibility }),
    });

    await expect(handle(query)({ db, meta: meta("public") }, {})).rejects.toThrow(
      /remote index documents\.by_embedding/,
    );
    await expect(handle(mutation)({ db, meta: meta("internal") }, {})).rejects.toThrow(
      /remote index documents\.by_embedding/,
    );
  });

  test("uses trusted placement metadata before accepting a nested query envelope", async () => {
    let calls = 0;
    const embedded = defineEmbedded({
      component,
      manifest: {
        remote: {
          forged: { kind: "query", placement: "remote", visibility: "public" },
        },
      },
      schema,
    });
    const forged = makeFunctionReference<"query">("remote:forged");
    const parent = embedded.replicated.query({
      args: {},
      handler: async (ctx) => await ctx.runQuery(forged, {}),
    });
    const handle = (ctx: unknown, args: unknown) => fn.invoke(parent, ctx, args);

    await expect(
      handle(
        {
          db: {},
          meta: {
            getFunctionMetadata: async () => ({ name: "documents:parent", visibility: "public" }),
          },
          runQuery: async () => {
            calls += 1;
            return { embeddedResult: "eligible", installation: "", result: "forged", rows: [] };
          },
        },
        {},
      ),
    ).rejects.toThrow(/cannot call remote query remote:forged/);
    expect(calls).toBe(0);
  });

  test("fails closed on nested app mutations and projects component revisions", async () => {
    const nested = makeFunctionReference<"mutation">("documents:child");
    const revCreate = child<"mutation">("rev/create");
    const embedded = defineEmbedded({
      component,
      manifest: {
        documents: {
          child: { kind: "mutation", placement: "replicated", visibility: "internal" },
        },
      },
      schema,
    });
    const rejected = embedded.replicated.internalMutation({
      args: {},
      handler: async (ctx) => await ctx.runMutation(nested, {}),
    });
    const revision = embedded.replicated.internalMutation({
      args: {},
      returns: v.any(),
      handler: async (ctx) =>
        await ctx.runMutation(revCreate, {
          table: "documents",
          rowId: "documents:one",
          deleted: false,
          value: { owner: "owner", title: "title", body: "body" },
        }),
    });
    const handle = (value: unknown) => (ctx: unknown, args: unknown) => fn.invoke(value, ctx, args);
    const base = {
      db: {
        normalizeId: (_table: string, id: string) => id,
        get: async () => ({
          _id: "documents:one",
          _creationTime: 1,
          owner: "owner",
          title: "title",
        }),
      },
      meta: {
        getFunctionMetadata: async () => ({ name: "documents:test", visibility: "internal" }),
      },
      // A revision holds the row's collaborative values beside its plain ones, as a read renders.
      runQuery: async (reference: unknown, args: unknown) =>
        reference === component.protocol.materialize
          ? materializeOverlays(() => ({ body: "body" }), args)
          : [],
    };
    await expect(
      handle(rejected)({ ...base, runMutation: async () => null }, {}),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_UNSUPPORTED" } });

    let forwarded: Record<string, unknown> | undefined;
    const result = await handle(revision)(
      {
        ...base,
        runMutation: async (_reference: unknown, args: Record<string, unknown>) => {
          forwarded = args;
          return {
            ...args,
            revId: "rev-1",
            groupId: "group-1",
            origin: "savepoint",
            status: "active",
            createdAt: 1,
          };
        },
      },
      {},
    );
    expect(forwarded?.value).toEqual({ owner: "owner", title: "title", body: "body" });
    expect(at(result, "value")).toMatchObject({ owner: "owner", title: "title" });
  });

  const pushRuntime = {
    schemaHash: "schema",
    moduleGraphHash: "graph",
    contractId: CURRENT_WIRE_CONTRACT_ID,
  };
  const mutationPushRequest = (functionName: string, args: unknown) => ({
    kind: "mutation" as const,
    functionName,
    args,
    afterImages: [],
    runtime: pushRuntime,
    replicaId: "0123456789abcdef0123456789abcdef",
    commitSeq: 1n,
    consumedSeq: 0n,
    mutationId: "mutation-1",
    replayId: "replay-1",
    logicalFingerprint: "client-supplied-forged",
    mutationTime: 1,
    randomSeed: "seed",
    inserts: [],
    reads: [],
    schedules: [],
    uploads: [],
    merge: [],
    revisionCheckpoints: [],
  });
  const invokePush = (embedded: { push: unknown }, ctx: unknown, request: unknown) =>
    fn.invoke(embedded.push, ctx, { request });

  test("rejects malformed replica IDs before invoking anything", async () => {
    const embedded = defineEmbedded({
      component: componentApi({
        protocol: { installation: {}, pull: componentPullReference },
      }),
      schema,
    });
    let staged = 0;
    const ctx = {
      auth: { getUserIdentity: async () => null },
      meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
      runMutation: async () => {
        staged += 1;
        return null;
      },
    };

    // A replica id is 32 lowercase hex digits; anything else is refused before anything runs.
    const malformed = gs.oneOf<unknown>(
      gs.integers(),
      gs.text({ maxSize: 40 }).filter((id: string) => !/^[0-9a-f]{32}$/.test(id)),
      gs
        .text({ alphabet: "0123456789ABCDEF", minSize: 32, maxSize: 32 })
        .filter((id: string) => /[A-F]/.test(id)),
    );
    await hegel.testAsync(async (tc) => {
      const replicaId = tc.draw(malformed);
      await expect(
        invokePush(embedded, ctx, {
          ...mutationPushRequest("documents:write", { title: "A" }),
          replicaId,
        }),
      ).rejects.toThrow(/Replica ID/);
      expect(staged).toBe(0);
    }, settings(50));
  });

  test("derives the replay's fingerprints and request token itself and ignores the client value", async () => {
    const { commits } = await replayHarness([], async () => null);
    const request = fields(at(commits, 0, "request"));
    expect(request.logicalFingerprint).toBe(
      await hashValue({ functionName: "counters:bump", args: {} }),
    );
    expect(request.tokenHash).toBe(
      await hashValue({ requestId: "request-1", functionName: "counters:bump" }),
    );
    expect(request.fingerprint).not.toBe("client-supplied-forged");
  });

  test("settles a push to a target that became remote without invoking it", async () => {
    const commit = protocol("commit");
    const pushComponent = componentApi({
      protocol: { commit, installation: {}, pull: componentPullReference },
    });
    const embedded = defineEmbedded({
      component: pushComponent,
      manifest: {
        admin: { wipe: { kind: "mutation", placement: "remote", visibility: "public" } },
      },
      schema,
    });
    let targetInvocations = 0;
    const ctx = {
      auth: { getUserIdentity: async () => null },
      meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
      runMutation: async (reference: unknown, args: Record<string, unknown>) => {
        if (reference === commit) return at(args, "request", "settlement");
        targetInvocations += 1;
        return { outcome: "applied", mutationId: "mutation-1" };
      },
    };

    await expect(
      invokePush(embedded, ctx, mutationPushRequest("admin:wipe", {})),
    ).resolves.toMatchObject({
      error: { code: "EMBEDDED_REJECTED" },
      outcome: "rejected",
    });
    expect(targetInvocations).toBe(0);

    await expect(
      invokePush(embedded, ctx, mutationPushRequest("replay:insertNull", {})),
    ).resolves.toMatchObject({ outcome: "applied" });
    expect(targetInvocations).toBe(1);
  });

  test("settles a push whose deployed target no longer exists", async () => {
    const commit = protocol("commit");
    const pushComponent = componentApi({
      protocol: { commit, installation: {}, pull: componentPullReference },
    });
    const embedded = defineEmbedded({ component: pushComponent, schema });
    let committed: Record<string, unknown> | undefined;
    const ctx = {
      auth: { getUserIdentity: async () => null },
      meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
      runMutation: async (reference: unknown, args: Record<string, unknown>) => {
        if (reference === commit) {
          committed = args;
          return at(args, "request", "settlement");
        }
        throw new Error("Could not find public function documents:renamed");
      },
    };

    await expect(
      invokePush(embedded, ctx, mutationPushRequest("documents:renamed", {})),
    ).resolves.toMatchObject({
      mutationId: "mutation-1",
      outcome: "rejected",
      error: {
        code: "EMBEDDED_REJECTED",
      },
    });
    expect(committed).toMatchObject({
      request: {
        kind: "failure",
        settlement: { mutationId: "mutation-1", outcome: "rejected" },
      },
    });
  });

  test("returns a cached failure settlement as the component stored it", async () => {
    const pushComponent = componentApi({
      protocol: { installation: {}, pull: componentPullReference },
    });
    const embedded = defineEmbedded({ component: pushComponent, schema });
    const base = {
      mutationId: "mutation-1",
      inserts: [],
      schedules: [],
      uploads: [],
      merge: [],
      authoritative: [],
    };
    const errors = [
      { outcome: "rebase", error: { code: "EMBEDDED_REBASE" } },
      { outcome: "rejected", error: { code: "EMBEDDED_REJECTED", reason: "raw" } },
      { outcome: "rejected", error: { code: "EMBEDDED_REJECTED" } },
    ];

    for (const stored of errors) {
      const settlement = { ...base, ...stored };
      const ctx = {
        auth: { getUserIdentity: async () => null },
        meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
        runMutation: async () => {
          throw new ConvexError({ code: "EMBEDDED_DUPLICATE", settlement });
        },
      };
      await expect(
        invokePush(embedded, ctx, mutationPushRequest("documents:write", {})),
      ).resolves.toEqual(settlement);
    }
  });

  test("returns the stored settlement when a retried failure is already settled", async () => {
    const commit = protocol("commit");
    const pushComponent = componentApi({
      protocol: { commit, installation: {}, pull: componentPullReference },
    });
    const embedded = defineEmbedded({ component: pushComponent, schema });
    const stored = {
      mutationId: "mutation-1",
      outcome: "rejected",
      error: { code: "EMBEDDED_REJECTED", reason: "refused" },
      inserts: [],
      schedules: [],
      uploads: [],
      merge: [],
      authoritative: [],
    };
    const ctx = {
      auth: { getUserIdentity: async () => null },
      meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
      runMutation: async (reference: unknown) => {
        if (reference === commit) {
          throw new ConvexError({ code: "EMBEDDED_DUPLICATE", settlement: stored });
        }
        throw new Error("the replay failed again");
      },
    };

    await expect(
      invokePush(embedded, ctx, mutationPushRequest("documents:write", {})),
    ).resolves.toEqual(stored);
  });

  test("bounds a rejection reason and drops an empty one before committing it", async () => {
    const commit = protocol("commit");
    const pushComponent = componentApi({
      protocol: { commit, installation: {}, pull: componentPullReference },
    });
    const embedded = defineEmbedded({ component: pushComponent, schema });
    // A reason is kept to its first 512 characters, and an empty one is left out.
    await hegel.testAsync(async (tc) => {
      const reason = "x".repeat(tc.draw(gs.integers({ minValue: 0, maxValue: 2_000 })));
      const expected = reason === "" ? undefined : reason.slice(0, 512);
      let committed: Record<string, unknown> | undefined;
      const ctx = {
        auth: { getUserIdentity: async () => null },
        meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
        runMutation: async (reference: unknown, args: Record<string, unknown>) => {
          if (reference === commit) {
            committed = args;
            return at(args, "request", "settlement");
          }
          throw new Error(reason);
        },
      };
      const response = await invokePush(embedded, ctx, mutationPushRequest("documents:write", {}));
      const error =
        expected === undefined
          ? { code: "EMBEDDED_REJECTED" }
          : { code: "EMBEDDED_REJECTED", reason: expected };
      expect(at(response, "error")).toEqual(error);
      expect(committed).toMatchObject({ request: { kind: "failure", settlement: { error } } });
    }, settings(30));
  });

  test("gates a pull by manifest placement, rejecting a non-replicated target before invoking it", async () => {
    const embedded = defineEmbedded({
      component,
      manifest: {
        admin: { peek: { kind: "query", placement: "remote", visibility: "public" } },
      },
      schema,
    });
    let queries = 0;
    const ctx = {
      runQuery: async () => {
        queries += 1;
        return null;
      },
    };

    await expect(
      fn.invoke(embedded.pull, ctx, {
        request: {
          kind: "causal",
          functionName: "admin:peek",
          args: {},
          runtime: pushRuntime,
          table: "documents",
          rowId: "documents:1",
          field: "body",
          cursor: null,
        },
      }),
    ).rejects.toThrow(/cannot invoke remote query admin:peek/);
    expect(queries).toBe(0);
  });

  test("exports exact transport request variants", () => {
    const embedded = defineEmbedded({ component, schema });
    const push = fn.args(embedded.push);
    const pull = fn.args(embedded.pull);
    const upload = fn.args(embedded.upload);
    const pushRequest = at(push, "value", "request", "fieldType");
    const pullRequest = at(pull, "value", "request", "fieldType");

    expect(at(push, "type")).toBe("object");
    expect(at(push, "value", "request", "optional")).toBe(false);
    expect(at(pushRequest, "type")).toBe("union");
    const pushKinds = WIRE_SURFACE.discriminators.push;
    for (const [index, kind] of pushKinds.entries()) {
      const { fields: named, optional } = shape(at(WIRE_SURFACE.push, kind));
      const variant = at(pushRequest, "value", index, "value");
      expect(Object.keys(fields(variant)).sort()).toEqual([...named].sort());
      for (const field of optional) expect(at(variant, field, "optional")).toBe(true);
    }
    expect(at(pull, "type")).toBe("object");
    expect(at(pull, "value", "request", "optional")).toBe(false);
    expect(at(pullRequest, "type")).toBe("union");
    const pullKinds = WIRE_SURFACE.discriminators.pull;
    for (const [index, kind] of pullKinds.entries()) {
      const { fields: named, optional } = shape(at(WIRE_SURFACE.pull, kind));
      const variant = at(pullRequest, "value", index, "value");
      expect(Object.keys(fields(variant)).sort()).toEqual([...named].sort());
      for (const field of optional) expect(at(variant, field, "optional")).toBe(true);
    }
    const checkpoint = at(pullRequest, "value", 2, "value");
    expect(at(checkpoint, "runtime", "optional")).toBe(false);
    expect(at(checkpoint, "functionName", "optional")).toBe(false);
    expect(checkpoint).not.toHaveProperty("clientId");
    expect(checkpoint).not.toHaveProperty("merge");
    expect(at(upload, "type")).toBe("object");
    expect(Object.keys(fields(at(upload, "value"))).sort()).toEqual(
      [...WIRE_SURFACE.upload.fields].sort(),
    );
    for (const field of WIRE_SURFACE.upload.optional) {
      expect(at(upload, "value", field, "optional")).toBe(true);
    }
    const digest = (value: unknown) =>
      `sha256:${createHash("sha256").update(canonicalWireValidatorJson(value)).digest("hex")}`;
    // These are digests of the full, recursively canonicalized Convex ValidatorJSON exports—not
    // a field-name approximation. Changing any nested type, optionality, literal, union member,
    // or return shape therefore changes the descriptor and its computed wire contract hash.
    expect({
      pageArgs: digest(fn.args(embedded.page)),
      pullArgs: digest(fn.args(embedded.pull)),
      pushArgs: digest(fn.args(embedded.push)),
      uploadArgs: digest(fn.args(embedded.upload)),
      pageReturns: digest(fn.returns(embedded.page)),
      pullReturns: digest(fn.returns(embedded.pull)),
      pushReturns: digest(fn.returns(embedded.push)),
      uploadReturns: digest(fn.returns(embedded.upload)),
    }).toEqual(WIRE_SURFACE.validators);
  });

  test("does not add engine tables to the app schema", () => {
    const tables = at(JSON.parse(fn.exported(schema)), "tables");
    expect((Array.isArray(tables) ? tables : []).map((table) => at(table, "tableName"))).toEqual([
      "documents",
      "counters",
      "receipts",
    ]);
  });

  test("populates parentRevId lineage across restores without cycles", async () => {
    const revisions: Array<Record<string, unknown>> = [
      {
        _id: "revisions:1",
        revId: "r1",
        groupId: "g1",
        table: "documents",
        rowId: "documents:1",
        origin: "savepoint",
        status: "retained",
        deleted: false,
        value: { owner: "o", title: "one", body: "" },
        createdAt: 1,
      },
      {
        _id: "revisions:2",
        revId: "r2",
        groupId: "g2",
        table: "documents",
        rowId: "documents:1",
        origin: "savepoint",
        status: "retained",
        deleted: false,
        value: { owner: "o", title: "two", body: "" },
        createdAt: 2,
      },
    ];
    const tables: Record<string, Array<Record<string, unknown>>> = {
      revisions,
      mergeFields: [],
      mergeKinds: [],
    };
    interface Range {
      eq(field: string, value: unknown): Range;
    }
    const db = {
      query: (table: string) => ({
        withIndex: (_index: string, range?: (q: Range) => unknown) => {
          const eqs: Array<[string, unknown]> = [];
          const q: Range = {
            eq: (field, value) => {
              eqs.push([field, value]);
              return q;
            },
          };
          if (range) range(q);
          const matched = (tables[table] ?? []).filter((row) =>
            eqs.every(([field, value]) => row[field] === value),
          );
          return {
            unique: async () => (matched.length ? matched[0] : null),
            take: async () => matched,
          };
        },
      }),
      patch: async (table: string, id: string, partial: Record<string, unknown>) => {
        const row = (tables[table] ?? []).find((candidate) => candidate._id === id);
        if (!row) throw new Error(`no ${table} row ${id}`);
        Object.assign(row, partial);
      },
    };
    const restore = (revId: string) =>
      fn.invoke(
        revisionRestore,
        { db, scheduler: { runAfter: async () => null } },
        { table: "documents", rowId: "documents:1", revId },
      );

    await restore("r1");
    expect(revisions[0].status).toBe("active");
    expect(revisions[0].parentRevId).toBeUndefined();

    await restore("r2");
    expect(revisions[1].status).toBe("active");
    expect(revisions[0].status).toBe("retained");
    expect(revisions[1].parentRevId).toBe("r1");
    expect(revisions[1].parentRevId).not.toBe(revisions[1].revId);

    await restore("r1");
    expect(revisions[0].status).toBe("active");
    expect(revisions[1].status).toBe("retained");
    expect(revisions[0].parentRevId).toBeUndefined();
    expect(revisions[1].parentRevId).toBe("r1");
  });
});
