import { ConvexError, v, type Infer } from "convex/values";
import {
  queryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";

import { ReplicaId } from "../component/replicas";
import { capabilityValidator } from "../component/sequenced/capabilities";
import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  currentRuntime,
  selectWireContractId,
} from "../contract/wire";
import { runtimeRequestValidator } from "./batch";
import { Identities } from "./identities";
import type { Installation } from "./installation";
import {
  Page,
  openValidator,
  readValidator,
  epochValidator,
  rerunValidator,
  watchRequestValidator,
  watchedValidator,
} from "./page";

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
  // A field's feed (protocol §3.4): the canonical entries past `after`, one answer page, under
  // the capability of a seq a page disclosed, or a feed answer since.
  v.object({
    kind: v.literal("feed"),
    runtime: runtimeRequestValidator,
    field: v.string(),
    after: v.number(),
    limit: v.number(),
    seq: v.number(),
    cap: v.optional(v.string()),
  }),
  // One answer page of a snapshot a device opened through `embedded:push`.
  v.object({
    kind: v.literal("snapshot"),
    runtime: runtimeRequestValidator,
    hold: v.string(),
    /** Where the last answer page left off; empty for the first. */
    after: v.bytes(),
    cap: v.optional(v.string()),
  }),
  watchRequestValidator,
  openValidator,
  rerunValidator,
);

const pullReturnsValidator = v.union(
  v.object({
    identity: v.any(),
    identityKey: v.string().optional(),
    contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
    deployment: v.object({
      name: v.string(),
      region: v.union(v.string(), v.null()),
      class: v.string(),
    }),
  }),
  v.object({ pageIds: v.array(v.string()) }),
  epochValidator,
  v.object({
    entries: v.array(v.bytes()),
    heads: v.array(v.object({ seq: v.number(), own: v.bytes() })),
    seq: v.number(),
    capability: capabilityValidator,
    kept: v.number(),
  }),
  v.object({ pages: v.array(v.bytes()), next: v.bytes(), done: v.boolean() }),
  watchedValidator,
  readValidator,
);

/**
 * The hosted endpoint a client replicates through: identity, the replica's inbox of dirty pages,
 * its watch of each page it keeps current, each collaborative field's feed, and the pages of a
 * snapshot it opened.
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
    const { component } = this.installation;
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
      // A device answers `ctx.meta.getDeploymentMetadata()` with what its deployment answers here.
      const { name, region, class: deploymentClass } = await ctx.meta.getDeploymentMetadata();
      return {
        identity,
        ...(identity ? { identityKey: Identities.key(identity.tokenIdentifier) } : {}),
        contractId,
        deployment: { name, region, class: deploymentClass },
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
      if (epoch !== args.epoch) return { kind: "epoch" as const, epoch };
      const identity = await Identities.of(ctx);
      const pageIds = await ctx.runQuery(component.rows.inbox, {
        ...(identity === undefined ? {} : { identity }),
        replicaId: args.replicaId,
        epoch: args.epoch,
      });
      return { pageIds };
    }
    const identity = await Identities.of(ctx);
    if (args.kind === "feed")
      return await ctx.runQuery(component.sequencer.feed, {
        field: args.field,
        after: args.after,
        limit: args.limit,
        seq: args.seq,
        ...(args.cap === undefined ? {} : { cap: args.cap }),
        ...(identity === undefined ? {} : { identity }),
      });
    return await ctx.runQuery(component.sequencer.read, {
      hold: args.hold,
      after: args.after,
      ...(args.cap === undefined ? {} : { cap: args.cap }),
      ...(identity === undefined ? {} : { identity }),
    });
  }
}
