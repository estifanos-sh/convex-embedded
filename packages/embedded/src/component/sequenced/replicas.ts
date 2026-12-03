import { ConvexError } from "convex/values";

import { Value } from "../../client/value";
import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { Writer } from "../../sequence/id";
import { Stamp } from "../stamp";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import type {
  Admission,
  Answered,
  AnsweredEffects,
  Committed,
  Effects,
  HeldVerdicts,
  Receipt,
  Refused,
  Settled,
} from "./answers";
import { Ancestry } from "./ancestry";
import { Bytes } from "./bytes";
import { Claim, type Envelope } from "./claim";
import { Receipts } from "./receipts";
import type { Admissions } from "./admissions";
import { type Admit, type Admitted as Decided, Outcome } from "../outcome";
import { hostedError } from "../../lib/error";
import type { internal } from "../_generated/api";
import { Reference } from "../../lib/reference";
import type {
  Asked,
  Clock,
  Counter,
  Resend,
  Retired,
} from "../../../../../docs/spec/mutations/admission.yaml";
import type { Oversized } from "../../../../../docs/spec/mutations/settlement.yaml";
import type {
  Admission as AdmissionLaw,
  Bound,
  Writer as WriterLaw,
} from "../../../../../docs/spec/mutations/admission.yaml";
import type { Admitted, Held } from "../../../../../docs/spec/mutations/replay.yaml";
import type { Pushed as PushedLaw } from "../../../../../docs/spec/sync/reset.md";
import type { Moved, Signed } from "../../../../../docs/spec/sync/peers.yaml";
import type { Answered as AnsweredPush } from "../../../../../docs/spec/sync/push.yaml";
import type { Sealed, Taken } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Front } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Diverged } from "../../../../../docs/spec/sync/drift.yaml";

export interface Claimed {
  readonly writer: ArrayBuffer;
  readonly root: string;
  readonly acked: number;
  readonly identity?: string | undefined;
  readonly epoch: string | null;
  readonly envelope: Envelope;
  readonly clock: number;
  readonly minted: number;
  /** {@link Signed} */
  readonly chain?: ArrayBuffer | undefined;
  /** {@link Front}: the least stamp the record's frames went with, and the low its push stated. */
  readonly stamp?: number | undefined;
  readonly low?: number | undefined;
  /** {@link Moved}: the retired writer's counter this writer's push 0 took over. */
  readonly from?: number | undefined;
  readonly rows: readonly ArrayBuffer[];
}

/** {@link Retired} */
const RETIRE = Reference.encode<typeof internal.steps.retire>("steps:retire");

/** {@link AdmissionLaw}, {@link WriterLaw} */
export class Replicas {
  private constructor(
    private readonly db: MutationCtx["db"],
    private readonly scheduler: MutationCtx["scheduler"],
    private readonly row: Admission,
    private readonly writer: Writer,
    private readonly claimed: Claimed,
    /** The record's receipt, when it is a resend of a counter its device has not acknowledged. */
    private readonly receipt: Receipt | null,
    private readonly owner: Admissions,
    private readonly unbound = false,
  ) {}

  #settled: NonNullable<Admission> | undefined;

  /** {@link Held}: the admission row as the record leaves it. */
  get admission(): Admission {
    return this.#settled ?? this.row;
  }

  next(claimed: Claimed): Replicas | undefined {
    const settled = this.#settled;
    const held = this.claimed;
    if (
      settled === undefined ||
      claimed.root !== held.root ||
      claimed.identity !== held.identity ||
      claimed.epoch !== held.epoch ||
      claimed.envelope.replicaId !== held.envelope.replicaId ||
      Bytes.hex(Bytes.of(claimed.writer)) !== this.writer.hex ||
      claimed.envelope.mutationId !== settled.readyThrough + 1
    )
      return undefined;
    return new Replicas(this.db, this.scheduler, settled, this.writer, claimed, null, this.owner);
  }

  static async row(this: void, db: QueryCtx["db"], hex: string): Promise<Doc<"admissions"> | null> {
    return await db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", hex))
      .unique();
  }

  /** {@link Diverged}: whether `hex`'s admission stands below `through`, read by the index range
   * below it alone, so a subscription reading it runs again only when a restore moves the admission
   * there, never at a push admitted past it. */
  static async below(
    this: void,
    db: QueryCtx["db"],
    hex: string,
    through: number,
  ): Promise<boolean> {
    const row = await db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", hex).lt("readyThrough", through))
      .first();
    return row !== null;
  }

  static async named(
    this: void,
    db: QueryCtx["db"],
    replicaId: string,
  ): Promise<Doc<"admissions"> | null> {
    return await Replicas.row(db, Writer.replica(replicaId).hex);
  }

  /**
   * Whether `identity` may push as the replica of `row` under `root` ({@link Bound}): a new
   * replica by the identity the root's last writer was filed under, which a settle files beside
   * its admission row and only a reset removes, with it.
   */
  static async binds(
    this: void,
    db: QueryCtx["db"],
    row: Doc<"admissions"> | null,
    root: string,
    identity: string | undefined,
  ): Promise<boolean> {
    if (row !== null) return row.identity === identity && row.root === root;
    const last = await db
      .query("ancestry")
      .withIndex("by_root", (q) => q.eq("root", root))
      .order("desc")
      .first();
    return last === null || last.identity === identity;
  }

  /** {@link AdmissionLaw}, {@link Asked}: a push call's admit, before any of its records runs. */
  static async admit(
    this: void,
    ctx: MutationCtx,
    asked: {
      replicaId: string;
      identity?: string | undefined;
      root: string;
      epoch: string | null;
      records: readonly { counter: number; seed: string }[];
    },
  ): Promise<{ bound: boolean; answers: Answered[]; admission: Admission }> {
    const { db } = ctx;
    const writer = Writer.replica(asked.replicaId);
    const [, row] = await Promise.all([
      Replicas.#stamped(ctx, asked.epoch),
      Replicas.row(db, writer.hex),
    ]);
    const admission = row === null ? null : Replicas.#held(row);
    if (!(await Replicas.binds(db, row, asked.root, asked.identity)))
      return { bound: false, answers: asked.records.map(() => Replicas.unbound()), admission };
    let previous = -1;
    for (const { counter } of asked.records) {
      if (counter <= previous)
        throw new ConvexError({
          code: "EMBEDDED_INVALID_ARGUMENT",
          message: "A push asks its records' answers in increasing counter order, each once.",
        });
      previous = counter;
    }
    const readyThrough = row?.readyThrough ?? -1;
    const receipts = new Receipts(db, writer.hex);
    const found: (Receipt | null)[] = [];
    for (const { counter } of asked.records)
      found.push(counter <= readyThrough ? await receipts.find(counter, row?.acked) : null);
    return {
      bound: true,
      answers: asked.records.map(({ counter, seed }, at): Answered => {
        const receipt = found[at];
        const admit = Replicas.#admit(
          counter,
          readyThrough,
          receipt,
          (held) =>
            Bytes.hex(Bytes.of(held.seed)) === Bytes.hex(new TextEncoder().encode(seed))
              ? "receipted"
              : "taken",
          { sealed: row?.sealed === true },
        );
        return Replicas.#answered(Outcome.admit("asked", admit), readyThrough) ?? Replicas.#ran();
      }),
      admission,
    };
  }

  /**
   * {@link Sealed}: a writer's call names the writers its store retired, none of whose records it
   * holds queued, the answers that drained them synced before it went; each one filed under the
   * call's root and identity, or never admitted, admits nothing more and is acknowledged through
   * its last admitted counter, its receipts retired by a job of bounded steps ({@link Retired}).
   * One read of each named writer's row, and one write and one job where it was not sealed.
   */
  static async seal(
    this: void,
    ctx: Pick<MutationCtx, "db" | "scheduler">,
    { identity, root, retired }: { identity?: string; root: string; retired: readonly string[] },
  ): Promise<void> {
    const { db, scheduler } = ctx;
    for (const replicaId of retired) {
      const writer = Writer.replica(replicaId).hex;
      const row = await Replicas.row(db, writer);
      if (row === null) {
        await db.insert("admissions", {
          writer,
          ...(identity === undefined ? {} : { identity }),
          root,
          readyThrough: -1,
          clock: 0,
          sealed: true,
        });
        continue;
      }
      if (row.sealed === true || row.root !== root || row.identity !== identity) continue;
      const after = row.acked ?? -1;
      const acked = Math.max(after, row.readyThrough);
      await db.patch("admissions", row._id, { sealed: true, acked });
      if (acked > after) await scheduler.runAfter(0, RETIRE, { writer, after, acked });
    }
  }

  /** {@link Held}: the fields of `row` a settle reads and writes. */
  static #held(this: void, row: Doc<"admissions">): NonNullable<Admission> {
    const { _id, writer, identity, root, readyThrough, chain, clock, acked, low, sealed } = row;
    return {
      _id,
      writer,
      readyThrough,
      clock,
      ...(identity === undefined ? {} : { identity }),
      ...(root === undefined ? {} : { root }),
      ...(chain === undefined ? {} : { chain }),
      ...(acked === undefined ? {} : { acked }),
      ...(low === undefined ? {} : { low }),
      ...(sealed === undefined ? {} : { sealed }),
    };
  }

  /** {@link Bound} */
  static unbound(this: void): Answered {
    return { outcome: Outcome.told({ kind: "unbound" }), readyThrough: -1 };
  }

  /** {@link Counter}, {@link Resend}, {@link Clock}, {@link Front}, {@link Taken},
   * {@link Sealed}: what admits `counter` against `readyThrough`, `held` saying whether its receipt
   * holds the record's claim, only its seed, or another record's seed; `behind` and `stale` say how
   * a record at the next counter stands against its replica's clock and low; a sealed writer's
   * record past `readyThrough` is answered `reclaimed`, as a second copy's. */
  static #admit(
    this: void,
    counter: number,
    readyThrough: number,
    receipt: Receipt | null | undefined,
    held: (receipt: Receipt) => "receipted" | "other" | "taken",
    { behind = false, stale = false, sealed = false } = {},
  ): Admit<Receipt> {
    if (counter > readyThrough && sealed) return { kind: "stale" };
    if (counter > readyThrough + 1) return { kind: "past" };
    if (counter > readyThrough) return { kind: behind ? "behind" : stale ? "stale" : "next" };
    if (receipt === null || receipt === undefined) return { kind: "retired" };
    const kind = held(receipt);
    return kind === "receipted" ? { kind, receipt } : { kind };
  }

  /** The answer a record's admission gives unrun; none when it runs. */
  static #answered(
    this: void,
    admitted: Decided<Receipt>,
    readyThrough: number,
    clock = 0,
  ): Answered | undefined {
    switch (admitted.kind) {
      case "answer":
        return { outcome: admitted.answer, readyThrough };
      case "receipted":
        return Replicas.#receipted(admitted.receipt, readyThrough);
      case "clocked":
        return { outcome: "clock", readyThrough, clock };
      case "admitted":
        return undefined;
      case "refuse":
        return Replicas.#ran();
    }
  }

  static #ran(this: void): never {
    throw hostedError("EMBEDDED_INVARIANT", "A record its admission answers was admitted to run.");
  }

  /** {@link Admitted} */
  static unadmitted(
    this: void,
    counter: number,
  ): ConvexError<{ code: "EMBEDDED_INVALID_ARGUMENT"; message: string; unadmitted: number }> {
    return new ConvexError({
      code: "EMBEDDED_INVALID_ARGUMENT",
      message: "a record its replica's admission row answers is not run",
      unadmitted: counter,
    });
  }

  /**
   * {@link Admitted}, {@link Held}: a settle of a push call, which its admit preceded in the same
   * transaction ({@link Replicas.admit}), so the stamp and the replica's bind it checked stand,
   * on the admission row the call holds; it reads only a resent record's receipt.
   */
  static async open(
    this: void,
    ctx: MutationCtx,
    claimed: Claimed,
    owner: Admissions,
    held: Admission | undefined,
  ): Promise<Replicas> {
    const { db } = ctx;
    const { envelope } = claimed;
    const writer = new Writer(Bytes.of(claimed.writer));
    if (Writer.replica(envelope.replicaId).hex !== writer.hex)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: "a push's writer is not the one its replica id derives",
      });
    let row = held ?? null;
    let bound = true;
    if (held === undefined) {
      const [, found] = await Promise.all([
        Replicas.#stamped(ctx, claimed.epoch),
        Replicas.row(db, writer.hex),
      ]);
      row = found === null ? null : Replicas.#held(found);
      bound = await Replicas.binds(db, found, claimed.root, claimed.identity);
    }
    if (row !== null && row.writer !== writer.hex)
      throw new ConvexError({
        code: "EMBEDDED_INVARIANT",
        message: "a settle is handed another writer's admission row",
      });
    const counter = envelope.mutationId;
    const receipt =
      !bound || row === null || counter > row.readyThrough
        ? null
        : await owner.receipts(row.writer).find(counter, row.acked);
    return new Replicas(db, ctx.scheduler, row, writer, claimed, receipt, owner, !bound);
  }

  /** The state's epoch and stamp ({@link PushedLaw}). */
  static async #stamped(ctx: MutationCtx, epoch: string | null): Promise<void> {
    const row = await Stamp.row(ctx.db);
    Stamp.pushed(row, epoch);
    await Stamp.admit(ctx, row);
  }

  /** {@link Resend}, {@link Counter}, {@link Clock}, {@link Front}: the answer {@link Outcome}
   * gives the record before it runs, none when it runs. A counter its device acknowledged is never
   * sent again by a device that keeps its word; a record minting below its replica's clock would
   * reuse an id an earlier record minted; one store's stamps rise past every low it stated, so a
   * frame at or below its row's is a second live copy's. */
  answer(): Answered | undefined {
    if (this.unbound) return Replicas.unbound();
    const readyThrough = this.row?.readyThrough ?? -1;
    const { envelope, clock, rows, stamp } = this.claimed;
    const held = this.row?.clock ?? 0;
    const admit = Replicas.#admit(
      envelope.mutationId,
      readyThrough,
      this.receipt,
      (receipt) =>
        receipt.claim === Claim.of(envelope, rows)
          ? "receipted"
          : Bytes.hex(Bytes.of(receipt.seed)) === Bytes.hex(Bytes.of(envelope.randomSeed))
            ? "other"
            : "taken",
      {
        behind: clock < held,
        stale: stamp !== undefined && stamp <= (this.row?.low ?? 0),
        sealed: this.row?.sealed === true,
      },
    );
    return Replicas.#answered(Outcome.admit("pushed", admit), readyThrough, held);
  }

  static #receipted(this: void, receipt: Receipt, readyThrough: number): Answered {
    return {
      outcome: receipt.outcome,
      readyThrough,
      ...Replicas.#effects(receipt.effects),
      ...(receipt.error === undefined ? {} : { error: receipt.error }),
      ...(receipt.fields === undefined ? {} : { fields: receipt.fields }),
      ...(receipt.held === undefined ? {} : { held: receipt.held }),
      ...(receipt.bare === undefined ? {} : { bare: receipt.bare }),
    };
  }

  /** {@link AnsweredPush}: `effects` as an answer carries them, each empty list absent. */
  static #effects(this: void, effects: Effects | undefined): { effects?: AnsweredEffects } {
    if (effects === undefined) return {};
    const answered: AnsweredEffects = {
      ...(effects.inserts.length === 0 ? {} : { inserts: effects.inserts }),
      ...(effects.schedules.length === 0 ? {} : { schedules: effects.schedules }),
      ...(effects.uploads.length === 0 ? {} : { uploads: effects.uploads }),
      ...(effects.revisions.length === 0 ? {} : { revisions: effects.revisions }),
    };
    return Object.keys(answered).length === 0 ? {} : { effects: answered };
  }

  async settle(
    outcome: Settled,
    effects?: Effects,
    error?: Refused,
    fields: readonly Committed[] = [],
    verdicts?: HeldVerdicts,
  ): Promise<Answered> {
    const { envelope, rows, clock, minted, chain, acked, identity, root } = this.claimed;
    const low = Math.max(this.row?.low ?? 0, this.claimed.low ?? 0);
    const counter = envelope.mutationId;
    const receipt: Receipt = {
      counter,
      claim: Claim.of(envelope, rows),
      seed: envelope.randomSeed,
      outcome,
      ...(effects === undefined ? {} : { effects }),
      ...(error === undefined ? {} : { error }),
      ...(fields.length === 0 ? {} : { fields: Receipts.kept(fields) }),
      ...(verdicts === undefined || verdicts.each.length === 0 ? {} : { held: verdicts }),
    };
    const hex = this.writer.hex;
    const kept = error?.data === undefined ? receipt : Replicas.#bounded(hex, receipt);
    const after = this.row?.acked ?? -1;
    const retires = acked > after;
    const held = {
      readyThrough: counter,
      clock: clock + minted,
      chain,
      ...(low > 0 ? { low } : {}),
      ...(retires ? { acked } : {}),
    };
    if (this.row === null) {
      const inserted = {
        writer: hex,
        ...(identity === undefined ? {} : { identity }),
        root,
        readyThrough: held.readyThrough,
        clock: held.clock,
        ...(chain === undefined ? {} : { chain }),
        ...(low > 0 ? { low } : {}),
        ...(retires ? { acked } : {}),
      };
      this.#settled = { _id: await this.db.insert("admissions", inserted), ...inserted };
      await new Ancestry(this.db).file(root, this.writer, identity, this.claimed);
    } else this.#settled = this.owner.owe(this.row, held);
    if (retires) await this.scheduler.runAfter(0, RETIRE, { writer: hex, after, acked });
    await this.owner.receipts(hex).file(kept);
    return {
      ...Replicas.#receipted(kept, counter),
      ...(fields.length === 0 ? {} : { fields: [...fields] }),
    };
  }

  /**
   * `receipt`, or, when the data its rejection carries would take it past Convex's document
   * bounds, a `limitExceeded` refusal with Convex's text and no data ({@link Oversized}), so
   * its insert never fails the push untyped. The receipt is measured as Convex stores it alone in a
   * receipt document, with the longest `_id` a row takes, so the settle reads no other receipt to
   * learn its table's.
   */
  static #bounded(this: void, hex: string, receipt: Receipt): Receipt {
    const { bytes, nesting } = Value.measure(Receipts.alone(hex, receipt));
    const crossed =
      Value.nested(nesting) ?? DocumentSize.refusal(bytes + DocumentSize.id(LIMITS.longestId));
    if (crossed === undefined) return receipt;
    const { error: _, ...rest } = receipt;
    return {
      ...rest,
      outcome: Outcome.ran({ kind: "oversized" }),
      error: { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", reason: crossed },
    };
  }
}
