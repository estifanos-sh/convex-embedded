import type { RegisteredMutation } from "convex/server";
import { type Infer, v } from "convex/values";
import { rootedValidator } from "./roots";

import { hostedError } from "../lib/error";
import { ReplicaName } from "./replicaname";
import { internalQuery, mutation, type MutationCtx } from "./server";
import { Pass } from "./pass";
import { Cross } from "./crossing";
import { handlesValidator } from "./handles";
import type { CrossAsk, CrossReply } from "../server/batch";
import { Stamp } from "./stamp";
import { Keyrings } from "./keyring";
import { Signers } from "./signers";
import type { Era } from "../sequence/room/rank";
import type { Usage } from "../lib/limit";
import { hostedFields, hostedFieldValidator, hostingFieldValidator, owedValidator } from "./chunks";
import { Collect } from "./sequenced/collect";
import { Rows } from "./sequenced/dropped";
import { Meter } from "./meter";
import { Receipts } from "./sequenced/receipts";
import { Replicas } from "./sequenced/replicas";
import { Senders, sendersValidator } from "./senders";
import type {
  Collected,
  Hold,
  Hosted,
  Settled,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type { Calls, Transport } from "../../../../docs/spec/mutations/replay.yaml";

export const experimental_reuseContext = true;

/** {@link Snapshot}; docs/spec/sync/push.yaml, Chained */
export const snapshot = internalQuery({
  get args() {
    return {
      signers: v.array(
        v.object({
          room: v.string(),
          anchor: v.number(),
          log: v.string(),
          account: v.number(),
          device: v.number(),
        }),
      ),
    };
  },
  get returns() {
    return v.object({
      signers: v.array(
        v.union(
          v.null(),
          v.object({
            key: v.bytes(),
            era: v.object({ successions: v.number(), removals: v.number() }),
          }),
        ),
      ),
      at: v.int64(),
    });
  },
  handler: async (ctx, { signers }) => {
    const found = new Signers(ctx);
    const meter = new Meter(ctx);
    const keys: ({ key: ArrayBuffer; era: Era } | null)[] = [];
    // docs/spec/runtime/meta.yaml, Uncharged
    let costliest: Partial<Usage> = {};
    for (const named of signers) {
      const metrics = await meter.metrics();
      if (keys.length > 0 && Meter.short(metrics, costliest) !== undefined) break;
      const signer = await found.find(named);
      keys.push(signer === undefined ? null : { key: signer.key.slice().buffer, era: signer.era });
      costliest = Meter.most(costliest, Meter.usage(metrics), await meter.used());
    }
    return { signers: keys, at: ctx.meta.getSnapshotTs() };
  },
});

const hostedValidator = () =>
  v.union(
    v.object({ kind: v.literal("reset") }),
    v.object({ kind: v.literal("owed"), index: v.number() }),
    /** docs/spec/fields/sealed.yaml, Rooted */
    v.object({ kind: v.literal("refused"), at: v.number() }),
    v.object({
      kind: v.literal("hosted"),
      held: v.array(hostedFieldValidator()),
    }),
  );

/** {@link Hosted}, {@link Calls}, {@link Snapshot}, {@link Settled} */
export const hosted = mutation({
  get args() {
    return {
      /** docs/spec/fields/sealed.yaml, Rooted */
      audiences: v.array(
        v.object({ table: v.string(), row: v.string(), refuse: v.array(rootedValidator()) }),
      ),
      /** {@link Hold} */
      held: v.array(hostingFieldValidator()),
      owed: owedValidator(),
      handles: v.optional(handlesValidator()),
      /** {@link Collected} */
      dropped: v.optional(v.bytes()),
      /** docs/spec/sync/keys.yaml, Withheld; docs/spec/fields/sealed.yaml, Audience */
      senders: sendersValidator(),
      /** docs/spec/sync/keys.yaml, Resealed */
      principal: v.optional(v.string()),
    };
  },
  get returns() {
    return hostedValidator();
  },
  handler: async (
    ctx,
    { audiences, held, owed, handles, dropped, senders, principal },
  ): Promise<Infer<ReturnType<typeof hostedValidator>>> => {
    if (senders !== undefined) await new Senders(ctx).hosted(senders, principal);
    if (dropped !== undefined) await collected(ctx, dropped);
    if (audiences.length === 0 && held.length === 0) return { kind: "hosted", held: [] };
    const keyrings = new Keyrings(ctx);
    for (const [at, { table, row, refuse }] of audiences.entries())
      if (refuse.includes(await keyrings.rooted(table, row))) return { kind: "refused", at };
    if (!(await Stamp.stands(ctx, handles))) {
      const reminting = await Stamp.reminting(ctx.db);
      return reminting === undefined
        ? { kind: "reset" }
        : { kind: "owed", index: reminting.index ?? 0 };
    }
    return { kind: "hosted", held: await hostedFields(ctx, held, owed) };
  },
});

/** {@link Hold}, {@link Calls}, {@link Transport} */
export const push: RegisteredMutation<"public", CrossAsk, Promise<CrossReply>> = mutation({
  get args() {
    return { request: v.any() };
  },
  get returns() {
    return v.any();
  },
  handler: async (ctx, { request }) => {
    if (!("forwarded" in request)) return await new Cross(ctx, request).run();
    // docs/spec/storage/outbox.md, Twice
    const { replicaId, mutationId, next, epoch, outcome } = request.forwarded;
    const { hex: writer } = ReplicaName.held(replicaId).writer;
    const row = await Replicas.row(ctx.db, writer);
    const forward = { writer, forwarded: mutationId, next };
    const told = await Receipts.told(ctx.db, row, forward);
    if (told !== undefined) return { kept: told };
    if (epoch !== undefined && (await new Stamp(ctx.db).moved(epoch)))
      return { kept: "moved" as const };
    await Receipts.keep(ctx.db, row, forward, outcome);
    return { kept: null };
  },
});

/** {@link Collected} */
export const collect = mutation({
  get args() {
    return {
      rows: v.bytes(),
    };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { rows }) => {
    await collected(ctx, rows);
    return null;
  },
});

/** {@link Collected} */
async function collected(ctx: MutationCtx, rows: ArrayBuffer): Promise<void> {
  const dropped = Rows.decode(rows);
  if (dropped === undefined)
    throw hostedError("EMBEDDED_INVALID_ARGUMENT", "collect: rows are not a list of rows");
  await new Collect(ctx).start(new Pass(ctx), dropped);
}
