import type { ComponentApi } from "../../src/component/_generated/component";
import {
  defineTable,
  getFunctionName,
  makeFunctionReference,
  type RegisteredQuery,
} from "convex/server";
import { ConvexError, v } from "convex/values";
import { createHash } from "node:crypto";
import { describe, expect, expectTypeOf, test } from "vitest";

import { readWitnessValidator } from "../../src/component/model";
import { defineEmbedded } from "../../src/server/define";
import { restore as revisionRestore } from "../../src/component/rev";
import { bytesHash, hashDocument, hashValue } from "../../src/lib/hash";
import { docField } from "../../src/schema/document";
import { pull as componentPull } from "../../src/component/protocol";
import { completeQueryRows } from "../../src/server/query";
import { EMBEDDED_PROTOCOL_MISMATCH, CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { WIRE_SURFACE } from "../../src/contract/generated";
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
  type EmbeddedSchemaDefinition,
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

const componentPullReference = {
  [Symbol.for("toReferencePath")]: "components/embedded/protocol:pull",
};
/** Capture provenance is the component's own reference path, not a component round trip. */
const installation = "components/embedded/protocol:pull";
const componentCausalReadReference = {
  [Symbol.for("toReferencePath")]: "components/embedded/protocol:causalRead",
};
const componentCheckpointReadReference = {
  [Symbol.for("toReferencePath")]: "components/embedded/protocol:checkpointRead",
};
const componentMaterializeReference = {
  [Symbol.for("toReferencePath")]: "components/embedded/protocol:materialize",
};
/** Stands in for any component mutation a handler may run mid-transaction, such as `crdt.remove`. */
const componentCrdtRemoveReference = {
  [Symbol.for("toReferencePath")]: "_reference/childComponent/embedded/crdt/remove",
};
const component = {
  protocol: {
    pull: componentPullReference,
    causalRead: componentCausalReadReference,
    checkpointRead: componentCheckpointReadReference,
    materialize: componentMaterializeReference,
  },
} as unknown as ComponentApi<"embedded">;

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
  const rows = (args as { rows: Array<{ table: string; rowId: string; fields: string[] }> }).rows;
  return rows.map(({ table, rowId, fields }) => ({
    table,
    rowId,
    values: Object.fromEntries(
      fields.flatMap((field) => {
        const value = read(rowId)?.[field];
        return value === undefined ? [] : [[field, value]];
      }),
    ),
  }));
}

function causalQueryProbe(
  rows: Array<{
    table: string;
    rowId: string;
    fields: Record<string, unknown>;
    crdtFields: string[];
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
        if (getFunctionName(reference as never) === "documents:read") {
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
  const fields = value as Record<string, unknown>;
  return `{${Object.keys(fields)
    .sort()
    .map((field) => `${JSON.stringify(field)}:${canonicalWireValidatorJson(fields[field])}`)
    .join(",")}}`;
}

describe("server surface", () => {
  test("requires only the component and app schema", () => {
    const embedded = defineEmbedded({ component, schema });
    expect(Object.keys(embedded).sort()).toEqual([
      "pull",
      "push",
      "remote",
      "replicated",
      "upload",
    ]);
  });

  test("selects the sole public wire from an explicit offer", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (
      embedded.pull as unknown as {
        _handler: (
          ctx: unknown,
          args: { request: { kind: "identity"; contractIds?: string[] } },
        ) => Promise<unknown>;
      }
    )._handler;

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
    const handler = (
      embedded.pull as unknown as {
        _handler: (
          ctx: unknown,
          args: { request: { kind: "identity"; contractIds: string[] } },
        ) => Promise<unknown>;
      }
    )._handler;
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
    const handler = (
      embedded.pull as unknown as {
        _handler: (ctx: unknown, args: unknown) => Promise<unknown>;
      }
    )._handler;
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
            if (getFunctionName(reference as never) === "documents:read") {
              return {
                embeddedResult: "eligible",
                installation,
                result: null,
                rows: [
                  {
                    table: "documents",
                    rowId: "documents:1",
                    fields: { _id: "documents:1" },
                    crdtFields: ["body"],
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
      handler: async (ctx) => await ctx.db.get("documents", document._id as never),
    });
    const crdt = {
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
          return { members: [], changes: [], crdt: [crdt] };
        }
        if (getFunctionName(reference as never) === "documents:read") {
          return await (
            read as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
          )._handler(ctx, args);
        }
        throw new Error("Unexpected query.");
      },
    };

    const result = await (
      embedded.pull as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler(ctx, {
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

    expect(result).toMatchObject({ crdt: [crdt] });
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
          rowsSeen.push((args as { rows: unknown[] }).rows);
          return { members: [], changes: [], crdt: [] };
        }
        if (getFunctionName(reference as never) === "documents:read") {
          return await (
            read as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
          )._handler(ctx, args);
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
    const pull = embedded.pull as unknown as {
      _handler: (ctx: unknown, args: unknown) => Promise<unknown>;
    };

    let read = embedded.replicated.query({
      args: {},
      crdt: { documents: [] },
      returns: v.any(),
      handler: async (ctx) => await ctx.db.get("documents", document._id as never),
    });
    await pull._handler(ctx, { request });
    expect(rowsSeen).toEqual([
      [expect.objectContaining({ crdtFields: ["body"], disclosedFields: [] })],
    ]);

    rowsSeen.length = 0;
    read = embedded.replicated.query({
      args: {},
      returns: v.any(),
      handler: async (ctx) => await ctx.db.get("documents", document._id as never),
    });
    await pull._handler(ctx, { request });
    expect(rowsSeen).toEqual([[expect.objectContaining({ crdtFields: ["body"] })]]);
    expect(rowsSeen[0]).toEqual([
      expect.not.objectContaining({ disclosedFields: expect.anything() }),
    ]);

    rowsSeen.length = 0;
    read = embedded.replicated.query({
      args: {},
      crdt: { documents: [] },
      returns: v.any(),
      handler: async (ctx) => {
        await ctx.db.get("documents", document._id as never);
        return { field: docField("documents", document._id, "body") };
      },
    });
    await pull._handler(ctx, { request });
    expect(
      rowsSeen[0],
      "a capability the query hands out discloses its field for replication",
    ).toEqual([expect.not.objectContaining({ disclosedFields: expect.anything() })]);
  });

  test("reports a causal read outside captured app-query membership as stale", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (
      embedded.pull as unknown as {
        _handler: (ctx: unknown, args: unknown) => Promise<unknown>;
      }
    )._handler;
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

  test("reports a causal read of an undeclared CRDT field as stale without reading effects", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (
      embedded.pull as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler;
    const probe = causalQueryProbe([
      { table: "documents", rowId: "documents:1", fields: {}, crdtFields: ["body"] },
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

  test("reports a checkpoint read of an undeclared CRDT field as stale without reading effects", async () => {
    const embedded = defineEmbedded({ component, schema });
    const handler = (
      embedded.pull as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler;
    let checkpointReads = 0;

    await expect(
      handler(
        {
          runQuery: async (reference: Record<PropertyKey, unknown>) => {
            if (reference === component.protocol.checkpointRead) {
              checkpointReads += 1;
              return { effects: [], continueCursor: null, isDone: true };
            }
            if (getFunctionName(reference as never) === "documents:read") {
              return {
                embeddedResult: "eligible",
                installation,
                result: null,
                rows: [
                  {
                    table: "documents",
                    rowId: "documents:1",
                    fields: {},
                    crdtFields: ["body"],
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
    const handler = (
      embedded.upload as unknown as {
        _handler: (ctx: unknown, args: unknown) => Promise<unknown>;
      }
    )._handler;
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
    const handler = (
      embedded.upload as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler;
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
    const handler = (
      embedded.upload as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler;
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

    const queryArgs = (query as unknown as { exportArgs(): string }).exportArgs();
    const mutationArgs = (mutation as unknown as { exportArgs(): string }).exportArgs();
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
      const metadata = registered as unknown as {
        __embeddedHandler?: unknown;
        __embeddedPlacement?: string;
      };
      expect(metadata.__embeddedHandler).toBe(handler);
      expect(metadata.__embeddedPlacement).toBe(placement);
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
        const returned = await ctx.db.get("documents", document._id as never);
        await ctx.db.get("documents", authorization._id as never);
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
    const result = await (
      query as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler(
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
      } as never,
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
    const disclosed = (
      result as {
        rows: Array<{
          table: string;
          rowId: string;
          fields: Record<string, unknown>;
          crdtFields: string[];
        }>;
      }
    ).rows;
    expect(disclosed).toEqual([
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
        crdtFields: ["body"],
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
        crdtFields: ["body"],
      },
    ]);
    for (const row of disclosed) expect(row.fields).not.toHaveProperty("secret");
  });

  test("captures selected CRDT fields with closed-world and legacy disclosure", async () => {
    const hosted = { _id: "documents:1", _creationTime: 1, owner: "owner-1" };
    const hydrated = { title: "title", body: "body" };
    const materializeCalls: Array<{ rows: Array<{ fields: string[] }> }> = [];
    const run = async (crdt: Record<string, readonly string[]> | undefined, readBody: boolean) => {
      const embedded = defineEmbedded({ component, schema });
      const query = embedded.replicated.query({
        ...(crdt === undefined ? {} : { crdt }),
        args: {},
        returns: v.any(),
        handler: async (ctx) => {
          const document = await ctx.db.get("documents", hosted._id as never);
          return readBody ? { body: document?.body } : document?.owner;
        },
      });
      return await (
        query as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
      )._handler(
        {
          ...documentQueryContext(hosted),
          runQuery: async (reference: unknown, args: unknown) => {
            if (reference !== component.protocol.materialize) return "components/embedded";
            const rows = (
              args as { rows: Array<{ table: string; rowId: string; fields: string[] }> }
            ).rows;
            materializeCalls.push({ rows });
            return rows.map(({ table, rowId, fields }) => ({
              table,
              rowId,
              values: Object.fromEntries(
                fields.flatMap((field) =>
                  field in hydrated ? [[field, hydrated[field as keyof typeof hydrated]]] : [],
                ),
              ),
            }));
          },
        } as never,
        {
          embeddedTransport: { kind: "capture", installation, stack: [], topLevel: true },
        },
      );
    };

    const selected = await run({ documents: ["body"] }, true);
    expect(materializeCalls.at(-1)?.rows[0]?.fields).toEqual(["body"]);
    expect(selected).toMatchObject({ result: { body: "body" } });

    const callsBeforeOmittedTable = materializeCalls.length;
    const omittedTable = await run({ counters: ["value"] }, false);
    expect(materializeCalls.length).toBe(callsBeforeOmittedTable);
    expect(omittedTable).toMatchObject({ result: "owner-1" });

    const legacy = await run(undefined, true);
    expect(materializeCalls.at(-1)?.rows[0]?.fields).toEqual(["body"]);
    expect(legacy).toMatchObject({ result: { body: "body" } });

    const listEmbedded = defineEmbedded({ component, schema });
    const listQuery = listEmbedded.replicated.query({
      crdt: { documents: [] },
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
    const listResult = await (
      listQuery as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler(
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
          if (reference === component.protocol.pull) return { changes: [], crdt: [], members: [] };
          throw new Error("title-only list must not hydrate body histories");
        },
      } as never,
      { embeddedTransport: { kind: "capture", installation, stack: [], topLevel: true } },
    );
    expect(listResult).toMatchObject({
      result: largeRows.map(({ title }) => title),
      rows: largeRows.map(({ _id, _creationTime, owner, title }) => ({
        table: "documents",
        rowId: _id,
        fields: { _id, _creationTime, owner, title },
        // Replication covers every declared field; the disclosed `fields` above never hydrate body.
        crdtFields: ["body"],
      })),
    });
  });

  test("a mutation discloses the CRDT fields it reads, and the rest never materialize", async () => {
    const embedded = defineEmbedded({ component, schema });
    const row = { _id: "documents:one", _creationTime: 1, owner: "owner-1", title: "t" };
    const invoke = (value: unknown, materializeCalls: unknown[]) =>
      (value as { _handler(ctx: unknown, args: unknown): Promise<unknown> })._handler(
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
    const owner = await invoke(
      embedded.replicated.mutation({
        args: {},
        crdt: { documents: [] },
        handler: async (ctx) => {
          const document = await ctx.db.get("documents", "documents:one" as never);
          expect(() => (document as { body?: unknown })?.body).toThrow(/body/);
          return document?.owner;
        },
      }),
      none,
    );
    expect(owner).toBe("owner-1");
    expect(none, "an undisclosed field is never hydrated").toEqual([]);

    const all: unknown[] = [];
    const body = await invoke(
      embedded.replicated.mutation({
        args: {},
        handler: async (ctx) => (await ctx.db.get("documents", "documents:one" as never))?.body,
      }),
      all,
    );
    expect(body).toBe("history");
    expect(all).toHaveLength(1);

    expect(() =>
      embedded.replicated.mutation({
        args: {},
        crdt: { documents: ["missing"] },
        handler: async () => null,
      }),
    ).toThrow(/Unknown CRDT field/);
  });

  test("completes results without returned documents outside the component", async () => {
    const embedded = defineEmbedded({ component, schema });
    const query = embedded.replicated.query({
      args: {},
      returns: v.string(),
      handler: async () => "ready",
    });
    let componentCalls = 0;
    const result = await (
      query as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler(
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
      } as never,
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
      crdt: [],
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
        const value = await ctx.db.get("documents", document._id as never);
        return { _id: value!._id, _creationTime: value!._creationTime, title: "Fabricated" };
      },
    });
    const result = await (
      query as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler(
      {
        ...documentQueryContext(document),
        runQuery: async (reference: unknown, args: unknown) =>
          reference === component.protocol.materialize
            ? materializeOverlays(() => document, args)
            : "components/embedded",
      } as never,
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
          crdtFields: ["body"],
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
        const value = await ctx.db.get("documents", document._id as never);
        return { id: value!._id, headline: (value as unknown as { title: string }).title };
      },
    });
    const result = (await (
      query as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler(
      {
        ...documentQueryContext(document),
        runQuery: async (reference: unknown, args: unknown) => {
          if (reference === component.protocol.materialize) {
            return materializeOverlays(() => document, args);
          }
          if (reference === component.protocol.pull) {
            return await (
              componentPull as unknown as {
                _handler: (ctx: unknown, args: unknown) => Promise<unknown>;
              }
            )._handler(
              { db: { query: () => ({ withIndex: () => ({ unique: async () => null }) }) } },
              args,
            );
          }
          return "components/embedded";
        },
      } as never,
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
    )) as {
      members: Array<{ table: string; rowId: string }>;
      changes: Array<{ op: string; table: string; rowId: string }>;
      result: unknown;
      resultRows: unknown[];
    };

    expect(result.members).toEqual([{ table: "documents", rowId: document._id }]);
    expect(result.changes).toMatchObject([{ op: "put", table: "documents", rowId: document._id }]);
    expect(result.result).toEqual({ id: document._id, headline: document.title });
    expect(result.resultRows).toEqual([]);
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
        const document = await ctx.db.get("documents", hosted._id as never);
        return document === null
          ? null
          : { body: document.body, slug: document.slug, title: document.title };
      },
    });
    const materializeCalls: unknown[] = [];

    const result = await (
      query as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler(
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
      } as never,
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
          crdtFields: ["body", "title"],
        },
      ],
    });
  });

  test("reads CRDT metadata through one exact field index lookup", async () => {
    const equality: Array<[string, unknown]> = [];
    const queries: string[] = [];
    const result = await (
      componentPull as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler(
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
            crdtFields: ["body"],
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
    expect(result).toMatchObject({ crdt: [] });
  });

  const runComponentPull = async (
    rows: Array<{ table: string; rowId: string; fields: unknown; crdtFields: string[] }>,
  ) =>
    (
      componentPull as unknown as {
        _handler: (
          ctx: unknown,
          args: unknown,
        ) => Promise<{ changes: Array<{ plainHash: string; fields: unknown }> }>;
      }
    )._handler(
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
    );

  test("excludes declared CRDT materializations from the plain pull hash", async () => {
    const base = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T", body: "v1" };
    const [{ plainHash }] = (
      await runComponentPull([
        { table: "documents", rowId: "documents:1", fields: base, crdtFields: ["body"] },
      ])
    ).changes;
    expect(plainHash).toBe(await hashDocument(base, ["body"]));
  });

  test("keeps the plain pull hash stable across a CRDT-only edit", async () => {
    const before = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T", body: "v1" };
    const after = { ...before, body: "collaborative-edit" };
    const [{ plainHash: hashBefore }] = (
      await runComponentPull([
        { table: "documents", rowId: "documents:1", fields: before, crdtFields: ["body"] },
      ])
    ).changes;
    const [{ plainHash: hashAfter }] = (
      await runComponentPull([
        { table: "documents", rowId: "documents:1", fields: after, crdtFields: ["body"] },
      ])
    ).changes;
    expect(hashAfter).toBe(hashBefore);
  });

  test("hashes the plain fast path with the CRDT-excluding document hash", async () => {
    const runtime = {
      moduleGraphHash: "modules",
      contractId: CURRENT_WIRE_CONTRACT_ID,
      schemaHash: "schema",
    };
    const fields = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T" };
    let componentCalls = 0;
    const ctx = {
      runQuery: async () => {
        componentCalls += 1;
        return null;
      },
    } as never;
    const result = (await completeQueryRows(
      ctx,
      component as never,
      runtime,
      [{ table: "documents", rowId: "documents:1", fields, crdtFields: [] }],
      fields,
    )) as { changes: Array<{ plainHash: string }> };
    expect(componentCalls).toBe(0);
    expect(result.changes[0]!.plainHash).toBe(await hashDocument(fields, []));
  });

  test("moves the plain pull hash for a plain or mixed edit", async () => {
    const before = { _id: "documents:1", _creationTime: 1, owner: "o", title: "T", body: "v1" };
    const plainEdit = { ...before, title: "T2" };
    const mixedEdit = { ...before, title: "T2", body: "v2" };
    const hashOf = async (fields: unknown) =>
      (
        await runComponentPull([
          { table: "documents", rowId: "documents:1", fields, crdtFields: ["body"] },
        ])
      ).changes[0]!.plainHash;
    const hashBefore = await hashOf(before);
    expect(await hashOf(plainEdit)).not.toBe(hashBefore);
    expect(await hashOf(mixedEdit)).not.toBe(hashBefore);
    expect(await hashOf(mixedEdit)).toBe(await hashOf(plainEdit));
  });

  const cacheRuntime = {
    moduleGraphHash: "modules",
    contractId: CURRENT_WIRE_CONTRACT_ID,
    schemaHash: "schema",
  };
  const cacheCtx = {
    runQuery: async () => {
      throw new Error("Retained-result matcher must not enter the component.");
    },
  } as never;
  const skeletonOf = async (
    authored: unknown,
    rows: Array<{ table: string; rowId: string; fields: unknown }>,
  ) =>
    (await completeQueryRows(
      cacheCtx,
      component as never,
      cacheRuntime,
      rows.map((row) => ({ ...row, crdtFields: [] })),
      authored,
    )) as { result: unknown; resultRows: Array<{ path: string; table: string; rowId: string }> };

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
    handler: (ctx: { db: any; runMutation: any }) => Promise<unknown>,
    identity: { tokenIdentifier: string } | null = null,
    seedRows?: Array<Record<string, unknown>>,
    reads: unknown[] = [],
    inserts: Array<{ mutationId: string; ordinal: number; table: string }> = [],
    schemaDefinition: EmbeddedSchemaDefinition = schema,
    crdt?: Record<string, string[]>,
  ) => {
    const commit = { [Symbol.for("toReferencePath")]: "components/embedded/protocol:commit" };
    const replayComponent = {
      protocol: {
        installation: {},
        pull: componentPullReference,
        commit,
        materialize: componentMaterializeReference,
      },
      rev: {
        create: {
          [Symbol.for("toReferencePath")]: "_reference/childComponent/embedded/rev/create",
        },
        get: {},
      },
      crdt: { remove: componentCrdtRemoveReference },
    } as unknown as ComponentApi<"embedded">;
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
      fingerprint: "fingerprint",
      logicalFingerprint: "logical-fingerprint",
      tokenHash: await hashValue({ requestId: "request-1", functionName: "counters:bump" }),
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
      crdt: effects,
      revisionCheckpoints: [],
    };
    const settlementStub = {
      mutationId: "mutation-1",
      outcome: "applied",
      result: null,
      inserts: [],
      schedules: [],
      uploads: [],
      revisions: [],
      crdt: [],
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
        if (reference === componentCrdtRemoveReference) {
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
      ...(crdt === undefined ? {} : { crdt }),
      handler: handler as never,
    });
    const result = await (
      bump as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler(ctx, { embeddedReplay: envelope });
    return { result, patches, commits, materializes, rowId };
  };

  let effectOrdinal = 0;
  const countEffect = async (rowId: string, delta: number) => {
    effectOrdinal += 1;
    const payload = new TextEncoder().encode(`count:${effectOrdinal}`).buffer as ArrayBuffer;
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
    const payload = bytes.slice().buffer as ArrayBuffer;
    return {
      effectId: `effect:${effectOrdinal}`,
      actorId: "00000000000000000000000000000007",
      table,
      rowId,
      field,
      kind,
      payload,
      hash: await bytesHash(payload),
      intent: { op: "apply" as const, updateHash: await bytesHash(payload) },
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

  test("requires a replay range index while component witnesses permit omission", () => {
    const embedded = defineEmbedded({ component, schema });
    const args = JSON.parse((embedded.push as unknown as { exportArgs(): string }).exportArgs());
    const replayReads = args.value.request.fieldType.value[0].value.reads.fieldType.value;
    const replayRange = replayReads.value.find(
      (member: { value: { kind: { fieldType: { value: string } } } }) =>
        member.value.kind.fieldType.value === "range",
    );
    expect(replayRange.value.index.optional).toBe(false);
    expect(readWitnessValidator.members[1].fields.index.isOptional).toBe("optional");
  });

  test("accepts range witnesses up to the per-mutation cap", async () => {
    const reads = Array.from({ length: 1_024 }, rangeWitness);
    const { result } = await replayHarness([], async () => null, null, undefined, reads);
    expect(result).toMatchObject({ kind: "embeddedReplay", result: null });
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
    expect(result).toMatchObject({ kind: "embeddedReplay", result: null });
    expect(patches).toEqual([]);
    expect(commits).toHaveLength(1);
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect(request.crdt).toHaveLength(2);
    expect(request.changes).toEqual([]);
    expect((request.settlement as { outcome: string }).outcome).toBe("applied");
  });

  test("replays opaque updates for every declared root through ctx.db.merge.apply", async () => {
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
          await ctx.db.merge.apply(effect.table, effect.rowId, effect.field, {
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
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    const committed = request.crdt as Array<{
      effectId: string;
      field: string;
      intent: { op: string; updateHash: string };
      kind: string;
      payload: ArrayBuffer;
      actorId: string;
    }>;
    expect(committed).toHaveLength(4);
    for (const [index, effect] of effects.entries()) {
      expect(committed[index]).toMatchObject({
        effectId: effect.effectId,
        field: effect.field,
        intent: effect.intent,
        kind: effect.kind,
        actorId: effect.actorId,
      });
      expect(new Uint8Array(committed[index]!.payload)).toEqual(new Uint8Array(effect.payload));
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
      observed.push(((await ctx.db.get("counters", rowId)) as { value: unknown }).value);
      await ctx.runMutation(componentCrdtRemoveReference, { table: "counters", rowId });
      observed.push(((await ctx.db.get("counters", rowId)) as { value: unknown }).value);
      return null;
    });
    expect(observed).toEqual([0, 41]);
    expect(materializes).toBe(2);
  });

  test("keeps only plain-write rows in applied authoritative for a mixed mutation", async () => {
    const crdtRow = "counters:1";
    const plainRow = "counters:2";
    const { commits } = await replayHarness(
      [await countEffect(crdtRow, 1)],
      async (ctx) => {
        await ctx.db.count.add("counters", crdtRow, "value", 1);
        await ctx.db.patch("counters", plainRow, { owner: "z" });
        return null;
      },
      null,
      [
        { _id: crdtRow, _creationTime: 1, owner: "o", value: 0 },
        { _id: plainRow, _creationTime: 2, owner: "o", value: 0 },
      ],
    );
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect(request.crdt).toHaveLength(1);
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
    const payload = new TextEncoder().encode(`seed:${effectOrdinal}`).buffer as ArrayBuffer;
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

  test("settles a client insert whose CRDT field is seeded under its local row id", async () => {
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
    expect(result).toMatchObject({ kind: "embeddedReplay", result: null });
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    const committed = request.crdt as Array<{ rowId: string; field: string }>;
    const inserted = (request.settlement as { inserts: Array<{ id: string }> }).inserts;
    expect(committed).toHaveLength(1);
    expect(inserted).toHaveLength(1);
    // The component keys crdtFields by rowId, so the effect must arrive under the hosted id.
    expect(committed[0]!.rowId).toBe(inserted[0]!.id);
    expect(committed[0]!.rowId).not.toBe(local);
  });

  test("settles an insert when an empty CRDT field has no wire initializer", async () => {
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
    expect(result).toMatchObject({ kind: "embeddedReplay", result: null });
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect(request.crdt).toMatchObject([{ field: "members", rowId: expect.any(String) }]);
    expect((request.settlement as { inserts: Array<{ id: string }> }).inserts).toHaveLength(1);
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
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    const committed = request.crdt as Array<{ rowId: string; intent: { value: unknown } }>;
    const inserted = (request.settlement as { inserts: Array<{ id: string }> }).inserts;
    expect(inserted).toHaveLength(2);
    expect(committed.map((effect) => effect.rowId)).toEqual([inserted[0]!.id, inserted[1]!.id]);
    expect(committed.map((effect) => effect.intent.value)).toEqual(["first", "second"]);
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
    const payload = new TextEncoder().encode(`splice:${effectOrdinal}`).buffer as ArrayBuffer;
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
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect(request.crdt).toHaveLength(1);
  });

  test("authorizes an astral splice in the causal engine's Unicode-scalar units", async () => {
    effectOrdinal += 1;
    const payload = new TextEncoder().encode(`splice:${effectOrdinal}`).buffer as ArrayBuffer;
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
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect(request.crdt).toHaveLength(1);
  });

  test("rejects a first splice whose seed is not the value the handler validated", async () => {
    effectOrdinal += 1;
    const payload = new TextEncoder().encode(`splice:${effectOrdinal}`).buffer as ArrayBuffer;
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
    const payload = new TextEncoder().encode(`splice:${effectOrdinal}`).buffer as ArrayBuffer;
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
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect((request.crdt as Array<{ rowId: string }>)[0]!.rowId).toBe(hosted);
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
      handler: (async (ctx: { db: any }) => {
        await ctx.db.insert("documents", { owner: "o", title: "T", body: "seed" });
        return null;
      }) as never,
    });
    await expect(
      (
        create as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
      )._handler(hostedCtx, {}),
    ).rejects.toThrow(/hosted insert cannot create the collaborative field documents\.body/);
    expect(rows).toEqual([]);
  });

  test("verifies CRDT read witnesses only for fields the mutation disclosed", async () => {
    const reads = [
      {
        kind: "point" as const,
        table: "counters",
        rowId: "counters:1",
        plainHash: await hashDocument({ owner: "o", value: 0 }, ["value", "members"]),
        crdt: [
          { field: "value", epoch: 0 },
          { field: "members", epoch: 0 },
        ],
      },
    ];
    const witnessed = async (crdt?: Record<string, string[]>) => {
      const { commits } = await replayHarness(
        [],
        async () => null,
        null,
        undefined,
        reads,
        [],
        schema,
        crdt,
      );
      const verification = (commits[0]!.request as { verification: { witnesses: unknown[] } })
        .verification;
      return (verification.witnesses as Array<{ field: string }>).map(({ field }) => field);
    };
    expect(await witnessed()).toEqual(["value", "members"]);
    expect(await witnessed({ counters: ["value"] })).toEqual(["value"]);
    expect(await witnessed({ counters: [] })).toEqual([]);
  });

  test("rejects a mutation whose CRDT read witnesses exceed the component argument cap", async () => {
    const reads = Array.from({ length: 129 }, (_unused, row) => ({
      kind: "point" as const,
      table: "documents",
      rowId: `documents:${row + 1}`,
      plainHash: "unmatched",
      crdt: Array.from({ length: 64 }, (_ignored, field) => ({
        field: "body",
        epoch: field,
      })),
    }));
    await expect(replayHarness([], async () => null, null, [], reads)).rejects.toThrow(
      /at most 8192 CRDT read witnesses; this one carries 8256/,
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
    expect((caught as Error).message).toBe(
      "count.add: counters.value delta must be a finite number",
    );
    expect((caught as { data?: unknown }).data).toBeUndefined();
    expect(result).toMatchObject({ kind: "embeddedReplay", result: null });
    expect(patches).toEqual([]);
    expect(commits).toHaveLength(1);
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect(request.crdt).toHaveLength(0);
    expect((request.settlement as { outcome: string }).outcome).toBe("applied");
  });

  const uuidV4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

  test("replays deterministic entropy from the recorded seed", async () => {
    const draws: unknown[] = [];
    const rejections: string[] = [];
    await replayHarness([], async () => {
      draws.push(Math.random());
      draws.push(crypto.randomUUID());
      draws.push([...crypto.getRandomValues(new Uint8Array(10))]);
      try {
        crypto.getRandomValues(new Float64Array(2) as never);
      } catch (error) {
        rejections.push((error as Error).name);
      }
      try {
        crypto.getRandomValues(new Uint8Array(65_537));
      } catch (error) {
        rejections.push((error as Error).name);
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
    expect((caught as Error).message).toBe(
      "text.splice: change range is outside the current value",
    );
    expect(result).toMatchObject({ kind: "embeddedReplay", result: null });
    expect(patches).toEqual([]);
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect(request.crdt).toHaveLength(0);
    expect((request.settlement as { outcome: string }).outcome).toBe("applied");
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
    expect((caught as Error).message).toBe(
      "count.add: counters.value result must be a finite number",
    );
    expect(patches).toEqual([]);
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect(request.crdt).toHaveLength(0);
  });

  test("throws the client's exact message for every pre-effect intent validation", async () => {
    const rowId = "counters:1";
    const docId = "documents:1";
    const captured = async (
      seedRow: Record<string, unknown>,
      call: (ctx: { db: any }) => Promise<unknown>,
    ): Promise<string> => {
      let message = "no throw";
      await replayHarness(
        [],
        async (ctx) => {
          try {
            await call(ctx);
          } catch (error) {
            message = (error as Error).message;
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
        return (error as Error).message;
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
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect(request.crdt).toHaveLength(2);
    expect((request.settlement as { outcome: string }).outcome).toBe("applied");
  });

  test("commits by replica identity and never carries an identity key", async () => {
    const { commits } = await replayHarness([], async () => null);
    const request = (commits[0] as { request: Record<string, unknown> }).request;
    expect(request).toMatchObject({
      replicaId: "0123456789abcdef0123456789abcdef",
      commitSeq: 1n,
      consumedSeq: 0n,
    });
    expect(request).not.toHaveProperty("identityKey");
  });

  test("records the identity attribute only for an authenticated settlement", async () => {
    const unauthenticated = await replayHarness([], async () => null);
    const unauthedRequest = (unauthenticated.commits[0] as { request: Record<string, unknown> })
      .request;
    expect(unauthedRequest).not.toHaveProperty("identity");

    const authenticated = await replayHarness([], async () => null, {
      tokenIdentifier: "issuer|subject",
    });
    const authedRequest = (authenticated.commits[0] as { request: Record<string, unknown> })
      .request;
    expect(authedRequest.identity).toBe(await hashValue("issuer|subject"));
    expect(authedRequest).not.toHaveProperty("identityKey");
  });

  test("rejects internal, foreign, and cyclic query targets", async () => {
    const embedded = defineEmbedded({ component, schema });
    const internal = embedded.replicated.internalQuery({ args: {}, handler: async () => null });
    const local = embedded.replicated.query({ args: {}, handler: async () => null });
    const context = (name: string, visibility: "public" | "internal") =>
      ({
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
      }) as never;
    const transport = (installation: string, stack: string[] = []) => ({
      embeddedTransport: { kind: "capture", installation, stack, topLevel: true },
    });

    const handler = (registered: unknown) =>
      (registered as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> })._handler;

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
      crdt: { documents: ["title"] },
      args: {},
      returns: v.any(),
      handler: async (ctx) => {
        const document = await ctx.db.get("documents", childDocument._id as never);
        return { owner: document?.owner, title: document?.title };
      },
    });
    const childReference = makeFunctionReference<"query">("documents:child");
    const parent = embedded.replicated.query({
      crdt: { documents: [] },
      args: {},
      returns: v.any(),
      handler: async (ctx) => {
        const document = await ctx.db.get("documents", parentDocument._id as never);
        return {
          child: await ctx.runQuery(childReference, {}),
          owner: document?.owner,
        };
      },
    });
    const registered = (value: unknown) =>
      (value as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> })._handler;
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
        if (reference === component.protocol.pull) return { changes: [], crdt: [], members: [] };
        if (reference === component.protocol.materialize) {
          return materializeOverlays((id) => documents.get(id), args);
        }
        if (getFunctionName(reference as never) === "documents:child") {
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
    expect(
      (result as { rows: Array<{ rowId: string; fields: Record<string, unknown> }> }).rows,
    ).toEqual([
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
        crdtFields: ["body", "title"],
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
        crdtFields: ["body", "title"],
        disclosedFields: ["title"],
      },
    ]);
  });

  test("rejects unqualified reads of remote tables from replicated queries", async () => {
    const embedded = defineEmbedded({ component, schema });
    const read = embedded.replicated.query({
      args: { id: v.string() },
      handler: async (ctx, args) => await ctx.db.get(args.id as never),
    });
    const remoteId = "receipts:remote";
    const invoke = (ctx: unknown, args: unknown) =>
      (read as unknown as { _handler(ctx: unknown, args: unknown): Promise<unknown> })._handler(
        ctx,
        args,
      );

    await expect(
      invoke(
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
        await (ctx.db as any)
          .query("documents")
          .withIndex("by_secret", () => null)
          .first(),
    });
    const mutation = embedded.replicated.internalMutation({
      args: {},
      handler: async (ctx) =>
        await (ctx.db as any)
          .query("documents")
          .withIndex("by_secret", () => null)
          .first(),
    });
    const db = {
      query: () => ({
        withIndex: () => {
          throw new Error("remote index reached the real database");
        },
      }),
    };
    const invoke = (value: unknown) => (ctx: unknown, args: unknown) =>
      (value as { _handler(ctx: unknown, args: unknown): Promise<unknown> })._handler(ctx, args);
    const meta = (visibility: "public" | "internal") => ({
      getFunctionMetadata: async () => ({ name: "documents:index", visibility }),
    });

    await expect(invoke(query)({ db, meta: meta("public") }, {})).rejects.toThrow(
      /remote index documents\.by_secret/,
    );
    await expect(invoke(mutation)({ db, meta: meta("internal") }, {})).rejects.toThrow(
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
    const invoke = (ctx: unknown, args: unknown) =>
      (parent as unknown as { _handler(ctx: unknown, args: unknown): Promise<unknown> })._handler(
        ctx,
        args,
      );

    await expect(
      invoke(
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
    const revCreate = {
      [Symbol.for("toReferencePath")]: "_reference/childComponent/embedded/rev/create",
    };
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
        await (ctx.runMutation as any)(revCreate, {
          table: "documents",
          rowId: "documents:one",
          deleted: false,
          value: { owner: "owner", title: "title", body: "body", secret: "hidden" },
        }),
    });
    const invoke = (value: unknown) => (ctx: unknown, args: unknown) =>
      (value as { _handler(ctx: unknown, args: unknown): Promise<unknown> })._handler(ctx, args);
    const base = {
      db: {},
      meta: {
        getFunctionMetadata: async () => ({ name: "documents:test", visibility: "internal" }),
      },
    };
    await expect(invoke(rejected)({ ...base, runMutation: async () => null }, {})).rejects.toThrow(
      /cannot call nested app mutations/,
    );

    let forwarded: Record<string, unknown> | undefined;
    const result = await invoke(revision)(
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
            crdt: [],
          };
        },
      },
      {},
    );
    expect(forwarded?.value).not.toHaveProperty("secret");
    expect((result as any).value).not.toHaveProperty("secret");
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
    crdt: [],
    revisionCheckpoints: [],
  });
  const invokePush = (embedded: { push: unknown }, ctx: unknown, request: unknown) =>
    (
      embedded.push as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
    )._handler(ctx, { request });

  test("exports replica progress without legacy client fields", () => {
    const embedded = defineEmbedded({ component, schema });
    const push = JSON.parse(
      (embedded.push as unknown as { exportArgs(): string }).exportArgs(),
    ) as {
      value: { request: { fieldType: { value: Array<{ value: Record<string, unknown> }> } } };
    };
    const variants = push.value.request.fieldType.value.map((variant) => variant.value);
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
      component: {
        protocol: { installation: {}, pull: componentPullReference },
      } as unknown as ComponentApi<"embedded">,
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

  test("recomputes the dedup logical fingerprint server-side and ignores the client value", async () => {
    const pushComponent = {
      protocol: { installation: {}, pull: componentPullReference },
    } as unknown as ComponentApi<"embedded">;
    const embedded = defineEmbedded({ component: pushComponent, schema });
    const captured: Array<Record<string, unknown>> = [];
    const ctx = {
      auth: { getUserIdentity: async () => null },
      meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
      runMutation: async (_reference: unknown, args: Record<string, unknown>) => {
        captured.push(args.embeddedReplay as Record<string, unknown>);
        return {
          kind: "embeddedReplay",
          settlement: { outcome: "applied", mutationId: "mutation-1" },
        };
      },
    };

    await invokePush(embedded, ctx, mutationPushRequest("documents:write", { title: "A" }));
    await invokePush(embedded, ctx, mutationPushRequest("documents:write", { title: "B" }));

    const serverA = await hashValue({
      functionName: "documents:write",
      args: { title: "A" },
    });
    const serverB = await hashValue({
      functionName: "documents:write",
      args: { title: "B" },
    });
    expect(captured.map((entry) => entry.logicalFingerprint)).toEqual([serverA, serverB]);
    expect(captured[0]!.logicalFingerprint).not.toBe("client-supplied-forged");
    expect(serverA).not.toBe(serverB);
  });

  test("settles a push to a target that became remote without invoking it", async () => {
    const commit = {
      [Symbol.for("toReferencePath")]: "components/embedded/protocol:commit",
    };
    const pushComponent = {
      protocol: { commit, installation: {}, pull: componentPullReference },
    } as unknown as ComponentApi<"embedded">;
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
        if (reference === commit) return (args.request as { settlement: unknown }).settlement;
        targetInvocations += 1;
        return {
          kind: "embeddedReplay",
          settlement: { outcome: "applied", mutationId: "mutation-1" },
        };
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
    const commit = {
      [Symbol.for("toReferencePath")]: "components/embedded/protocol:commit",
    };
    const embedded = defineEmbedded({
      component: {
        protocol: { commit, installation: {}, pull: componentPullReference },
      } as unknown as ComponentApi<"embedded">,
      schema,
    });
    let targetInvocations = 0;
    const ctx = {
      auth: { getUserIdentity: async () => null },
      meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
      runMutation: async (reference: unknown, args: Record<string, unknown>) => {
        if (reference === commit) return (args.request as { settlement: unknown }).settlement;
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
    const commit = {
      [Symbol.for("toReferencePath")]: "components/embedded/protocol:commit",
    };
    const pushComponent = {
      protocol: { commit, installation: {}, pull: componentPullReference },
    } as unknown as ComponentApi<"embedded">;
    const embedded = defineEmbedded({ component: pushComponent, schema });
    let committed: Record<string, unknown> | undefined;
    const ctx = {
      auth: { getUserIdentity: async () => null },
      meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
      runMutation: async (reference: unknown, args: Record<string, unknown>) => {
        if (reference === commit) {
          committed = args;
          return (args.request as { settlement: unknown }).settlement;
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

  test("normalizes cached failure payloads before returning a canonical push settlement", async () => {
    const pushComponent = {
      protocol: { installation: {}, pull: componentPullReference },
    } as unknown as ComponentApi<"embedded">;
    const embedded = defineEmbedded({ component: pushComponent, schema });
    const base = {
      mutationId: "mutation-1",
      inserts: [],
      schedules: [],
      uploads: [],
      revisions: [],
      crdt: [],
      authoritative: [],
    };
    const cases = [
      {
        settlement: { ...base, outcome: "conflict", error: { code: "CUT4_SEED", reason: "raw" } },
        expected: "EMBEDDED_CONFLICT",
      },
      {
        settlement: { ...base, outcome: "rebase", error: { code: "anything", reason: "raw" } },
        expected: "EMBEDDED_REBASE",
      },
      {
        settlement: {
          ...base,
          outcome: "rejected",
          error: { code: "EMBEDDED_DIVERGENCE", reason: "raw" },
        },
        expected: "EMBEDDED_DIVERGENCE",
      },
      {
        settlement: { ...base, outcome: "rejected", error: { code: "CUT4_SEED", reason: "raw" } },
        expected: "EMBEDDED_REJECTED",
      },
    ];

    for (const { settlement, expected } of cases) {
      const ctx = {
        auth: { getUserIdentity: async () => null },
        meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
        runMutation: async () => {
          throw new ConvexError({ code: "EMBEDDED_DUPLICATE", settlement });
        },
      };
      const response = await invokePush(embedded, ctx, mutationPushRequest("documents:write", {}));
      expect(response).toMatchObject({ outcome: settlement.outcome, error: { code: expected } });
      expect((response as { error: Record<string, unknown> }).error).toEqual(
        settlement.outcome === "rejected" ? { code: expected, reason: "raw" } : { code: expected },
      );
    }
  });

  test("bounds a rejection reason and drops an empty one", async () => {
    const pushComponent = {
      protocol: { installation: {}, pull: componentPullReference },
    } as unknown as ComponentApi<"embedded">;
    const embedded = defineEmbedded({ component: pushComponent, schema });
    const base = {
      mutationId: "mutation-1",
      inserts: [],
      schedules: [],
      uploads: [],
      revisions: [],
      crdt: [],
      authoritative: [],
      outcome: "rejected",
    };
    const cases = [
      { reason: "x".repeat(2_000), expected: "x".repeat(512) },
      { reason: "", expected: undefined },
      { reason: 7, expected: undefined },
    ];
    for (const { reason, expected } of cases) {
      const settlement = { ...base, error: { code: "EMBEDDED_REJECTED", reason } };
      const ctx = {
        auth: { getUserIdentity: async () => null },
        meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
        runMutation: async () => {
          throw new ConvexError({ code: "EMBEDDED_DUPLICATE", settlement });
        },
      };
      const response = await invokePush(embedded, ctx, mutationPushRequest("documents:write", {}));
      expect((response as { error: Record<string, unknown> }).error).toEqual(
        expected === undefined
          ? { code: "EMBEDDED_REJECTED" }
          : { code: "EMBEDDED_REJECTED", reason: expected },
      );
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
      (
        embedded.pull as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> }
      )._handler(ctx, {
        request: { kind: "live", functionName: "admin:peek", args: {}, runtime: pushRuntime },
      }),
    ).rejects.toThrow(/cannot invoke remote query admin:peek/);
    expect(queries).toBe(0);
  });

  test("exports exact transport request variants", () => {
    const embedded = defineEmbedded({ component, schema });
    type ExportedUnion = {
      type: string;
      value: Array<{ value: Record<string, { optional: boolean }> }>;
    };
    type ExportedArgs = {
      type: string;
      value: { request: { fieldType: ExportedUnion; optional: boolean } };
    };
    const push = JSON.parse(
      (embedded.push as unknown as { exportArgs(): string }).exportArgs(),
    ) as ExportedArgs;
    const pull = JSON.parse(
      (embedded.pull as unknown as { exportArgs(): string }).exportArgs(),
    ) as ExportedArgs;
    const upload = JSON.parse(
      (embedded.upload as unknown as { exportArgs(): string }).exportArgs(),
    ) as { type: string; value: Record<string, { optional: boolean }> };
    const pushRequest = push.value.request.fieldType;
    const pullRequest = pull.value.request.fieldType;

    expect(push.type).toBe("object");
    expect(push.value.request.optional).toBe(false);
    expect(pushRequest.type).toBe("union");
    const pushKinds = WIRE_SURFACE.discriminators.push;
    for (const [index, kind] of pushKinds.entries()) {
      const shape = WIRE_SURFACE.push[kind] as {
        fields: readonly string[];
        optional?: readonly string[];
      };
      expect(Object.keys(pushRequest.value[index]!.value).sort()).toEqual([...shape.fields].sort());
      for (const field of shape.optional ?? []) {
        expect(pushRequest.value[index]!.value[field]?.optional).toBe(true);
      }
    }
    expect(pull.type).toBe("object");
    expect(pull.value.request.optional).toBe(false);
    expect(pullRequest.type).toBe("union");
    const pullKinds = WIRE_SURFACE.discriminators.pull;
    for (const [index, kind] of pullKinds.entries()) {
      const shape = WIRE_SURFACE.pull[kind] as {
        fields: readonly string[];
        optional?: readonly string[];
      };
      expect(Object.keys(pullRequest.value[index]!.value).sort()).toEqual([...shape.fields].sort());
      for (const field of shape.optional ?? []) {
        expect(pullRequest.value[index]!.value[field]?.optional).toBe(true);
      }
    }
    expect(pullRequest.value[2]!.value.runtime?.optional).toBe(false);
    expect(pullRequest.value[2]!.value.functionName?.optional).toBe(false);
    expect(pullRequest.value[2]!.value).not.toHaveProperty("clientId");
    expect(pullRequest.value[2]!.value).not.toHaveProperty("crdt");
    expect(upload.type).toBe("object");
    expect(Object.keys(upload.value).sort()).toEqual([...WIRE_SURFACE.upload.fields].sort());
    for (const field of WIRE_SURFACE.upload.optional ?? []) {
      expect(upload.value[field]?.optional).toBe(true);
    }
    const digest = (value: unknown) =>
      `sha256:${createHash("sha256").update(canonicalWireValidatorJson(value)).digest("hex")}`;
    // These are digests of the full, recursively canonicalized Convex ValidatorJSON exports—not
    // a field-name approximation. Changing any nested type, optionality, literal, union member,
    // or return shape therefore changes the descriptor and its computed wire contract hash.
    expect({
      pullArgs: digest(
        JSON.parse((embedded.pull as unknown as { exportArgs(): string }).exportArgs()),
      ),
      pushArgs: digest(
        JSON.parse((embedded.push as unknown as { exportArgs(): string }).exportArgs()),
      ),
      uploadArgs: digest(
        JSON.parse((embedded.upload as unknown as { exportArgs(): string }).exportArgs()),
      ),
      pullReturns: digest(
        JSON.parse((embedded.pull as unknown as { exportReturns(): string }).exportReturns()),
      ),
      pushReturns: digest(
        JSON.parse((embedded.push as unknown as { exportReturns(): string }).exportReturns()),
      ),
      uploadReturns: digest(
        JSON.parse((embedded.upload as unknown as { exportReturns(): string }).exportReturns()),
      ),
    }).toEqual(WIRE_SURFACE.validators);
  });

  test("names one checkpoint manifest shape across pull's live and checkpoint variants", () => {
    const embedded = defineEmbedded({ component, schema });
    type ExportedField = { fieldType: ExportedType; optional: boolean };
    type ExportedType = {
      type: string;
      value?: ExportedType | Array<ExportedType> | Record<string, ExportedField>;
    };
    const returns = JSON.parse(
      (embedded.pull as unknown as { exportReturns(): string }).exportReturns(),
    ) as { value: Array<{ value: Record<string, ExportedField> }> };
    const variant = (field: string) =>
      returns.value.find((member) => member.value[field] !== undefined)!;
    const array = variant("crdt").value.crdt!.fieldType.value as ExportedType;
    const element = array.value as Record<string, ExportedField>;
    const live = element.checkpoint!;
    const page = variant("chunks").value.checkpoint!;

    // The pull driver assembles a checkpoint over many pages and refuses the transfer when the
    // manifest it re-reads differs, so the two variants must name the same fields, including the
    // `epoch` that separates an in-epoch fold from a reroot.
    const fields = (field: ExportedField) => field.fieldType.value as Record<string, ExportedField>;
    expect(Object.keys(fields(live)).sort()).toEqual([
      "bytes",
      "epoch",
      "hash",
      "id",
      "throughCursor",
    ]);
    expect(fields(live).epoch?.optional).toBe(false);
    expect(fields(live).throughCursor?.optional).toBe(true);
    expect(live.optional).toBe(true);
    expect(canonicalWireValidatorJson(fields(live))).toBe(canonicalWireValidatorJson(fields(page)));
  });

  test("does not add engine tables to the app schema", () => {
    const exported = JSON.parse((schema as unknown as { export(): string }).export()) as {
      tables: Array<{ tableName: string }>;
    };
    expect(exported.tables.map((table) => table.tableName)).toEqual([
      "documents",
      "counters",
      "receipts",
    ]);
  });

  const hostedIntentError = async (
    invoke: (ctx: { db: { text: any; count: any; set: any } }) => Promise<unknown>,
  ) => {
    const embedded = defineEmbedded({ component, schema });
    const registered = embedded.remote.mutation({ args: {}, handler: invoke as never });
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
    await (registered as unknown as { _handler: (ctx: unknown, args: unknown) => Promise<unknown> })
      ._handler(ctx, {})
      .catch((error: unknown) => {
        caught = error;
      });
    return caught;
  };

  test("does not expose replicated CRDT intent methods to remote mutations", async () => {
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
    const tables: Record<string, Array<Record<string, any>>> = {
      revisions,
      snapshots: [],
      crdtFields: [],
    };
    const db = {
      query: (table: string) => ({
        withIndex: (_index: string, range?: (q: any) => any) => {
          const eqs: Array<[string, unknown]> = [];
          const q = {
            eq: (field: string, value: unknown) => {
              eqs.push([field, value]);
              return q;
            },
          };
          if (range) range(q);
          const matched = tables[table].filter((row) =>
            eqs.every(([field, value]) => row[field] === value),
          );
          return {
            unique: async () => (matched.length ? matched[0] : null),
            take: async () => matched,
          };
        },
      }),
      patch: async (table: string, id: string, partial: Record<string, unknown>) => {
        Object.assign(
          tables[table].find((row) => row._id === id)!,
          partial,
        );
      },
    };
    const restore = (revId: string) =>
      (
        revisionRestore as unknown as {
          _handler: (ctx: unknown, args: unknown) => Promise<unknown>;
        }
      )._handler({ db }, { table: "documents", rowId: "documents:1", revId });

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
