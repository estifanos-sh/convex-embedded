import { type Infer, v } from "convex/values";

import { hostedError } from "../lib/error";
import { askedValidator, statedValidator } from "../lib/write";
import { keptValidator, outcomeValidator } from "../server/batch";
import { Paged, pagedValidator } from "../server/paged";
import { type Deferral, deferralValidator } from "../server/audiences";
import { attachedValidator, type Ran, ranValidator } from "../server/ran";
import { Admission } from "./admission";
import { hostedFields, hostedFieldValidator, hostedHeads, hostedStore } from "./chunked/hosted";
import { handlesValidator } from "./handles";
import { inquiredValidator, Inquiry } from "./inquiry";
import { Contract } from "./contract";
import { Keyrings } from "./keyring";
import { Pass } from "./pass";
import { Push, pushedValidator, wroteValidator } from "./push";
import { ReplicaName } from "./replicaname";
import { Receipts } from "./sequenced/receipts";
import { Replicas } from "./sequenced/replicas";
import { Senders, sendersValidator } from "./senders";
import { callerValidator } from "./sequenced/answers";
import { Collect } from "./sequenced/collect";
import { Rows } from "./sequenced/dropped";
import { mutation, type MutationCtx, query } from "./server";
import { Stamp } from "./stamp";
import { Uploads } from "./uploads";
import type { Collected, Hold, Hosted } from "../../../../docs/spec/fields/log.yaml";

export const experimental_reuseContext = true;

type Written = {
  readonly audiences: Deferral["root"][];
  readonly held: Ran["held"][];
  readonly handles?: Infer<ReturnType<typeof handlesValidator>> | undefined;
  readonly dropped?: ArrayBuffer | undefined;
  readonly senders?: Ran["senders"] | undefined;
  readonly attached?: Ran["attached"] | undefined;
  readonly principal?: string | undefined;
};

const crossedValidator = () =>
  v.union(
    /** docs/spec/sync/reset.md, Minted */
    v.object({ kind: v.literal("unstamped") }),
    v.object({ kind: v.literal("reset") }),
    v.object({ kind: v.literal("owed"), index: v.number() }),
    /** docs/spec/fields/sealed.yaml, Rooted */
    v.object({ kind: v.literal("refused"), at: v.number() }),
    v.object({ kind: v.literal("crossed"), held: pagedValidator(hostedFieldValidator()) }),
    /** docs/spec/storage/outbox.md, Twice */
    v.object({ kind: v.literal("kept"), kept: keptValidator() }),
    wroteValidator(),
  );

/** {@link Hosted}, {@link Hold} */
export const cross = mutation({
  get args() {
    const ran = ranValidator().fields;
    return {
      /** {@link Hold} */
      push: v.optional(pushedValidator()),
      /** docs/spec/storage/outbox.md, Twice */
      forwarded: v.optional(
        v.object({
          replicaId: v.string(),
          mutationId: v.string(),
          next: v.optional(v.number()),
          epoch: v.optional(v.string()),
          outcome: outcomeValidator(),
        }),
      ),
      /** docs/spec/fields/sealed.yaml, Rooted */
      audiences: v.array(deferralValidator().fields.root),
      /** {@link Hold} */
      held: pagedValidator(ran.held.element),
      handles: v.optional(handlesValidator()),
      /** {@link Collected} */
      dropped: v.optional(v.bytes()),
      /** docs/spec/sync/keys.yaml, Withheld; docs/spec/fields/sealed.yaml, Audience */
      senders: sendersValidator(),
      /** docs/spec/fields/sealed.yaml, Attached */
      attached: v.optional(v.array(attachedValidator())),
      /** docs/spec/sync/keys.yaml, Resealed */
      principal: v.optional(v.string()),
    };
  },
  get returns() {
    return crossedValidator();
  },
  handler: async (
    ctx,
    { forwarded, push, ...written },
  ): Promise<Infer<ReturnType<typeof crossedValidator>>> => {
    if (push !== undefined) return await new Push(ctx, push).run(written);
    if (forwarded === undefined) return await judged(ctx, written);
    const { replicaId, mutationId, next, epoch, outcome } = forwarded;
    const { hex: writer } = ReplicaName.held(replicaId).writer;
    const row = await Replicas.row(ctx.db, writer);
    const key = { writer, forwarded: mutationId, next };
    const told = await Receipts.told(ctx.db, row, key);
    if (told !== undefined)
      return {
        kind: "kept",
        kept: told === "reclaimed" ? { reclaimed: true } : told,
      };
    if (epoch !== undefined && (await new Stamp(ctx.db).moved(epoch)))
      return { kind: "kept", kept: { moved: true } };
    const crossed = await judged(ctx, written);
    if (crossed.kind !== "refused" && crossed.kind !== "unstamped")
      await Receipts.keep(ctx.db, row, key, outcome);
    return crossed;
  },
});

/** docs/spec/mutations/admission.yaml, Partitioned */
export const bound = query({
  get args() {
    return { standing: statedValidator(), caller: callerValidator() };
  },
  get returns() {
    return v.boolean();
  },
  handler: async (ctx, asked) => (await Admission.bound(ctx, asked)) !== undefined,
});

/** docs/spec/mutations/admission.yaml, Asked */
export const ask = mutation({
  get args() {
    return inquiredValidator().fields;
  },
  get returns() {
    return askedValidator();
  },
  handler: async (ctx, inquired) => await new Inquiry(ctx, inquired).run(),
});

/** {@link Hosted}, {@link Rooted} */
async function judged(
  ctx: MutationCtx,
  { audiences, held, handles, dropped, senders, attached = [], principal }: Written,
): Promise<Infer<ReturnType<typeof crossedValidator>>> {
  const judges = audiences.length > 0 || held.length > 0;
  const writes = Paged.decode(held);
  const store = hostedStore(ctx, writes);
  /** docs/spec/principles.yaml, Cost; docs/spec/fields/log.yaml, Collected */
  const [contract] = await Promise.all([
    judges ? Contract.open(ctx.db) : undefined,
    dropped === undefined ? hostedHeads(store, writes) : undefined,
  ]);
  const stood = contract === undefined || Contract.current(contract.row);
  if (!stood && held.length > 0 && handles === undefined) return { kind: "unstamped" };
  await Uploads.judge(ctx.db, attached);
  if (senders !== undefined) await new Senders(ctx).hosted(senders, principal);
  if (dropped !== undefined) await collected(ctx, dropped);
  if (audiences.length === 0 && held.length === 0) return { kind: "crossed", held: [] };
  const keyrings = new Keyrings(ctx);
  for (const [at, { table, row, refuse }] of audiences.entries())
    if (refuse.includes(await keyrings.rooted(table, row))) return { kind: "refused", at };
  if (!stood && !(await Stamp.stands(ctx, handles))) {
    const reminting = await Stamp.reminting(ctx.db);
    return reminting === undefined
      ? { kind: "reset" }
      : { kind: "owed", index: reminting.index ?? 0 };
  }
  return {
    kind: "crossed",
    held: Paged.encode(await hostedFields(store, writes)),
  };
}

/** {@link Collected} */
async function collected(ctx: MutationCtx, rows: ArrayBuffer): Promise<void> {
  const dropped = Rows.decode(rows);
  if (dropped === undefined)
    throw hostedError("EMBEDDED_INVALID_ARGUMENT", "cross: dropped rows are not a list of rows");
  await new Collect(ctx).start(new Pass(ctx), dropped);
}
