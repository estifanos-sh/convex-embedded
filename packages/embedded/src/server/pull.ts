import { ConvexError, v, type Infer } from "convex/values";
import {
  queryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";

import { ReplicaId } from "../component/ledger";
import {
  effectWireValidator,
  imageCursorValidator,
  mergeCheckpointManifestValidator,
} from "../component/model";
import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  currentRuntime,
  selectWireContractId,
} from "../contract/wire";
import { hashValue } from "../lib/hash";
import { hostedError } from "../lib/error";
import { WIRE_HISTORY_FIELDS } from "../contract/generated";
import type { Installation } from "./installation";
import { Numbers } from "./numbers";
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
import { memberKey } from "./capture";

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
    /** The page holding the row, which the read is authorized by. */
    replicaId: v.string(),
    epoch: v.number(),
    pageId: v.string(),
    runtime: runtimeRequestValidator,
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    checkpointId: v.string(),
    cursor: imageCursorValidator,
  }),
  v.object({
    kind: v.literal("causal"),
    /** The page holding the rows, which the read is authorized by. */
    replicaId: v.string(),
    epoch: v.number(),
    pageId: v.string(),
    runtime: runtimeRequestValidator,
    /** Up to `WIRE_HISTORY_FIELDS` fields of the page's rows, each read past its cursor. */
    reads: v.array(
      v.object({
        table: v.string(),
        rowId: v.string(),
        field: v.string(),
        cursor: v.union(v.int64(), v.null()),
      }),
    ),
  }),
  watchRequestValidator,
  openValidator,
  rerunValidator,
);

const effectsValidator = v.array(effectWireValidator);
const stale = v.object({
  kind: v.literal("stale"),
  checkpoint: mergeCheckpointManifestValidator.optional(),
});

const pullReturnsValidator = v.union(
  v.object({
    identity: v.any(),
    identityKey: v.string().optional(),
    contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
    /** Each replicated table's deployment table number, which sizes every id it gives a row. */
    tables: v.array(v.object({ table: v.string(), number: v.number() })),
  }),
  v.object({ pageIds: v.array(v.string()) }),
  rebaseValidator,
  v.object({
    checkpoint: mergeCheckpointManifestValidator,
    chunks: v.array(v.object({ ordinal: v.number(), bytes: v.bytes(), hash: v.bytes() })),
    effects: effectsValidator,
    continueCursor: imageCursorValidator,
    isDone: v.boolean(),
  }),
  // A causal read answers each field it named, in order: a page of its log, or that the log is
  // gone where it reads; either offers the field's state image when it has one.
  v.object({
    answers: v.array(
      v.union(
        v.object({
          effects: effectsValidator,
          continueCursor: v.union(v.int64(), v.null()),
          isDone: v.boolean(),
          checkpoint: mergeCheckpointManifestValidator.optional(),
        }),
        stale,
      ),
    ),
  }),
  stale,
  watchedValidator,
  readValidator,
);

/** The effects one causal read returns across every field it names. */
const HISTORY_EFFECTS = 512;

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
      // The whole current set: a device replaces what it kept with it.
      const tables = (
        await Promise.all(
          this.installation.tableNames.map(async (table) => {
            const number = await Numbers.of(ctx.db, table);
            return number === undefined ? [] : [{ table, number }];
          }),
        )
      ).flat();
      return {
        identity,
        ...(identity ? { identityKey: await hashValue(identity.tokenIdentifier) } : {}),
        contractId,
        tables,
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
    if (args.kind === "checkpoint") {
      const { table, rowId, field, cursor } = args;
      const held = await this.#page.holds(ctx, args);
      if (held.get(memberKey(table, rowId))?.includes(field) !== true)
        return { kind: "stale" as const };
      return await ctx.runQuery(component.protocol.checkpointRead, {
        table,
        rowId,
        field,
        cursor,
        checkpointId: args.checkpointId,
      });
    }
    if (args.reads.length === 0 || args.reads.length > WIRE_HISTORY_FIELDS)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `A causal read names 1-${WIRE_HISTORY_FIELDS} fields.`,
      );
    const held = await this.#page.holds(ctx, args);
    // The fields share one read's budget of effects.
    const limit = Math.max(1, Math.floor(HISTORY_EFFECTS / args.reads.length));
    const answers = [];
    for (const read of args.reads) {
      answers.push(
        held.get(memberKey(read.table, read.rowId))?.includes(read.field) === true
          ? await ctx.runQuery(component.protocol.causalRead, { ...read, limit })
          : { kind: "stale" as const },
      );
    }
    return { answers };
  }
}
