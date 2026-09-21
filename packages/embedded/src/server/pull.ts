import { ConvexError, v, type Infer } from "convex/values";
import {
  queryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";

import { mergeCheckpointManifestValidator } from "../component/model";
import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  currentRuntime,
  selectWireContractId,
} from "../contract/wire";
import { canonicalJson, hashValue } from "../lib/hash";
import { record } from "../lib/record";
import { fieldValue } from "../schema/field";
import type { Embedded } from "./define";
import {
  assertReplicated,
  completeQueryRows,
  invokeQueryCapture,
  liveResultValidator,
  replicatedMergeRow,
} from "./query";
import { runtimeRequestValidator } from "./replay";

const pullRequestValidator = v.union(
  v.object({
    kind: v.literal("identity"),
    contractIds: v.array(v.string()),
  }),
  v.object({
    kind: v.literal("live"),
    functionName: v.string(),
    args: v.any(),
    runtime: runtimeRequestValidator,
  }),
  v.object({
    kind: v.literal("checkpoint"),
    functionName: v.string(),
    args: v.any(),
    runtime: runtimeRequestValidator,
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    checkpointId: v.string(),
    epoch: v.number(),
    cursor: v.union(v.string(), v.null()),
  }),
  v.object({
    kind: v.literal("causal"),
    functionName: v.string(),
    args: v.any(),
    runtime: runtimeRequestValidator,
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    epoch: v.number(),
    cursor: v.union(v.string(), v.null()),
  }),
  v.object({
    kind: v.literal("cursor"),
    functionName: v.string(),
    args: v.any(),
    runtime: runtimeRequestValidator,
    path: v.string(),
    boundary: v.object({
      rowId: v.string(),
      values: v.array(
        v.union(
          v.object({ field: v.string(), value: v.any() }),
          v.object({ field: v.string(), missing: v.literal(true) }),
        ),
      ),
    }),
    cursor: v.union(v.string(), v.null()),
  }),
);

const effectsValidator = v.array(
  v.object({ effectId: v.string(), cursor: v.string(), bytes: v.bytes(), hash: v.string() }),
);

const pullReturnsValidator = v.union(
  v.object({
    identity: v.any(),
    identityKey: v.optional(v.string()),
    contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
  }),
  liveResultValidator,
  v.object({
    checkpoint: mergeCheckpointManifestValidator,
    chunks: v.array(v.object({ ordinal: v.number(), bytes: v.bytes(), hash: v.string() })),
    effects: effectsValidator,
    continueCursor: v.union(v.string(), v.null()),
    isDone: v.boolean(),
  }),
  v.object({
    effects: effectsValidator,
    continueCursor: v.union(v.string(), v.null()),
    isDone: v.boolean(),
  }),
  v.object({ kind: v.literal("stale") }),
  v.object({
    found: v.boolean(),
    cursor: v.union(v.string(), v.null()),
    isDone: v.boolean(),
  }),
);

/** The hosted endpoint a client replicates through: identity, live query results, and merge history. */
export class Pull {
  readonly query: RegisteredQuery<
    "public",
    { request: Infer<typeof pullRequestValidator> },
    Infer<typeof pullReturnsValidator>
  >;

  constructor(private readonly installation: Embedded) {
    this.query = queryGeneric({
      args: { request: pullRequestValidator },
      returns: pullReturnsValidator,
      handler: async (ctx, { request }) => await this.read(ctx, request),
    });
  }

  private async read(
    ctx: GenericQueryCtx<GenericDataModel>,
    args: Infer<typeof pullRequestValidator>,
  ): Promise<Infer<typeof pullReturnsValidator>> {
    const { component, manifest } = this.installation;
    if (args.kind === "identity") {
      const contractId = selectWireContractId(args.contractIds);
      if (contractId === undefined) {
        throw new ConvexError({
          code: EMBEDDED_PROTOCOL_MISMATCH,
          expected: [CURRENT_WIRE_CONTRACT_ID],
          message: "Embedded identity request has no supported wire contract.",
          received: args.contractIds,
        });
      }
      const identity = await ctx.auth.getUserIdentity();
      return {
        identity,
        ...(identity ? { identityKey: await hashValue(identity.tokenIdentifier) } : {}),
        contractId,
      };
    }
    const runtime = currentRuntime(args.runtime);
    assertReplicated(manifest, args.functionName, "query");
    if (args.kind === "cursor") {
      const queryArgs = paginationArgs(args.args, args.path, args.cursor);
      const { result, rows } = await invokeQueryCapture(
        ctx,
        component,
        args.functionName,
        queryArgs,
      );
      const { row, continueCursor, isDone } = paginationResult(result);
      if (row !== undefined && !rows.some((member) => member.rowId === row._id)) {
        throw new Error("Embedded cursor result is outside captured query membership.");
      }
      return {
        found: row !== undefined && cursorBoundaryMatches(row, args.boundary),
        cursor: continueCursor,
        isDone,
      };
    }
    const { result, rows } = await invokeQueryCapture(ctx, component, args.functionName, args.args);
    if (args.kind === "checkpoint" || args.kind === "causal") {
      if (!replicatedMergeRow(rows, args)) return { kind: "stale" as const };
      const { table, rowId, field, epoch, cursor } = args;
      const read = { table, rowId, field, epoch, cursor };
      return args.kind === "checkpoint"
        ? await ctx.runQuery(component.protocol.checkpointRead, {
            ...read,
            checkpointId: args.checkpointId,
          })
        : await ctx.runQuery(component.protocol.causalRead, read);
    }
    return await completeQueryRows(ctx, component, runtime, rows, result);
  }
}

function cursorBoundaryMatches(
  row: unknown,
  boundary: {
    rowId: string;
    values: Array<{ field: string; value: unknown } | { field: string; missing: true }>;
  },
): boolean {
  if (fieldValue(row, "_id") !== boundary.rowId) return false;
  return boundary.values.every((expected) => {
    const actual = fieldValue(row, expected.field);
    return "missing" in expected
      ? actual === undefined
      : canonicalJson(actual) === canonicalJson(expected.value);
  });
}

function paginationArgs(args: unknown, path: string, cursor: string | null) {
  const value = structuredClone(args);
  const segments = jsonPointerSegments(path);
  if (segments.at(-1) !== "cursor") {
    throw new Error("Embedded cursor resolution path must address pagination cursor.");
  }
  let parent: unknown = value;
  for (const segment of segments.slice(0, -1)) {
    if (parent === null || typeof parent !== "object") {
      throw new Error("Embedded cursor resolution path is missing.");
    }
    parent = Array.isArray(parent) ? parent[Number(segment)] : record(parent)?.[segment];
  }
  const pagination = record(parent);
  if (pagination === undefined) {
    throw new Error("Embedded cursor resolution target is not pagination options.");
  }
  if (typeof pagination.numItems !== "number") {
    throw new Error("Embedded cursor resolution requires standard pagination options.");
  }
  pagination.cursor = cursor;
  pagination.numItems = 1;
  return value;
}

/** The one-row page a cursor probe returned: the row itself, or none when the page is empty. */
function paginationResult(result: unknown): {
  row: Record<string, unknown> | undefined;
  continueCursor: string;
  isDone: boolean;
} {
  const value = record(result);
  if (value === undefined) {
    throw new Error("Embedded cursor target must return a pagination result.");
  }
  const { page, continueCursor, isDone } = value;
  const row = Array.isArray(page) && page.length === 1 ? record(page[0]) : undefined;
  if (
    !Array.isArray(page) ||
    page.length > 1 ||
    (page.length === 1 && typeof row?._id !== "string") ||
    typeof continueCursor !== "string" ||
    typeof isDone !== "boolean"
  ) {
    throw new Error("Embedded cursor target changed the standard pagination result.");
  }
  return { row, continueCursor, isDone };
}

function jsonPointerSegments(pointer: string): string[] {
  if (!pointer.startsWith("/")) throw new Error("Invalid Embedded JSON pointer.");
  return pointer
    .split("/")
    .slice(1)
    .map((part) => part.replaceAll("~1", "/").replaceAll("~0", "~"));
}
