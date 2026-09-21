import { defineTable, makeFunctionReference, type RegisteredQuery } from "convex/server";
import { ConvexError, v } from "convex/values";
import { createHash } from "node:crypto";
import { describe, expect, expectTypeOf, test } from "vitest";

import { child, component as componentApi, path, protocol } from "../testkit/component";
import * as fn from "../testkit/registered";
import { branded } from "../testkit/id";
import { at, bytes, fields, forged, rows as listed, text } from "../testkit/value";
import { shape } from "../testkit/wire";
import { queryCtx } from "../testkit/context";

import { defineEmbedded } from "../../src/server/define";
import { restore as revisionRestore } from "../../src/component/rev";
import { bytesHash, hashDocument, hashValue } from "../../src/lib/hash";
import { errorMessage } from "../../src/lib/error";
import { docField } from "../../src/schema/document";
import { pull as componentPull } from "../../src/component/protocol";
import { completeQueryRows } from "../../src/server/query";
import { EMBEDDED_PROTOCOL_MISMATCH, CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { WIRE_SURFACE } from "../../src/contract/generated";
import { MAX_MATERIALIZE_ROWS } from "../../src/component/server";
import { seedEntropy } from "../../src/lib/entropy";
import {
  assertIntentField,
  validateCountAdd,
  validateSetField,
  validateTextSplice,
} from "../../src/schema/field";
import { e } from "../../src/schema/values";
import {
  defineEmbeddedSchema,
  replicatedTable,
  type EmbeddedSchema,
} from "../../src/schema/define";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    owner: v.string(),
    secret: e.remote(v.optional(v.string())),
    title: v.string(),
    body: e.text(),
  })
    .index("by_owner", ["owner"])
    .index("by_secret", ["secret"]),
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
const componentCheckpointReadReference = protocol("checkpointRead");
const componentMaterializeReference = protocol("materialize");
/** Stands in for any component mutation a handler may run mid-transaction, such as `merge.remove`. */
const componentMergeRemoveReference = child("merge/remove");
const component = componentApi({
  protocol: {
    pull: componentPullReference,
    causalRead: componentCausalReadReference,
    checkpointRead: componentCheckpointReadReference,
    materialize: componentMaterializeReference,
  },
});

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
    count: { add(table: string, id: string, field: string, value: number): Promise<void> };
    set: {
      add(table: string, id: string, field: string, value: unknown): Promise<void>;
      delete(table: string, id: string, field: string, value: unknown): Promise<void>;
    };
    field: {
      merge(
        table: string,
        id: string,
        field: string,
        change: { update: ArrayBuffer },
      ): Promise<void>;
    };
    text: {
      splice(
        table: string,
        id: string,
        field: string,
        change: { index: number; delete: number; insert: string; base?: string },
      ): Promise<void>;
    };
  };
  runMutation(reference: unknown, args: Record<string, unknown>): Promise<unknown>;
}

describe("server surface", () => {
  test("requires only the component and app schema", () => {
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
  });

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
            epoch: 2,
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
        epoch: 2,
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
      epoch: 0,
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

    const result = await fn.invoke(embedded.pull, ctx, {
      request: {
        kind: "live",
        functionName: "documents:read",
        args: {},
        runtime: {
          schemaHash: "schema",
          moduleGraphHash: "modules",
          contractId: CURRENT_WIRE_CONTRACT_ID,
        },
      },
    });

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
    const request = {
      kind: "live",
      functionName: "documents:read",
      args: {},
      runtime: {
        schemaHash: "schema",
        moduleGraphHash: "modules",
        contractId: CURRENT_WIRE_CONTRACT_ID,
      },
    };
    const pull = (ctx: unknown, callArgs: unknown) => fn.invoke(embedded.pull, ctx, callArgs);

    let read = embedded.replicated.query({
      args: {},
      merge: { documents: [] },
      returns: v.any(),
      handler: async (ctx) => await ctx.db.get("documents", branded("documents", document._id)),
    });
    await pull(ctx, { request });
    expect(rowsSeen).toEqual([
      [expect.objectContaining({ mergeFields: ["body"], disclosedFields: [] })],
    ]);

    rowsSeen.length = 0;
    read = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) => await ctx.db.get("documents", branded("documents", document._id)),
    });
    await pull(ctx, { request });
    expect(rowsSeen).toEqual([[expect.objectContaining({ mergeFields: ["body"] })]]);
    expect(rowsSeen[0]).toEqual([
      expect.not.objectContaining({ disclosedFields: expect.anything() }),
    ]);

    rowsSeen.length = 0;
    read = embedded.replicated.query({
      args: {},
      merge: { documents: [] },
      returns: v.any(),
      handler: async (ctx) => {
        await ctx.db.get("documents", branded("documents", document._id));
        return { field: docField("documents", document._id, "body") };
      },
    });
    await pull(ctx, { request });
    expect(
      rowsSeen[0],
      "a capability the query hands out discloses its field for replication",
    ).toEqual([expect.not.objectContaining({ disclosedFields: expect.anything() })]);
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
          epoch: 2,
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
      { table: "documents", rowId: "documents:1", fields: {}, mergeFields: ["body"] },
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
          epoch: 2,
          cursor: null,
        },
      }),
    ).resolves.toEqual({ kind: "stale" });
    expect(probe.causalReads).toBe(0);
  });

  test("reports a checkpoint read of an undeclared merge field as stale without reading effects", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (ctx: unknown, callArgs: unknown) => fn.invoke(embedded.pull, ctx, callArgs);
    let checkpointReads = 0;

    await expect(
      handler(
        {
          runQuery: async (reference: Record<PropertyKey, unknown>) => {
            if (reference === component.protocol.checkpointRead) {
              checkpointReads += 1;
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
                    fields: {},
                    mergeFields: ["body"],
                  },
                ],
              };
            }
            throw new Error("Unexpected query.");
          },
        },
        {
          request: {
            kind: "checkpoint",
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
            checkpointId: "checkpoint-1",
            epoch: 2,
            cursor: null,
          },
        },
      ),
    ).resolves.toEqual({ kind: "stale" });
    expect(checkpointReads).toBe(0);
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

  test("does not allocate an upload URL for unauthenticated or malformed requests", async () => {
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
    await expect(handler(ctx, valid)).rejects.toThrow("UNAUTHENTICATED");
    expect(urls).toBe(0);

    const authenticated = {
      ...ctx,
      auth: { getUserIdentity: async () => ({ tokenIdentifier: "user" }) },
    };
    for (const request of [
      { ...valid, localStorageId: "" },
      { ...valid, sha256: "A".repeat(64) },
      { ...valid, size: -1 },
      { ...valid, size: 0.5 },
    ]) {
      await expect(handler(authenticated, request)).rejects.toMatchObject({
        data: { code: "EMBEDDED_UPLOAD_INVALID" },
      });
    }
    expect(urls).toBe(0);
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
    expectTypeOf(query).toMatchTypeOf<RegisteredQuery<"public", { owner: string }, string[]>>();
  });

  test("publishes explicit placement metadata for queries, mutations, and actions", () => {
    const embedded = defineEmbedded({ component, schema });
    const localQueryHandler = async () => "local-query";
    const hostedQueryHandler = async () => "hosted-query";
    const localMutationHandler = async () => "local-mutation";
    const hostedMutationHandler = async () => "hosted-mutation";
    const hostedActionHandler = async () => "hosted-action";
    const functions = [
      [
        embedded.replicated.query({ args: {}, handler: localQueryHandler }),
        localQueryHandler,
        "replicated",
      ],
      [
        embedded.remote.query({ args: {}, handler: hostedQueryHandler }),
        hostedQueryHandler,
        "remote",
      ],
      [
        embedded.replicated.mutation({ args: {}, handler: localMutationHandler }),
        localMutationHandler,
        "replicated",
      ],
      [
        embedded.remote.mutation({ args: {}, handler: hostedMutationHandler }),
        hostedMutationHandler,
        "remote",
      ],
      [
        embedded.remote.action({ args: {}, handler: hostedActionHandler }),
        hostedActionHandler,
        "remote",
      ],
    ] as const;

    for (const [registered, handler, placement] of functions) {
      expect(at(registered, "__embeddedHandler")).toBe(handler);
      expect(at(registered, "__embeddedPlacement")).toBe(placement);
    }
  });

  test("discloses every row the handler read, minus its remote fields", async () => {
    const embedded = defineEmbedded({ component, schema });
    const document = {
      _id: "documents:1",
      _creationTime: 1,
      owner: "owner-1",
      secret: "deployment-only-1",
      title: "Visible",
      body: "body",
    };
    const authorization = {
      _id: "documents:2",
      _creationTime: 2,
      owner: "owner-1",
      secret: "deployment-only-2",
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
          kind: "capture",
          installation,
          stack: [],
          topLevel: true,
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
      },
    ]);
    for (const row of listed(at(result, "rows")))
      expect(at(row, "fields")).not.toHaveProperty("secret");
  });

  test("captures selected merge fields with closed-world and legacy disclosure", async () => {
    const hosted = { _id: "documents:1", _creationTime: 1, owner: "owner-1" };
    const hydrated: Record<string, unknown> = { title: "title", body: "body" };
    const materializeCalls: unknown[] = [];
    const run = async (merge: Record<string, readonly string[]> | undefined, readBody: boolean) => {
      const embedded = defineEmbedded({ component, schema });
      const query = embedded.replicated.query({
        ...(merge === undefined ? {} : { merge }),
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
          embeddedTransport: { kind: "capture", installation, stack: [], topLevel: true },
        },
      );
    };

    const selected = await run({ documents: ["body"] }, true);
    expect(at(materializeCalls.at(-1), "rows", 0, "fields")).toEqual(["body"]);
    expect(selected).toMatchObject({ result: { body: "body" } });

    const callsBeforeOmittedTable = materializeCalls.length;
    const omittedTable = await run({ counters: ["value"] }, false);
    expect(materializeCalls.length).toBe(callsBeforeOmittedTable);
    expect(omittedTable).toMatchObject({ result: "owner-1" });

    const legacy = await run(undefined, true);
    expect(at(materializeCalls.at(-1), "rows", 0, "fields")).toEqual(["body"]);
    expect(legacy).toMatchObject({ result: { body: "body" } });

    const listEmbedded = defineEmbedded({ component, schema });
    const listQuery = listEmbedded.replicated.query({
      merge: { documents: [] },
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
      { embeddedTransport: { kind: "capture", installation, stack: [], topLevel: true } },
    );
    expect(listResult).toMatchObject({
      result: largeRows.map(({ title }) => title),
      rows: largeRows.map(({ _id, _creationTime, owner, title }) => ({
        table: "documents",
        rowId: _id,
        fields: { _id, _creationTime, owner, title },
        // Replication covers every declared field; the disclosed `fields` above never hydrate body.
        mergeFields: ["body"],
      })),
    });
  });

  test("a mutation discloses the merge fields it reads, and the rest never materialize", async () => {
    const embedded = defineEmbedded({ component, schema });
    const row = { _id: "documents:one", _creationTime: 1, owner: "owner-1", title: "t" };
    const run = (value: unknown, materializeCalls: unknown[]) =>
      fn.invoke(
        value,
        {
          db: { get: async () => row, normalizeId: () => null },
          meta: {
            getFunctionMetadata: async () => ({
              name: "documents:test",
              visibility: "internal",
              componentPath: "",
              type: "mutation",
            }),
          },
          runQuery: async (reference: unknown, args: unknown) => {
            if (reference !== component.protocol.materialize) throw new Error("unexpected query");
            materializeCalls.push(args);
            return [{ table: "documents", rowId: row._id, values: { body: "history" } }];
          },
          runMutation: async () => null,
        },
        {},
      );

    const none: unknown[] = [];
    const owner = await run(
      embedded.replicated.mutation({
        args: {},
        merge: { documents: [] },
        handler: async (ctx) => {
          const document = await ctx.db.get("documents", branded("documents", "documents:one"));
          expect(() => at(document, "body")).toThrow(/body/);
          return document?.owner;
        },
      }),
      none,
    );
    expect(owner).toBe("owner-1");
    expect(none, "an undisclosed field is never hydrated").toEqual([]);

    const all: unknown[] = [];
    const body = await run(
      embedded.replicated.mutation({
        args: {},
        handler: async (ctx) =>
          (await ctx.db.get("documents", branded("documents", "documents:one")))?.body,
      }),
      all,
    );
    expect(body).toBe("history");
    expect(all).toHaveLength(1);

    expect(() =>
      embedded.replicated.mutation({
        args: {},
        merge: { documents: ["missing"] },
        handler: async () => null,
      }),
    ).toThrow(/Unknown merge field/);
  });

  test("completes results without returned documents outside the component", async () => {
    const embedded = defineEmbedded({ component, schema });
    const query = embedded.replicated.query({
      args: {},
      returns: v.string(),
      handler: async () => "ready",
    });
    let componentCalls = 0;
    const result = await fn.invoke(
      query,
      {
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
        runQuery: async () => {
          componentCalls += 1;
          throw new Error("Plain query results must not enter the component.");
        },
      },
      {
        embeddedTransport: {
          kind: "live",
          component: "components/embedded/protocol:pull",
          runtime: {
            moduleGraphHash: "modules",
            contractId: CURRENT_WIRE_CONTRACT_ID,
            schemaHash: "schema",
          },
          stack: [],
          topLevel: true,
        },
      },
    );

    expect(componentCalls).toBe(0);
    expect(result).toMatchObject({
      members: [],
      changes: [],
      merge: [],
    });
  });

  test("does not disclose fabricated projections", async () => {
    const embedded = defineEmbedded({ component, schema });
    const document = {
      _id: "documents:1",
      _creationTime: 1,
      owner: "owner-1",
      title: "Private",
      body: "body",
    };
    const query = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) => {
        const value = await ctx.db.get("documents", branded("documents", document._id));
        if (!value) throw new Error("document not found");
        return { _id: value._id, _creationTime: value._creationTime, title: "Fabricated" };
      },
    });
    const result = await fn.invoke(
      query,
      {
        ...documentQueryContext(document),
        runQuery: async (reference: unknown, args: unknown) =>
          reference === component.protocol.materialize
            ? materializeOverlays(() => document, args)
            : "components/embedded",
      },
      {
        embeddedTransport: {
          kind: "capture",
          installation,
          stack: [],
          topLevel: true,
        },
      },
    );

    expect(result).toMatchObject({
      embeddedResult: "eligible",
      rows: [
        {
          table: "documents",
          rowId: document._id,
          fields: {
            _id: document._id,
            _creationTime: document._creationTime,
            owner: document.owner,
            title: "Private",
            body: document.body,
          },
          mergeFields: ["body"],
        },
      ],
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
    const result = await fn.invoke(
      query,
      {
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
          return "components/embedded";
        },
      },
      {
        embeddedTransport: {
          kind: "live",
          component: "",
          runtime: {
            moduleGraphHash: "modules",
            contractId: CURRENT_WIRE_CONTRACT_ID,
            schemaHash: "schema",
          },
          stack: [],
          topLevel: true,
        },
      },
    );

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
          kind: "capture",
          installation,
          stack: [],
          topLevel: true,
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
        },
      ],
    });
  });

  test("reads merge metadata through one exact field index lookup", async () => {
    const equality: Array<[string, unknown]> = [];
    const queries: string[] = [];
    const result = await fn.invoke(
      componentPull,
      {
        db: {
          query: (table: string) => {
            queries.push(table);
            return {
              withIndex: (index: string, range: (q: unknown) => unknown) => {
                expect(index).toBe("by_table_and_rowid_and_field");
                const builder = {
                  eq(field: string, value: unknown) {
                    equality.push([field, value]);
                    return builder;
                  },
                };
                range(builder);
                return { unique: async () => null };
              },
            };
          },
        },
      },
      {
        runtime: {
          moduleGraphHash: "modules",
          contractId: CURRENT_WIRE_CONTRACT_ID,
          schemaHash: "schema",
        },
        rows: [
          {
            table: "documents",
            rowId: "documents:1",
            fields: { _id: "documents:1", body: "Body" },
            mergeFields: ["body"],
          },
        ],
      },
    );

    expect(queries).toEqual(["fields"]);
    expect(equality).toEqual([
      ["table", "documents"],
      ["rowId", "documents:1"],
      ["field", "body"],
    ]);
    expect(result).toMatchObject({ merge: [] });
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
    rows: Array<{ table: string; rowId: string; fields: unknown; mergeFields: string[] }>,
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
        { table: "documents", rowId: "documents:1", fields: base, mergeFields: ["body"] },
      ])
    ).changes;
    expect(plainHash).toBe(await hashDocument(base, ["body"]));
  });

  test("keeps the plain pull hash stable across a merge-only edit", async () => {
    const before = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T", body: "v1" };
    const after = { ...before, body: "collaborative-edit" };
    const [{ plainHash: hashBefore }] = (
      await runComponentPull([
        { table: "documents", rowId: "documents:1", fields: before, mergeFields: ["body"] },
      ])
    ).changes;
    const [{ plainHash: hashAfter }] = (
      await runComponentPull([
        { table: "documents", rowId: "documents:1", fields: after, mergeFields: ["body"] },
      ])
    ).changes;
    expect(hashAfter).toBe(hashBefore);
  });

  test("hashes the plain fast path with the merge-excluding document hash", async () => {
    const runtime = {
      moduleGraphHash: "modules",
      contractId: CURRENT_WIRE_CONTRACT_ID,
      schemaHash: "schema",
    };
    const fields = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T" };
    let componentCalls = 0;
    const ctx = queryCtx({
      runQuery: async () => {
        componentCalls += 1;
        return null;
      },
    });
    const result = await completeQueryRows(
      ctx,
      component,
      runtime,
      [{ table: "documents", rowId: "documents:1", fields, mergeFields: [] }],
      fields,
    );
    expect(componentCalls).toBe(0);
    expect(at(result.changes, 0, "plainHash")).toBe(await hashDocument(fields, []));
  });

  test("moves the plain pull hash for a plain or mixed edit", async () => {
    const before = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T", body: "v1" };
    const plainEdit = { ...before, title: "T2" };
    const mixedEdit = { ...before, title: "T2", body: "v2" };
    const hashOf = async (fields: unknown) =>
      (
        await runComponentPull([
          { table: "documents", rowId: "documents:1", fields, mergeFields: ["body"] },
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
      rows.map((row) => ({ ...row, mergeFields: [] })),
      authored,
    );

  test("encodes a matched complete document and emits its RFC 6901 pointer", async () => {
    const doc = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T" };
    const { result, resultRows } = await skeletonOf({ data: { items: [doc] }, total: 42 }, [
      { table: "documents", rowId: "documents:1", fields: doc },
    ]);
    expect(result).toEqual({ data: { items: [null] }, total: 42 });
    expect(resultRows).toEqual([
      { path: "/data/items/0", table: "documents", rowId: "documents:1" },
    ]);
  });

  test("matches structurally equal documents by _id, not by shape", async () => {
    const first = { _id: "documents:1", _creationTime: 5, title: "same" };
    const second = { _id: "documents:2", _creationTime: 5, title: "same" };
    const { result, resultRows } = await skeletonOf(
      [first, second],
      [
        { table: "documents", rowId: "documents:1", fields: first },
        { table: "documents", rowId: "documents:2", fields: second },
      ],
    );
    expect(result).toEqual([null, null]);
    expect(resultRows).toEqual([
      { path: "/0", table: "documents", rowId: "documents:1" },
      { path: "/1", table: "documents", rowId: "documents:2" },
    ]);
  });

  test("ships a transformed scalar result verbatim with no matched rows", async () => {
    const { result, resultRows } = await skeletonOf({ count: 42 }, []);
    expect(result).toEqual({ count: 42 });
    expect(resultRows).toEqual([]);
  });

  test("does not match a partial projection as a complete document", async () => {
    const doc = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T", extra: "full" };
    const projection = { _id: "documents:1", _creationTime: 1, title: "T" };
    const { result, resultRows } = await skeletonOf({ items: [projection] }, [
      { table: "documents", rowId: "documents:1", fields: doc },
    ]);
    expect(result).toEqual({ items: [projection] });
    expect(resultRows).toEqual([]);
  });

  test("escapes RFC 6901 reserved characters in emitted pointers", async () => {
    const slash = { _id: "documents:1", _creationTime: 1, title: "A" };
    const tilde = { _id: "documents:2", _creationTime: 1, title: "B" };
    const { resultRows } = await skeletonOf({ "a/b": slash, "c~d": tilde }, [
      { table: "documents", rowId: "documents:1", fields: slash },
      { table: "documents", rowId: "documents:2", fields: tilde },
    ]);
    expect(resultRows).toEqual([
      { path: "/a~1b", table: "documents", rowId: "documents:1" },
      { path: "/c~0d", table: "documents", rowId: "documents:2" },
    ]);
  });

  test("emits page-index pointers for a paginated result", async () => {
    const first = { _id: "documents:1", _creationTime: 1, title: "one" };
    const second = { _id: "documents:2", _creationTime: 2, title: "two" };
    const { result, resultRows } = await skeletonOf(
      { page: [first, second], isDone: true, continueCursor: "" },
      [
        { table: "documents", rowId: "documents:1", fields: first },
        { table: "documents", rowId: "documents:2", fields: second },
      ],
    );
    expect(result).toEqual({ page: [null, null], isDone: true, continueCursor: "" });
    expect(resultRows).toEqual([
      { path: "/page/0", table: "documents", rowId: "documents:1" },
      { path: "/page/1", table: "documents", rowId: "documents:2" },
    ]);
  });

  test("fails an oversized encoded result with the member-page bound", async () => {
    const doc = { _id: "documents:1", _creationTime: 1, title: "T" };
    const items = Array.from({ length: 1_025 }, () => doc);
    await expect(
      skeletonOf({ items }, [{ table: "documents", rowId: "documents:1", fields: doc }]),
    ).rejects.toThrow("returned more than 1024 documents");
  });

  test("keeps a hosted id in a transformed position without translation", async () => {
    const doc = { _id: "documents:1", _creationTime: 1, title: "T" };
    const { result, resultRows } = await skeletonOf({ latest: doc, pointer: "documents:zzz" }, [
      { table: "documents", rowId: "documents:1", fields: doc },
    ]);
    expect(result).toEqual({ latest: null, pointer: "documents:zzz" });
    expect(resultRows).toEqual([{ path: "/latest", table: "documents", rowId: "documents:1" }]);
  });

  const replayHarness = async (
    effects: Array<Record<string, unknown>>,
    handler: (ctx: ReplayCtx) => Promise<unknown>,
    identity: { tokenIdentifier: string } | null = null,
    seedRows?: Array<Record<string, unknown>>,
    reads: unknown[] = [],
    inserts: Array<{ mutationId: string; ordinal: number; table: string }> = [],
    schemaDefinition: EmbeddedSchema = schema,
    merge?: Record<string, string[]>,
  ) => {
    const commit = protocol("commit");
    const replayComponent = componentApi({
      protocol: {
        installation: {},
        pull: componentPullReference,
        commit,
        materialize: componentMaterializeReference,
      },
      rev: {
        create: child("rev/create"),
        get: {},
      },
      merge: { remove: componentMergeRemoveReference },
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
      resultHash: await hashValue(null),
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
      revisions: [],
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
        throw new Error("Unexpected component mutation during replay.");
      },
    };
    const embedded = defineEmbedded({ component: replayComponent, schema: schemaDefinition });
    const bump = embedded.replicated.mutation({
      args: {},
      ...(merge === undefined ? {} : { merge }),
      handler: forged<(ctx: unknown) => Promise<unknown>>(handler),
    });
    const result = await fn.invoke(bump, ctx, { embeddedReplay: envelope });
    return { result, patches, commits, materializes, rowId };
  };

  let effectOrdinal = 0;
  const countEffect = async (rowId: string, delta: number) => {
    effectOrdinal += 1;
    const payload = new TextEncoder().encode(`count:${effectOrdinal}`).buffer;
    return {
      effectId: `effect:${effectOrdinal}`,
      actorId: "00000000000000000000000000000007",
      table: "counters",
      rowId,
      field: "value",
      kind: "count" as const,
      payload,
      hash: await bytesHash(payload),
      intent: { op: "add" as const, delta },
    };
  };

  const opaqueApplyEffect = async (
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

  const rangeWitness = () => ({
    kind: "range" as const,
    table: "counters",
    index: "by_owner",
    equality: [],
    order: "asc" as const,
    membersHash: "members-hash",
  });

  test("requires a replay range index", () => {
    const embedded = defineEmbedded({ component, schema });
    const replayReads = at(
      fn.args(embedded.push),
      "value",
      "request",
      "fieldType",
      "value",
      0,
      "value",
      "reads",
      "fieldType",
      "value",
      "value",
    );
    const replayRange = (Array.isArray(replayReads) ? replayReads : []).find(
      (member) => at(member, "value", "kind", "fieldType", "value") === "range",
    );
    expect(replayRange.value.index.optional).toBe(false);
  });

  test("verifies an unlimited range witness instead of refusing it as unsupported", async () => {
    const row = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T" };
    const members = async (title: string) =>
      await hashValue([{ id: row._id, hash: await hashDocument({ ...row, title }, ["body"]) }]);
    const verification = async (membersHash: string) => {
      const { commits } = await replayHarness(
        [],
        async () => null,
        null,
        [row],
        [
          {
            kind: "range",
            table: "documents",
            index: "by_owner",
            equality: [{ field: "owner", value: "o" }],
            order: "asc",
            membersHash,
          },
        ],
      );
      return at(commits, 0, "request", "verification");
    };
    expect(await verification(await members("T"))).toEqual({ kind: "ready", witnesses: [] });
    expect(await verification(await members("changed"))).toMatchObject({ kind: "conflict" });
  });

  test("accepts range witnesses up to the per-mutation cap", async () => {
    const reads = Array.from({ length: 1_024 }, rangeWitness);
    const { result } = await replayHarness([], async () => null, null, undefined, reads);
    expect(result).toMatchObject({ outcome: "applied", mutationId: "mutation-1" });
  });

  test("rejects range witnesses past the per-mutation cap", async () => {
    const reads = Array.from({ length: 1_025 }, rangeWitness);
    await expect(replayHarness([], async () => null, null, undefined, reads)).rejects.toThrow(
      /at most 1024 range witnesses/,
    );
  });

  test("replays a zero-delta count.add without consuming an effect ordinal", async () => {
    const rowId = "counters:1";
    const { result, patches, commits } = await replayHarness(
      [await countEffect(rowId, 1), await countEffect(rowId, 1)],
      async (ctx) => {
        await ctx.db.count.add("counters", rowId, "value", 1);
        await ctx.db.count.add("counters", rowId, "value", 0);
        await ctx.db.count.add("counters", rowId, "value", 1);
        return null;
      },
    );
    expect(result).toMatchObject({ outcome: "applied", mutationId: "mutation-1" });
    expect(patches).toEqual([]);
    expect(commits).toHaveLength(1);
    const request = fields(at(commits, 0, "request"));
    expect(request.merge).toHaveLength(2);
    expect(request.changes).toEqual([]);
    expect(at(request, "settlement", "outcome")).toBe("applied");
  });

  test("replays opaque updates for every declared root through ctx.db.field.merge", async () => {
    const rowId = "roots:1";
    const effects = await Promise.all([
      opaqueApplyEffect("roots", rowId, "doc", "doc", Uint8Array.of(1, 2, 3)),
      opaqueApplyEffect("roots", rowId, "text", "text", Uint8Array.of(4, 5, 6)),
      opaqueApplyEffect("roots", rowId, "count", "count", Uint8Array.of(7, 8, 9)),
      opaqueApplyEffect("roots", rowId, "set", "set", Uint8Array.of(10, 11, 12)),
    ]);
    const { commits } = await replayHarness(
      effects,
      async (ctx) => {
        for (const effect of effects) {
          await ctx.db.field.merge(effect.table, effect.rowId, effect.field, {
            update: effect.payload.slice(0),
          });
        }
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

  test("materializes one row once for every read in a mutation transaction", async () => {
    const rowId = "counters:1";
    const { materializes } = await replayHarness([await countEffect(rowId, 1)], async (ctx) => {
      await ctx.db.get("counters", rowId);
      await ctx.db.count.add("counters", rowId, "value", 1);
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
        await ctx.db.count.add("counters", mergeRow, "value", 1);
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

  test("authorizes a first splice on an uninitialized field with its seed", async () => {
    effectOrdinal += 1;
    const payload = new TextEncoder().encode(`splice:${effectOrdinal}`).buffer;
    const rowId = "documents:1";
    const { commits } = await replayHarness(
      [
        {
          effectId: `effect:${effectOrdinal}`,
          actorId: "00000000000000000000000000000007",
          table: "documents",
          rowId,
          field: "body",
          kind: "text" as const,
          payload,
          hash: await bytesHash(payload),
          intent: { op: "splice" as const, index: 4, delete: 0, insert: "!", seed: "seed" },
        },
      ],
      async (ctx) => {
        await ctx.db.text.splice("documents", rowId, "body", { index: 4, delete: 0, insert: "!" });
        return null;
      },
      null,
      [{ _id: rowId, _creationTime: 1, owner: "o", title: "T", body: "seed" }],
    );
    const request = fields(at(commits, 0, "request"));
    expect(request.merge).toHaveLength(1);
  });

  test("authorizes an astral splice in the causal engine's Unicode-scalar units", async () => {
    effectOrdinal += 1;
    const payload = new TextEncoder().encode(`splice:${effectOrdinal}`).buffer;
    const rowId = "documents:1";
    const { commits } = await replayHarness(
      [
        {
          effectId: `effect:${effectOrdinal}`,
          actorId: "00000000000000000000000000000007",
          table: "documents",
          rowId,
          field: "body",
          kind: "text" as const,
          payload,
          hash: await bytesHash(payload),
          intent: { op: "splice" as const, index: 2, delete: 1, insert: "c", seed: "a\u{1f642}b" },
        },
      ],
      async (ctx) => {
        await ctx.db.text.splice("documents", rowId, "body", { index: 3, delete: 1, insert: "c" });
        return null;
      },
      null,
      [{ _id: rowId, _creationTime: 1, owner: "o", title: "T", body: "a\u{1f642}b" }],
    );
    const request = fields(at(commits, 0, "request"));
    expect(request.merge).toHaveLength(1);
  });

  test("rejects a first splice whose seed is not the value the handler validated", async () => {
    effectOrdinal += 1;
    const payload = new TextEncoder().encode(`splice:${effectOrdinal}`).buffer;
    const rowId = "documents:1";
    await expect(
      replayHarness(
        [
          {
            effectId: `effect:${effectOrdinal}`,
            actorId: "00000000000000000000000000000007",
            table: "documents",
            rowId,
            field: "body",
            kind: "text" as const,
            payload,
            hash: await bytesHash(payload),
            intent: { op: "splice" as const, index: 4, delete: 0, insert: "!", seed: "forged" },
          },
        ],
        async (ctx) => {
          await ctx.db.text.splice("documents", rowId, "body", {
            index: 4,
            delete: 0,
            insert: "!",
          });
          return null;
        },
        null,
        [{ _id: rowId, _creationTime: 1, owner: "o", title: "T", body: "seed" }],
      ),
    ).rejects.toThrow(/does not match the application-authorized operation/);
  });

  test("splices a field the same mutation just inserted", async () => {
    const local = "documents|cccc0000000000000000000000000000";
    effectOrdinal += 1;
    const payload = new TextEncoder().encode(`splice:${effectOrdinal}`).buffer;
    let hosted = "";
    const { commits } = await replayHarness(
      [
        {
          effectId: `effect:${effectOrdinal}`,
          actorId: "00000000000000000000000000000007",
          table: "documents",
          rowId: local,
          field: "body",
          kind: "text" as const,
          payload,
          hash: await bytesHash(payload),
          intent: { op: "splice" as const, index: 4, delete: 0, insert: "!", seed: "seed" },
        },
      ],
      async (ctx) => {
        hosted = await ctx.db.insert("documents", { owner: "o", title: "T", body: "seed" });
        await ctx.db.text.splice("documents", hosted, "body", { index: 4, delete: 0, insert: "!" });
        return null;
      },
      null,
      [],
      [],
      [{ mutationId: "mutation-1", ordinal: 0, table: "documents" }],
    );
    const request = fields(at(commits, 0, "request"));
    expect(at(request, "merge", 0, "rowId")).toBe(hosted);
  });

  test("refuses a hosted insert that carries a collaborative field", async () => {
    const embedded = defineEmbedded({ component, schema });
    const rows: Array<Record<string, unknown>> = [];
    const hostedCtx = {
      auth: { getUserIdentity: async () => null },
      db: {
        insert: async (table: string, value: Record<string, unknown>) => {
          rows.push({ table, ...value });
          return `${table}:1`;
        },
        get: async () => null,
        normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
      },
      meta: {
        getFunctionMetadata: async () => ({
          name: "documents:create",
          componentPath: "",
          type: "mutation" as const,
          visibility: "internal" as const,
        }),
        getRequestMetadata: async () => ({ requestId: "request-1" }),
      },
      runQuery: async () => [],
      runMutation: async () => null,
    };
    const create = embedded.replicated.mutation({
      args: {},
      handler: async (ctx) => {
        await ctx.db.insert("documents", { owner: "o", title: "T", body: "seed" });
        return null;
      },
    });
    await expect(fn.invoke(create, hostedCtx, {})).rejects.toThrow(
      /hosted insert cannot create the collaborative field documents\.body/,
    );
    expect(rows).toEqual([]);
  });

  test("verifies merge read witnesses only for fields the mutation disclosed", async () => {
    const reads = [
      {
        kind: "point" as const,
        table: "counters",
        rowId: "counters:1",
        plainHash: await hashDocument({ owner: "o", value: 0 }, ["value", "members"]),
        merge: [
          { field: "value", epoch: 0 },
          { field: "members", epoch: 0 },
        ],
      },
    ];
    const witnessed = async (merge?: Record<string, string[]>) => {
      const { commits } = await replayHarness(
        [],
        async () => null,
        null,
        undefined,
        reads,
        [],
        schema,
        merge,
      );
      const witnesses = at(commits, 0, "request", "verification", "witnesses");
      return Array.isArray(witnesses) ? witnesses.map((witness) => at(witness, "field")) : [];
    };
    expect(await witnessed()).toEqual(["value", "members"]);
    expect(await witnessed({ counters: ["value"] })).toEqual(["value"]);
    expect(await witnessed({ counters: [] })).toEqual([]);
  });

  test("rejects a mutation whose merge read witnesses exceed the component argument cap", async () => {
    const reads = Array.from({ length: 129 }, (_unused, row) => ({
      kind: "point" as const,
      table: "documents",
      rowId: `documents:${row + 1}`,
      plainHash: "unmatched",
      merge: Array.from({ length: 64 }, (_ignored, field) => ({
        field: "body",
        epoch: field,
      })),
    }));
    await expect(replayHarness([], async () => null, null, [], reads)).rejects.toThrow(
      /at most 8192 merge read witnesses; this one carries 8256/,
    );
  });

  test("throws the client's finite-delta error for count.add and stays caught-symmetric", async () => {
    const rowId = "counters:1";
    let caught: unknown;
    const { result, patches, commits } = await replayHarness([], async (ctx) => {
      try {
        await ctx.db.count.add("counters", rowId, "value", Number.NaN);
      } catch (error) {
        caught = error;
      }
      return null;
    });
    expect(caught).toBeInstanceOf(Error);
    expect(errorMessage(caught)).toBe("count.add: counters.value delta must be a finite number");
    expect(at(caught, "data")).toBeUndefined();
    expect(result).toMatchObject({ outcome: "applied", mutationId: "mutation-1" });
    expect(patches).toEqual([]);
    expect(commits).toHaveLength(1);
    const request = fields(at(commits, 0, "request"));
    expect(request.merge).toHaveLength(0);
    expect(at(request, "settlement", "outcome")).toBe("applied");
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

  test("mirrors a caught text.splice range error and consumes no effect", async () => {
    const docId = "documents:1";
    let caught: unknown;
    const { result, patches, commits } = await replayHarness(
      [],
      async (ctx) => {
        try {
          await ctx.db.text.splice("documents", docId, "body", {
            delete: 0,
            index: 99,
            insert: "x",
          });
        } catch (error) {
          caught = error;
        }
        return null;
      },
      null,
      [documentRow("hi")],
    );
    expect(errorMessage(caught)).toBe("text.splice: change range is outside the current value");
    expect(result).toMatchObject({ outcome: "applied", mutationId: "mutation-1" });
    expect(patches).toEqual([]);
    const request = fields(at(commits, 0, "request"));
    expect(request.merge).toHaveLength(0);
    expect(at(request, "settlement", "outcome")).toBe("applied");
  });

  test("mirrors a caught count non-finite result and consumes no effect", async () => {
    const rowId = "counters:1";
    let caught: unknown;
    const { patches, commits } = await replayHarness(
      [],
      async (ctx) => {
        try {
          await ctx.db.count.add("counters", rowId, "value", Number.MAX_VALUE);
        } catch (error) {
          caught = error;
        }
        return null;
      },
      null,
      [{ _id: rowId, _creationTime: 1, owner: "o", value: Number.MAX_VALUE }],
    );
    expect(errorMessage(caught)).toBe("count.add: counters.value result must be a finite number");
    expect(patches).toEqual([]);
    const request = fields(at(commits, 0, "request"));
    expect(request.merge).toHaveLength(0);
  });

  test("throws the client's exact message for every pre-effect intent validation", async () => {
    const rowId = "counters:1";
    const docId = "documents:1";
    const captured = async (
      seedRow: Record<string, unknown>,
      call: (ctx: ReplayCtx) => Promise<unknown>,
    ): Promise<string> => {
      let message = "no throw";
      await replayHarness(
        [],
        async (ctx) => {
          try {
            await call(ctx);
          } catch (error) {
            message = errorMessage(error);
          }
          return null;
        },
        null,
        [seedRow],
      );
      return message;
    };
    const clientMessage = (run: () => void): string => {
      try {
        run();
      } catch (error) {
        return errorMessage(error);
      }
      return "no throw";
    };

    const counterRow = { _id: rowId, _creationTime: 1, owner: "o", value: 3 };
    expect(
      await captured(counterRow, (ctx) => ctx.db.count.add("counters", rowId, "title", 1)),
    ).toBe(clientMessage(() => assertIntentField("counters", "title", "count", undefined)));
    expect(
      await captured(counterRow, (ctx) =>
        ctx.db.text.splice("counters", rowId, "value", {
          delete: 0,
          index: 0,
          insert: "x",
        }),
      ),
    ).toBe(clientMessage(() => assertIntentField("counters", "value", "text", "count")));
    expect(
      await captured({ _id: rowId, _creationTime: 1, owner: "o", value: "not-a-number" }, (ctx) =>
        ctx.db.count.add("counters", rowId, "value", 1),
      ),
    ).toBe(
      clientMessage(() =>
        validateCountAdd("counters", rowId, "value", { value: "not-a-number" }, 1),
      ),
    );
    expect(
      await captured({ _id: rowId, _creationTime: 1, owner: "o", members: "nope" }, (ctx) =>
        ctx.db.set.add("counters", rowId, "members", "a"),
      ),
    ).toBe(
      clientMessage(() =>
        validateSetField("set.add", "counters", rowId, "members", { members: "nope" }),
      ),
    );
    expect(
      await captured(documentRow(42), (ctx) =>
        ctx.db.text.splice("documents", docId, "body", { delete: 0, index: 0, insert: "x" }),
      ),
    ).toBe(
      clientMessage(() =>
        validateTextSplice(
          "documents",
          docId,
          "body",
          { body: 42 },
          {
            delete: 0,
            index: 0,
            insert: "x",
          },
        ),
      ),
    );
    expect(
      await captured(documentRow("hi"), (ctx) =>
        ctx.db.text.splice("documents", docId, "body", {
          delete: 0,
          index: 0,
          insert: "\ud800",
        }),
      ),
    ).toBe(
      clientMessage(() =>
        validateTextSplice(
          "documents",
          docId,
          "body",
          { body: "hi" },
          {
            delete: 0,
            index: 0,
            insert: "\ud800",
          },
        ),
      ),
    );
  });

  test("keeps effect ordinals aligned across caught and succeeding intents", async () => {
    const rowId = "counters:1";
    const docId = "documents:1";
    const { patches, commits } = await replayHarness(
      [await countEffect(rowId, 5), await countEffect(rowId, 7)],
      async (ctx) => {
        await ctx.db.count.add("counters", rowId, "value", 5);
        try {
          await ctx.db.text.splice("documents", docId, "body", {
            delete: 0,
            index: 99,
            insert: "x",
          });
        } catch {
          void 0;
        }
        try {
          await ctx.db.count.add("counters", rowId, "value", 0);
        } catch {
          void 0;
        }
        try {
          await ctx.db.count.add("counters", rowId, "value", Number.NaN);
        } catch {
          void 0;
        }
        await ctx.db.count.add("counters", rowId, "value", 7);
        return null;
      },
      null,
      [{ _id: rowId, _creationTime: 1, owner: "o", value: 0 }, documentRow("hi")],
    );
    expect(patches).toEqual([]);
    const request = fields(at(commits, 0, "request"));
    expect(request.merge).toHaveLength(2);
    expect(at(request, "settlement", "outcome")).toBe("applied");
  });

  test("commits by replica identity and never carries an identity key", async () => {
    const { commits } = await replayHarness([], async () => null);
    const request = fields(at(commits, 0, "request"));
    expect(request).toMatchObject({
      replicaId: "0123456789abcdef0123456789abcdef",
      commitSeq: 1n,
      consumedSeq: 0n,
    });
    expect(request).not.toHaveProperty("identityKey");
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

  test("rejects internal, foreign, and cyclic query targets", async () => {
    const embedded = defineEmbedded({ component, schema });
    const internal = embedded.replicated.internalQuery({ args: {}, handler: async () => null });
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
      embeddedTransport: { kind: "capture", installation, stack, topLevel: true },
    });

    const handler = (registered: unknown) => (ctx: unknown, callArgs: unknown) =>
      fn.invoke(registered, ctx, callArgs);

    await expect(
      handler(internal)(context("documents:internal", "internal"), transport(installation)),
    ).resolves.toMatchObject({ embeddedResult: "ineligible", reason: "internal" });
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
          child: { kind: "query", placement: "replicated", visibility: "internal" },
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
    const child = embedded.replicated.internalQuery({
      merge: { documents: ["title"] },
      args: {},
      returns: v.any(),
      handler: async (ctx) => {
        const document = await ctx.db.get("documents", branded("documents", childDocument._id));
        return { owner: document?.owner, title: document?.title };
      },
    });
    const childReference = makeFunctionReference<"query">("documents:child");
    const parent = embedded.replicated.query({
      merge: { documents: [] },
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
          return await registered(child)(context("documents:child", "internal"), args);
        }
        throw new Error("Unexpected nested query reference.");
      },
    });

    const result = await registered(parent)(context("documents:parent", "public"), {
      embeddedTransport: { kind: "capture", installation, stack: [], topLevel: true },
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
        (await ctx.db.query("documents").collect()).map((document) => document.title),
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
      { embeddedTransport: { kind: "capture", installation, stack: [], topLevel: true } },
    );
    expect(at(result, "result")).toHaveLength(width);
    expect(reads.reduce((total, count) => total + count, 0)).toBe(width);
    expect(Math.max(...reads)).toBeLessThanOrEqual(MAX_MATERIALIZE_ROWS);
  });

  test("a search index is hosted-only: a replicated query cannot reach it", async () => {
    const searched = defineEmbeddedSchema({
      documents: replicatedTable({ title: v.string(), body: e.text() }).searchIndex(
        "search_title",
        { searchField: "title" },
      ),
    });
    expect(searched.placements.indexes.documents?.remote).toEqual(["search_title"]);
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
    ).rejects.toThrow(/remote index documents\.search_title/);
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
          .withIndex(forged<"by_owner">("by_secret"), () => forged(null))
          .first(),
    });
    const mutation = embedded.replicated.internalMutation({
      args: {},
      handler: async (ctx) =>
        await ctx.db
          .query("documents")
          .withIndex(forged<"by_owner">("by_secret"), () => forged(null))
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
      /remote index documents\.by_secret/,
    );
    await expect(handle(mutation)({ db, meta: meta("internal") }, {})).rejects.toThrow(
      /remote index documents\.by_secret/,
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
          value: { owner: "owner", title: "title", body: "body", secret: "hidden" },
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
          secret: "hidden",
        }),
      },
      meta: {
        getFunctionMetadata: async () => ({ name: "documents:test", visibility: "internal" }),
      },
      runQuery: async () => [],
    };
    await expect(handle(rejected)({ ...base, runMutation: async () => null }, {})).rejects.toThrow(
      /cannot call nested app mutations/,
    );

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
            merge: [],
          };
        },
      },
      {},
    );
    expect(forwarded?.value).not.toHaveProperty("secret");
    expect(at(result, "value")).not.toHaveProperty("secret");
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
    resultHash: "result-hash",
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

  test("exports replica progress without legacy client fields", () => {
    const embedded = defineEmbedded({ component, schema });
    const push = fn.args(embedded.push);
    const variants = listed(at(push, "value", "request", "fieldType", "value")).map((variant) =>
      fields(at(variant, "value")),
    );
    const mutation = variants.find((variant) => "functionName" in variant);
    const progress = variants.find(
      (variant) => "consumedSeq" in variant && !("functionName" in variant),
    );

    expect(mutation).toMatchObject({
      replicaId: expect.anything(),
      commitSeq: expect.anything(),
      consumedSeq: expect.anything(),
    });
    expect(progress).toMatchObject({
      kind: { fieldType: { type: "literal", value: "progress" } },
      replicaId: expect.anything(),
      consumedSeq: expect.anything(),
    });
    expect(mutation).not.toHaveProperty("clientId");
    expect(mutation).not.toHaveProperty("acknowledgeReplayId");
    expect(progress).not.toHaveProperty("clientId");
    expect(progress).not.toHaveProperty("replayId");
    expect(variants).not.toContainEqual(
      expect.objectContaining({ kind: { fieldType: { type: "literal", value: "acknowledge" } } }),
    );
  });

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

    await expect(
      invokePush(embedded, ctx, {
        ...mutationPushRequest("documents:write", { title: "A" }),
        replicaId: "0123456789ABCDEF0123456789ABCDEF",
      }),
    ).rejects.toThrow(/Replica ID/);
    await expect(
      invokePush(embedded, ctx, {
        ...mutationPushRequest("documents:write", { title: "A" }),
        replicaId: 7,
      }),
    ).rejects.toThrow(/Replica ID/);
    expect(staged).toBe(0);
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

  test("settles a push whose after-image includes a narrowed field", async () => {
    const commit = protocol("commit");
    const embedded = defineEmbedded({
      component: componentApi({
        protocol: { commit, installation: {}, pull: componentPullReference },
      }),
      schema,
    });
    let targetInvocations = 0;
    const ctx = {
      auth: { getUserIdentity: async () => null },
      meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
      runMutation: async (reference: unknown, args: Record<string, unknown>) => {
        if (reference === commit) return at(args, "request", "settlement");
        targetInvocations += 1;
        throw new Error("after-image validation must precede target invocation");
      },
    };
    const request = {
      ...mutationPushRequest("documents:write", {}),
      afterImages: [
        {
          content: "value",
          rowId: "document-1",
          table: "documents",
          value: { owner: "owner", secret: "narrowed", title: "title" },
        },
      ],
    };

    await expect(invokePush(embedded, ctx, request)).resolves.toMatchObject({
      error: { code: "EMBEDDED_REJECTED" },
      outcome: "rejected",
    });
    expect(targetInvocations).toBe(0);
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
      revisions: [],
      merge: [],
      authoritative: [],
    };
    const errors = [
      { outcome: "conflict", error: { code: "EMBEDDED_CONFLICT", reason: "witness" } },
      { outcome: "rebase", error: { code: "EMBEDDED_REBASE" } },
      { outcome: "rejected", error: { code: "EMBEDDED_DIVERGENCE", reason: "raw" } },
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

  test("bounds a rejection reason and drops an empty one before committing it", async () => {
    const commit = protocol("commit");
    const pushComponent = componentApi({
      protocol: { commit, installation: {}, pull: componentPullReference },
    });
    const embedded = defineEmbedded({ component: pushComponent, schema });
    const cases = [
      { reason: "x".repeat(2_000), expected: "x".repeat(512) },
      { reason: "", expected: undefined },
    ];
    for (const { reason, expected } of cases) {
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
    }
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
        request: { kind: "live", functionName: "admin:peek", args: {}, runtime: pushRuntime },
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
    const live = at(pullRequest, "value", 2, "value");
    expect(at(live, "runtime", "optional")).toBe(false);
    expect(at(live, "functionName", "optional")).toBe(false);
    expect(live).not.toHaveProperty("clientId");
    expect(live).not.toHaveProperty("merge");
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
      pullArgs: digest(fn.args(embedded.pull)),
      pushArgs: digest(fn.args(embedded.push)),
      uploadArgs: digest(fn.args(embedded.upload)),
      pullReturns: digest(fn.returns(embedded.pull)),
      pushReturns: digest(fn.returns(embedded.push)),
      uploadReturns: digest(fn.returns(embedded.upload)),
    }).toEqual(WIRE_SURFACE.validators);
  });

  test("names one checkpoint manifest shape across pull's live and checkpoint variants", () => {
    const embedded = defineEmbedded({ component, schema });
    const returns = fn.returns(embedded.pull);
    const variant = (field: string) =>
      listed(at(returns, "value")).find((member) => at(member, "value", field) !== undefined);
    const live = at(
      variant("merge"),
      "value",
      "merge",
      "fieldType",
      "value",
      "value",
      "checkpoint",
    );
    const page = at(variant("chunks"), "value", "checkpoint");

    // The pull driver assembles a checkpoint over many pages and refuses the transfer when the
    // manifest it re-reads differs, so the two variants must name the same fields, including the
    // `epoch` that separates an in-epoch fold from a reroot.
    const members = (field: unknown) => fields(at(field, "fieldType", "value"));
    expect(Object.keys(members(live)).sort()).toEqual([
      "bytes",
      "epoch",
      "hash",
      "id",
      "throughCursor",
    ]);
    expect(at(members(live), "epoch", "optional")).toBe(false);
    expect(at(members(live), "throughCursor", "optional")).toBe(true);
    expect(at(live, "optional")).toBe(true);
    expect(canonicalWireValidatorJson(members(live))).toBe(
      canonicalWireValidatorJson(members(page)),
    );
  });

  test("does not add engine tables to the app schema", () => {
    const tables = at(JSON.parse(fn.exported(schema)), "tables");
    expect((Array.isArray(tables) ? tables : []).map((table) => at(table, "tableName"))).toEqual([
      "documents",
      "counters",
      "receipts",
    ]);
  });

  /** A remote mutation reaching for the replicated intent surface, which its context never has. */
  const hostedIntentError = async (invoke: (ctx: ReplayCtx) => Promise<unknown>) => {
    const embedded = defineEmbedded({ component, schema });
    const registered = embedded.remote.mutation({
      args: {},
      handler: forged<(ctx: unknown) => Promise<unknown>>(invoke),
    });
    const ctx = {
      db: { get: async () => null },
      meta: {
        getFunctionMetadata: async () => ({
          name: "documents:edit",
          componentPath: "",
          type: "mutation" as const,
          visibility: "public" as const,
        }),
      },
    };
    let caught: unknown;
    await fn.invoke(registered, ctx, {}).catch((error: unknown) => {
      caught = error;
    });
    return caught;
  };

  test("does not expose replicated merge intent methods to remote mutations", async () => {
    const spliced = await hostedIntentError(async (ctx) => {
      await ctx.db.text.splice("documents", "documents:1", "body", {
        index: 0,
        delete: 0,
        insert: "x",
      });
    });
    expect(spliced).toBeInstanceOf(TypeError);

    const counted = await hostedIntentError(async (ctx) => {
      await ctx.db.count.add("counters", "counters:1", "value", 1);
    });
    expect(counted).toBeInstanceOf(TypeError);

    const added = await hostedIntentError(async (ctx) => {
      await ctx.db.set.add("counters", "counters:1", "members", "a");
    });
    expect(added).toBeInstanceOf(TypeError);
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
      snapshots: [],
      mergeFields: [],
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
      fn.invoke(revisionRestore, { db }, { table: "documents", rowId: "documents:1", revId });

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
