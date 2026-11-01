import { ConvexError, v, type Infer } from "convex/values";
import {
  queryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";

import { capabilityValidator } from "../component/sequenced/capabilities";
import { Fieldwise } from "../component/sequenced/fieldwise";
import { namedValidator } from "../component/sequenced/lineage";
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
  eraValidator,
  rerunValidator,
  rowsAnsweredValidator,
  rowsRequestValidator,
  spanRequestValidator,
  spannedValidator,
  watchRequestValidator,
  watchedValidator,
} from "./page";
import type { Feed, Snapshot } from "../../../../docs/spec/fields/feeds.yaml";
import type { Split } from "../../../../docs/spec/queries/pagination.yaml";
import type { Watch } from "../../../../docs/spec/sync/pages.yaml";
import type { Epoch, Identity as ResetIdentity } from "../../../../docs/spec/sync/reset.md";

/**
 * What `embedded:pull` reads: the identity, a set of fields' feed ({@link Feed}) or snapshot
 * ({@link Snapshot}), or a page's watch, span, rows, open or re-run ({@link Watch},
 * {@link Split}).
 */
const pullRequestValidator = v.union(
  v.object({
    kind: v.literal("identity"),
    contractIds: v.array(v.string()),
  }),
  // docs/spec/fields/feeds.yaml, Feed
  v.object({
    kind: v.literal("feed"),
    runtime: runtimeRequestValidator,
    fields: v.array(
      v.object({
        field: v.string(),
        after: v.number(),
        mark: v.optional(v.bytes()),
        seq: v.number(),
        cap: v.optional(v.string()),
      }),
    ),
  }),
  // docs/spec/fields/disclosure.yaml, Receipt
  v.object({
    kind: v.literal("placed"),
    runtime: runtimeRequestValidator,
    replicaId: v.string(),
    field: v.string(),
    counter: v.number(),
  }),
  // One answer page of each snapshot a device opened through `embedded:push`.
  v.object({
    kind: v.literal("snapshot"),
    runtime: runtimeRequestValidator,
    reads: v.array(
      v.object({
        hold: v.string(),
        /** Where the last answer page left off; empty for the first. */
        after: v.bytes(),
        cap: v.optional(v.string()),
      }),
    ),
  }),
  watchRequestValidator,
  spanRequestValidator,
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
     * The component's state is another contract's, or being reset to this one, `stalled` once the
     * reset's slice ended without scheduling the next.
     */
    resetting: v.optional(v.union(v.literal(true), v.literal("stalled"))),
    /**
     * The component state's epoch, `first` while no reset began one; `null` before its first stamp
     * and while a reset runs.
     */
    epoch: v.union(v.object({ id: v.string(), first: v.boolean() }), v.null()),
    deployment: v.object({
      name: v.string(),
      region: v.union(v.string(), v.null()),
      class: v.string(),
    }),
  }),
  eraValidator,
  v.object({
    tails: v.array(
      v.union(
        v.null(),
        v.literal("diverged"),
        v.object({
          entries: v.array(v.bytes()),
          heads: v.array(v.object({ seq: v.number(), own: v.bytes() })),
          seq: v.number(),
          mark: v.optional(v.bytes()),
          capability: capabilityValidator,
          kept: v.number(),
          named: v.array(namedValidator),
        }),
        Fieldwise.refusedValidator,
      ),
    ),
  }),
  v.object({
    placed: v.union(
      v.null(),
      v.object({ seq: v.number(), head: v.optional(v.bytes()) }),
      v.literal("swept"),
    ),
  }),
  v.object({
    snapshots: v.array(
      v.union(
        v.object({ pages: v.array(v.bytes()), next: v.bytes(), done: v.boolean() }),
        Fieldwise.refusedValidator,
      ),
    ),
  }),
  watchedValidator,
  spannedValidator,
  rowsAnsweredValidator,
  readValidator,
);

/**
 * The hosted endpoint a client replicates through: identity, the reads that open and re-run the
 * pages a replica holds, its watch of each, its collaborative fields' feeds, and the pages of a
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
      const standing = await ctx.runQuery(component.contracts.read, {});
      // Named only once no reset runs: a reset's begin would otherwise move the answer a device
      // waits on and send it to begin the reset again.
      const epoch =
        standing === "current" ? await ctx.runQuery(component.contracts.epoch, {}) : null;
      return {
        identity,
        ...(identity ? { identityKey: Identities.key(identity.tokenIdentifier) } : {}),
        contractId,
        ...(standing === "current" ? {} : { resetting: standing === "stalled" ? "stalled" : true }),
        epoch,
        deployment: { name, region, class: deploymentClass },
      };
    }
    if (args.kind === "watch") return await this.#page.watch(ctx, args);
    if (args.kind === "span") return await this.#page.span(ctx, args);
    if (args.kind === "rows") return await this.#page.rows(ctx, args);
    if (args.kind === "open" || args.kind === "rerun") return await this.#page.read(ctx, args);
    currentRuntime(args.runtime);
    if (args.kind === "placed") {
      const { replicaId, field, counter } = args;
      const placed = await ctx.runQuery(component.sequencer.placed, { replicaId, field, counter });
      return { placed };
    }
    const identity = await Identities.of(ctx);
    if (args.kind === "feed") {
      const tails = await ctx.runQuery(component.sequencer.feed, {
        fields: args.fields,
        ids: this.installation.idFields,
        ...(identity === undefined ? {} : { identity }),
      });
      return { tails };
    }
    const snapshots = await ctx.runQuery(component.sequencer.read, {
      reads: args.reads,
      ...(identity === undefined ? {} : { identity }),
    });
    return { snapshots };
  }
}
