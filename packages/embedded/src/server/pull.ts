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
import { hashValue } from "../lib/hash";
import type { Installation } from "./installation";
import { assertReplicated, invokeQueryCapture, replicatedMergeRow } from "./query";
import {
  Page,
  openValidator,
  readValidator,
  rebaseValidator,
  rerunValidator,
  watchRequestValidator,
  watchedValidator,
} from "./page";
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
  watchRequestValidator,
  openValidator,
  rerunValidator,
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
  watchedValidator,
  readValidator,
);

/**
 * The hosted endpoint a client replicates through: identity, merge history, the replica's inbox
 * of dirty pages, and its watch of each page it keeps current.
 */
export class Pull {
  readonly query: RegisteredQuery<
    "public",
    { request: Infer<typeof pullRequestValidator> },
    Infer<typeof pullReturnsValidator>
  >;

  readonly #page: Page;

  constructor(private readonly installation: Installation) {
    this.#page = new Page(installation);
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
    if (args.kind === "watch") return await this.#page.watch(ctx, args);
    if (args.kind === "open" || args.kind === "rerun") return await this.#page.read(ctx, args);
    currentRuntime(args.runtime);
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
    const { rows } = await invokeQueryCapture(ctx, component, args.functionName, args.args);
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
}
