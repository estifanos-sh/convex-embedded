import { ConvexError, v, type Infer } from "convex/values";
import {
  queryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";

import { cursorValidator, feedValidator } from "../component/sequenced/answers";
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
  rerunValidator,
  rowsAnsweredValidator,
  rowsRequestValidator,
} from "./page";
import type { Feed } from "../../../../docs/spec/fields/log.yaml";
import type { Diverged } from "../../../../docs/spec/sync/drift.yaml";
import type { Split } from "../../../../docs/spec/queries/pagination.yaml";
import type { Echo, Watch } from "../../../../docs/spec/sync/pages.yaml";
import type {
  Epoch,
  Refused,
  Identity as ResetIdentity,
} from "../../../../docs/spec/sync/reset.md";

/** {@link Feed}, {@link Watch}, {@link Split}, {@link Diverged}, {@link Echo} */
const pullRequestValidator = v.union(
  v.object({
    kind: v.literal("identity"),
    contractIds: v.array(v.string()),
    answered: v.optional(v.object({ writer: v.bytes(), through: v.number() })),
  }),
  v.object({
    kind: v.literal("feed"),
    runtime: runtimeRequestValidator,
    fields: v.array(
      v.object({
        field: v.string(),
        cursor: v.union(cursorValidator, v.null()),
        cap: v.optional(v.string()),
        upTo: v.optional(v.int64()),
        own: v.optional(v.string()),
      }),
    ),
  }),
  v.object({
    kind: v.literal("resolve"),
    runtime: runtimeRequestValidator,
    rows: v.array(v.object({ table: v.string(), lineage: v.string() })),
  }),
  rowsRequestValidator,
  openValidator,
  rerunValidator,
);

/**
 * What `embedded:pull` answers; an identity read answers `resetting` ({@link ResetIdentity}) and
 * the state's epoch ({@link Epoch}).
 */
const pullReturnsValidator = v.union(
  v.object({
    identity: v.any(),
    identityKey: v.string().optional(),
    contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
    /**
     * The component's state is another contract's, or being reset to this one, or holds no secret
     * yet, `stalled` once the reset's slice ended without scheduling the next.
     */
    resetting: v.optional(v.union(v.literal(true), v.literal("stalled"))),
    /**
     * The component state's epoch, `first` while no reset began one; `null` before its first stamp
     * and while a reset runs.
     */
    epoch: v.union(v.object({ id: v.string(), first: v.boolean() }), v.null()),
    diverged: v.optional(v.literal(true)),
    deployment: v.object({
      name: v.string(),
      region: v.union(v.string(), v.null()),
      class: v.string(),
    }),
  }),
  v.object({ tails: v.array(feedValidator) }),
  v.object({ named: v.array(v.union(v.string(), v.null())) }),
  rowsAnsweredValidator,
  readValidator,
);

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

  /** {@link Refused} */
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
      const standing = await ctx.runQuery(component.contracts.read, {});
      // Named only once no reset runs: a reset's begin would otherwise move the answer a device
      // waits on and send it to begin the reset again.
      const epoch =
        standing === "current" ? await ctx.runQuery(component.contracts.epoch, {}) : null;
      const diverged =
        standing === "current" &&
        args.answered !== undefined &&
        (await ctx.runQuery(component.receipts.through, { writer: args.answered.writer })) <
          args.answered.through;
      return {
        identity,
        ...(identity ? { identityKey: Identities.key(identity.tokenIdentifier) } : {}),
        contractId,
        ...(standing === "current" ? {} : { resetting: standing === "stalled" ? "stalled" : true }),
        epoch,
        ...(diverged ? { diverged } : {}),
        deployment: { name, region, class: deploymentClass },
      };
    }
    if (args.kind === "rows") return await this.#page.rows(ctx, args);
    if (args.kind === "open" || args.kind === "rerun") return await this.#page.read(ctx, args);
    currentRuntime(args.runtime);
    if (args.kind === "resolve")
      return { named: await ctx.runQuery(component.fields.named, { rows: args.rows }) };
    const identity = await Identities.of(ctx);
    const tails = await ctx.runQuery(component.fields.feed, {
      fields: args.fields,
      ...(identity === undefined ? {} : { identity }),
    });
    return { tails };
  }
}
