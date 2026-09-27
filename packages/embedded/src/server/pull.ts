import { ConvexError, v, type Infer } from "convex/values";
import {
  queryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";

import { ReplicaId } from "../component/ledger";
import { mergeCheckpointManifestValidator } from "../component/model";
import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  currentRuntime,
  selectWireContractId,
} from "../contract/wire";
import { canonicalJson, hashValue } from "../lib/hash";
import { Pointer } from "../lib/pointer";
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
import { rebaseValidator } from "./page";
import { identityAttribute, runtimeRequestValidator } from "./replay";

const pullRequestValidator = v.union(
  v.object({
    kind: v.literal("identity"),
    contractIds: v.array(v.string()),
  }),
  v.object({
    kind: v.literal("inbox"),
    replicaId: v.string(),
    epoch: v.number(),
    runtime: runtimeRequestValidator,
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
    identityKey: v.string().optional(),
    contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
  }),
  liveResultValidator,
  v.object({ pageIds: v.array(v.string()) }),
  rebaseValidator,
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

/**
 * The hosted endpoint a client replicates through: identity, live query results, merge history,
 * and the replica's inbox of dirty pages.
 */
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
    if (args.kind === "inbox") {
      if (ReplicaId.decode(args.replicaId) === undefined) {
        throw new ConvexError({
          code: "EMBEDDED_INVALID_REPLICA_ID",
          message: "Replica ID must be a nonzero lowercase 32-hex value.",
        });
      }
      const epoch = await ctx.runQuery(component.rows.epoch, {});
      if (epoch !== args.epoch) return { code: "EMBEDDED_REBASE" as const, epoch };
      const identity = await identityAttribute(ctx);
      const pageIds = await ctx.runQuery(component.rows.inbox, {
        ...(identity === null ? {} : { identity }),
        replicaId: args.replicaId,
        epoch: args.epoch,
      });
      return { pageIds };
    }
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

/** The query's arguments with the pagination options at `path` asking for one row past `cursor`. */
function paginationArgs(args: unknown, path: string, cursor: string | null): unknown {
  if (!path.startsWith("/") || !path.endsWith("/cursor")) {
    throw new Error("Embedded cursor resolution path must address pagination cursor.");
  }
  const value = structuredClone(args);
  const pagination = record(Pointer.read(value, path.slice(0, -"/cursor".length)));
  if (typeof pagination?.numItems !== "number") {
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
