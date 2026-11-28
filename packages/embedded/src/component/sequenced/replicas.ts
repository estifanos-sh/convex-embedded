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
  HeldAnswer,
  Receipt,
  Refused,
  Settled,
} from "./answers";
import { Ancestry } from "./ancestry";
import { Bytes } from "./bytes";
import { Claim, type Envelope } from "./claim";
import type { Admissions } from "./admissions";
import { type Admit, Outcome, type Position } from "../outcome";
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
import type { Front } from "../../../../../docs/spec/fields/conflicts.yaml";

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
const RETIRED = 2;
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
    const receipts = new Map(
      (
        await Promise.all(
          asked.records
            .filter(({ counter }) => counter <= readyThrough)
            .map(({ counter }) =>
              db
                .query("receipts")
                .withIndex("by_writer_and_counter", (q) =>
                  q.eq("writer", writer.hex).eq("counter", counter),
                )
                .first(),
            ),
        )
      ).flatMap((receipt) => (receipt === null ? [] : [[receipt.counter, receipt] as const])),
    );
    return {
      bound: true,
      answers: asked.records.map(({ counter, seed }): Answered => {
        const receipt = receipts.get(counter);
        return Replicas.#told(
          {
            bound: true,
            after: false,
            position: Replicas.#position(
              counter,
              readyThrough,
              receipt,
              (held) =>
                Bytes.hex(Bytes.of(held.seed)) === Bytes.hex(new TextEncoder().encode(seed)),
              false,
            ),
            behind: false,
            stale: false,
          },
          readyThrough,
          receipt,
        );
      }),
      admission,
    };
  }

  /** {@link Held}: the fields of `row` a settle reads and writes. */
  static #held(this: void, row: Doc<"admissions">): NonNullable<Admission> {
    const { _id, writer, identity, root, readyThrough, chain, clock, acked, low } = row;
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
    };
  }

  /** {@link Bound} */
  static unbound(this: void): Answered {
    return Replicas.#told(Outcome.UNBOUND, -1, undefined);
  }

  /** {@link Counter}, {@link Resend}, {@link Asked}: where `counter` stands against
   * `readyThrough`, its receipt holding its claim when `same` says so; an asked record, which is
   * not pushed, is past every counter its replica admitted. */
  static #position(
    this: void,
    counter: number,
    readyThrough: number,
    receipt: Receipt | null | undefined,
    same: (receipt: Receipt) => boolean,
    pushed: boolean,
  ): Position {
    if (counter > readyThrough)
      return pushed && counter === readyThrough + 1 ? { kind: "next" } : { kind: "past" };
    if (receipt === null || receipt === undefined) return { kind: "retired" };
    return same(receipt) ? { kind: "receipted", receipt: receipt.outcome } : { kind: "other" };
  }

  /** The answer {@link Outcome} gives a record admitted on `admit`, a receipted one's from its
   * receipt; none when it runs. */
  static #answered(
    this: void,
    admit: Admit,
    readyThrough: number,
    receipt: Receipt | null | undefined,
    clock = 0,
  ): Answered | undefined {
    const outcome = Outcome.admit(admit);
    if (outcome === undefined) return undefined;
    if (admit.position.kind === "receipted" && receipt !== null && receipt !== undefined)
      return Replicas.#receipted(receipt, readyThrough);
    return outcome === "clock" ? { outcome, readyThrough, clock } : { outcome, readyThrough };
  }

  /** {@link Asked}, {@link Bound}: an answer for a record that does not run. */
  static #told(
    this: void,
    admit: Admit,
    readyThrough: number,
    receipt: Receipt | undefined,
  ): Answered {
    const outcome = Outcome.told(admit);
    return admit.position.kind === "receipted" && receipt !== undefined
      ? Replicas.#receipted(receipt, readyThrough)
      : { outcome, readyThrough };
  }

  /** {@link Retired} */
  static async retire(
    this: void,
    db: MutationCtx["db"],
    writer: string,
    acked: number,
  ): Promise<void> {
    for (const done of await db
      .query("receipts")
      .withIndex("by_writer_and_counter", (q) => q.eq("writer", writer).lte("counter", acked))
      .take(RETIRED))
      await db.delete(done._id);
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

  /** Keeps each record's held verdicts on the receipt its settle wrote in this transaction, so a
   * resend is answered them ({@link Resend}). */
  static async hold(
    this: void,
    db: MutationCtx["db"],
    writer: string,
    verdicts: readonly { counter: number; held: readonly HeldAnswer[] }[],
  ): Promise<void> {
    for (const { counter, held } of verdicts) {
      const receipt = await db
        .query("receipts")
        .withIndex("by_writer_and_counter", (q) => q.eq("writer", writer).eq("counter", counter))
        .unique();
      if (receipt === null)
        throw new ConvexError({
          code: "EMBEDDED_INVARIANT",
          message: "a held record's verdict names no receipt",
        });
      await db.patch("receipts", receipt._id, { held: [...held] });
    }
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
    row: Admission,
  ): Promise<Replicas> {
    const { db } = ctx;
    const { envelope } = claimed;
    const writer = new Writer(Bytes.of(claimed.writer));
    if (Writer.replica(envelope.replicaId).hex !== writer.hex)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: "a push's writer is not the one its replica id derives",
      });
    if (row !== null && row.writer !== writer.hex)
      throw new ConvexError({
        code: "EMBEDDED_INVARIANT",
        message: "a settle is handed another writer's admission row",
      });
    const counter = envelope.mutationId;
    const receipt =
      row === null || counter > row.readyThrough
        ? null
        : await db
            .query("receipts")
            .withIndex("by_writer_and_counter", (q) =>
              q.eq("writer", row.writer).eq("counter", counter),
            )
            .unique();
    return new Replicas(db, ctx.scheduler, row, writer, claimed, receipt, owner);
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
    const readyThrough = this.row?.readyThrough ?? -1;
    const { envelope, clock, rows, stamp } = this.claimed;
    const held = this.row?.clock ?? 0;
    return Replicas.#answered(
      {
        bound: true,
        after: false,
        position: Replicas.#position(
          envelope.mutationId,
          readyThrough,
          this.receipt,
          (receipt) => receipt.claim === Claim.of(envelope, rows),
          true,
        ),
        behind: clock < held,
        stale: stamp !== undefined && stamp <= (this.row?.low ?? 0),
      },
      readyThrough,
      this.receipt,
      held,
    );
  }

  static #receipted(this: void, receipt: Receipt, readyThrough: number): Answered {
    return {
      outcome: receipt.outcome,
      readyThrough,
      ...Replicas.#effects(receipt.effects),
      ...(receipt.error === undefined ? {} : { error: receipt.error }),
      ...(receipt.fields === undefined ? {} : { fields: receipt.fields }),
      ...(receipt.held === undefined ? {} : { held: receipt.held }),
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
    verdicts: readonly HeldAnswer[] = [],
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
      ...(fields.length === 0 ? {} : { fields: [...fields] }),
      ...(verdicts.length === 0 ? {} : { held: [...verdicts] }),
    };
    const hex = this.writer.hex;
    const kept = error?.data === undefined ? receipt : Replicas.#bounded(hex, receipt);
    const retires = acked > (this.row?.acked ?? -1);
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
    if (retires) await this.scheduler.runAfter(0, RETIRE, { writer: hex, acked });
    await this.db.insert("receipts", { writer: hex, ...kept });
    return Replicas.#receipted(kept, counter);
  }

  /**
   * `receipt`, or, when the data its rejection carries would take it past Convex's document
   * bounds, a `limitExceeded` refusal with Convex's text and no data ({@link Oversized}), so
   * its insert never fails the push untyped. The receipt is measured as Convex stores it, with the
   * longest `_id` a row takes, so the settle reads no other receipt to learn its table's.
   */
  static #bounded(this: void, hex: string, receipt: Receipt): Receipt {
    const { bytes, nesting } = Value.measure({ writer: hex, ...receipt });
    const crossed =
      Value.nested(nesting) ?? DocumentSize.refusal(bytes + DocumentSize.id(LIMITS.longestId));
    if (crossed === undefined) return receipt;
    const { error: _, ...rest } = receipt;
    return {
      ...rest,
      outcome: Outcome.ran({ kind: "threw", fits: false }),
      error: { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", reason: crossed },
    };
  }
}
