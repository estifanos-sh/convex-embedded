import { ConvexError, type Infer } from "convex/values";

import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { Value } from "../../client/value";
import { Writer } from "../../sequence/id";
import { decodeRecord, type Record, recordMinted } from "../../sequence/op";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import type {
  Answered,
  Bases,
  Effects,
  Headed,
  Receipt,
  Refused,
  Settled,
  stoodValidator,
} from "./answers";
import type { Released } from "./release";
import { Ancestry } from "./ancestry";
import { Bytes } from "./bytes";
import { Capabilities, type CapabilityRefusal } from "./capabilities";
import { Claim, type Envelope } from "./claim";
import { Secret } from "./secret";
import { Tops } from "./tops";
import { Stamp } from "../stamp";
import type { Oversized } from "../../../../../docs/spec/mutations/settlement.yaml";
import type {
  Admission,
  Based,
  Bound,
  Writer as WriterLaw,
} from "../../../../../docs/spec/mutations/admission.yaml";
import type { Admitted } from "../../../../../docs/spec/mutations/replay.yaml";
import type { Pushed as PushedLaw } from "../../../../../docs/spec/sync/reset.md";
import type { Follow } from "../../../../../docs/spec/fields/disclosure.yaml";

/** One record a push carries: its bytes, and what its claim names of the mutation that ran it. */
export interface Pushed {
  readonly record: ArrayBuffer;
  readonly push: Envelope;
}

/** A pushed record, decoded, with what its claim names. */
export interface Claimed {
  readonly record: Record;
  readonly push: Envelope;
}

/**
 * A replica's admission ({@link Admission}, {@link WriterLaw}): one row holding its cursor, its
 * clock and the counter its device last acknowledged, and a document a receipt its device has not, so settling a
 * record writes its own receipt and never the others in flight. A push names the newest counter
 * whose answer its device holds (`acked`); the receipts through it retire. A record writes any
 * number of fields, and none: a mutation that writes no collaborative field is a record of no
 * field, admitted in the replica's one counter like any other.
 */
export class Replicas {
  /** The release point this push moved the replica's to, when it moved it. */
  #released: number | undefined;

  private constructor(
    private readonly db: MutationCtx["db"],
    private readonly row: Doc<"admissions"> | null,
    private readonly writer: Writer,
    private readonly root: string,
    private readonly identity: string | undefined,
    readonly bound: boolean,
    private readonly claimed: Claimed,
    /** The record's receipt, when it is a resend of a counter its device has not acknowledged. */
    private readonly receipt: Receipt | null,
    private readonly acked: number,
    private readonly handle: (counter: number) => string,
    readonly secret: Uint8Array,
  ) {}

  get record(): Record {
    return this.claimed.record;
  }

  /**
   * `answered` with what its replica follows: for a merged or Head'ed `record`, each field it
   * writes under a capability, past seq 0, or that its push `started`, under the capability of the
   * seq the write stands on for `identity` ({@link Follow}). It reads nothing, so a push still reads
   * nothing a sequencer batch writes.
   */
  static follow(
    this: void,
    capabilities: Capabilities,
    identity: string | undefined,
    record: Record,
    answered: Answered,
    started: readonly string[],
  ): Answered {
    if (answered.outcome !== "merge" && answered.outcome !== "head") return answered;
    const follow = Replicas.followed(record, started).map(({ field, seq }) => ({
      field,
      seq,
      cap: capabilities.cap(identity, field, seq),
    }));
    return follow.length === 0 ? answered : { ...answered, follow };
  }

  /** {@link Follow} */
  static followed(
    this: void,
    record: Record,
    started: readonly string[],
  ): { field: string; seq: number }[] {
    const decoder = new TextDecoder();
    return record.fields.flatMap((write) => {
      const field = decoder.decode(write.field);
      return write.cap !== undefined || write.base > 0 || started.includes(field)
        ? [{ field, seq: write.base }]
        : [];
    });
  }

  get started(): readonly string[] {
    return this.receipt?.started ?? [];
  }

  /** A pushed record, decoded, once its envelope is its writer's replica's. */
  static claim(this: void, writer: ArrayBuffer, pushed: Pushed): Claimed {
    const record = decodeRecord(Bytes.of(pushed.record));
    if (pushed.push.mutationId !== record.counter)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: `a push names mutation ${pushed.push.mutationId} for record ${record.counter}`,
      });
    if (Writer.replica(pushed.push.replicaId).hex !== new Writer(Bytes.of(writer)).hex)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: "a push's writer is not the one its replica id derives",
      });
    return { record, push: pushed.push };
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

  /** Whether `identity` may push as the replica of `row` under `root` ({@link Bound}). */
  static async binds(
    this: void,
    db: QueryCtx["db"],
    row: Doc<"admissions"> | null,
    root: string,
    identity: string | undefined,
    ancestry = new Ancestry(db),
  ): Promise<boolean> {
    if (row !== null) {
      if (row.identity !== identity) return false;
      return (await ancestry.filed(row.writer))?.root === root;
    }
    const last = await db
      .query("ancestry")
      .withIndex("by_root", (q) => q.eq("root", root))
      .order("desc")
      .first();
    const held = last === null ? null : await Replicas.row(db, last.hex);
    return held === null || held.identity === identity;
  }

  /** {@link Bound} */
  static unbound(this: void): Answered {
    return { outcome: "unbound", seq: 0, readyThrough: -1 };
  }

  /** Refuse `limitExceeded` a record that carries, or whose run compiles, `count` commands past the bound. */
  static commands(this: void, count: number): void {
    if (count > LIMITS.recordCommands)
      throw new ConvexError({
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
        message: `a record holds more than ${LIMITS.recordCommands} commands`,
      });
  }

  /** {@link Admitted} */
  static unadmitted(
    this: void,
  ): ConvexError<{ code: "EMBEDDED_INVALID_ARGUMENT"; message: string }> {
    return new ConvexError({
      code: "EMBEDDED_INVALID_ARGUMENT",
      message: "a record its replica's admission row answers is not run",
    });
  }

  /** {@link Based}: the refusal `record` settles with before its run, or nothing. */
  static based(
    this: void,
    capabilities: Capabilities,
    identity: string | undefined,
    record: Record,
    bases: Bases,
  ): Refused | undefined {
    const named = new Map(bases.map(({ ref, base: seq }) => [ref, seq]));
    const decoder = new TextDecoder();
    const written = new Set<string>();
    for (const write of record.fields) {
      const field = decoder.decode(write.field);
      written.add(field);
      if (write.cap === undefined && write.base === 0 && named.get(field) === 0) continue;
      const data = capabilities.based(
        identity,
        field,
        write.base,
        named.get(field),
        Capabilities.shown(write.cap),
      );
      if (data !== undefined) return Replicas.#refused(data);
    }
    for (const { ref, base: seq, cap } of bases) {
      if (written.has(ref)) continue;
      if (cap === undefined && seq === 0) continue;
      const data = capabilities.based(identity, ref, seq, seq, cap);
      if (data !== undefined) return Replicas.#refused(data);
    }
    return undefined;
  }

  static #refused(this: void, data: CapabilityRefusal): Refused {
    return { code: "EMBEDDED_REJECTED", reason: data.message, data };
  }

  /** The receipt of `hex`'s record `counter`, while its device has not acknowledged it. */
  static async receipt(
    this: void,
    db: QueryCtx["db"],
    hex: string,
    counter: number,
  ): Promise<Receipt | null> {
    return await db
      .query("receipts")
      .withIndex("by_writer_and_counter", (q) => q.eq("writer", hex).eq("counter", counter))
      .unique();
  }

  /** The receipt a resend of `record` under `row` answers: none for a counter not settled. */
  static async #resent(
    db: QueryCtx["db"],
    row: Doc<"admissions"> | null,
    record: Record,
  ): Promise<Receipt | null> {
    return row === null || record.counter > row.readyThrough
      ? null
      : await Replicas.receipt(db, row.writer, record.counter);
  }

  /**
   * The admission of one replica's push of a record, read in its settle's transaction beside the
   * push's epoch and the oldest version each `B` its read-ahead read stands on ({@link Admitted}).
   */
  static async open(
    ctx: MutationCtx,
    push: Pushed & {
      readonly writer: ArrayBuffer;
      readonly root: string;
      readonly acked: number;
      readonly identity?: string | undefined;
      readonly stood: Infer<typeof stoodValidator>;
      readonly epoch: string | null;
    },
  ): Promise<Replicas> {
    const db = ctx.db;
    const writer = new Writer(Bytes.of(push.writer));
    const [stamped, stood, admission] = await Promise.allSettled([
      Replicas.#stamped(ctx, push.epoch),
      Tops.stood(db, push.stood),
      Replicas.#admission(db, writer, push),
    ]);
    if (stamped.status === "rejected") throw stamped.reason;
    if (stood.status === "rejected") throw stood.reason;
    if (admission.status === "rejected") throw admission.reason;
    const key = stamped.value;
    const { claimed, row, receipt, bound } = admission.value;
    const capabilities = new Capabilities(key);
    const handle = (counter: number) => capabilities.handle(push.push.replicaId, counter);
    return new Replicas(
      db,
      row,
      writer,
      push.root,
      push.identity,
      bound,
      claimed,
      receipt,
      push.acked,
      handle,
      key,
    );
  }

  /** The state's epoch and stamp ({@link PushedLaw}), and then the secret, which a first push makes. */
  static async #stamped(ctx: MutationCtx, epoch: string | null): Promise<Uint8Array> {
    await Stamp.pushed(ctx.db, epoch);
    await Stamp.admit(ctx);
    return await Secret.open(ctx.db);
  }

  static async #admission(
    db: MutationCtx["db"],
    writer: Writer,
    push: Pushed & {
      readonly writer: ArrayBuffer;
      readonly root: string;
      readonly identity?: string | undefined;
    },
  ): Promise<{
    claimed: Claimed;
    row: Doc<"admissions"> | null;
    receipt: Receipt | null;
    bound: boolean;
  }> {
    const claimed = Replicas.claim(push.writer, push);
    const row = await Replicas.row(db, writer.hex);
    const [receipt, bound] = await Promise.all([
      Replicas.#resent(db, row, claimed.record),
      Replicas.binds(db, row, push.root, push.identity),
    ]);
    return { claimed, row, receipt, bound };
  }

  /** A read-ahead's secret, none before any field or receipt exists, admission row and binding. */
  static async ahead(
    this: void,
    db: QueryCtx["db"],
    hex: string,
    root: string,
    identity: string | undefined,
    ancestry: Ancestry,
  ): Promise<{
    secret: Uint8Array | undefined;
    row: Doc<"admissions"> | null;
    bound: boolean;
  }> {
    const [secret, { row, bound }] = await Promise.all([
      Secret.find(db),
      Replicas.row(db, hex).then(async (row) => ({
        row,
        bound: await Replicas.binds(db, row, root, identity, ancestry),
      })),
    ]);
    return { secret, row, bound };
  }

  /**
   * What each record of a batch gets before it runs, in order, as if every one admitted before it
   * settles: a receipt or a refusal of its own, or nothing when it is admitted. Admission is in the
   * replica's counter order, so once one is not admitted no later one is ({@link Bound}).
   */
  static async admit(
    db: QueryCtx["db"],
    row: Doc<"admissions"> | null,
    bound: boolean,
    handle: (counter: number) => string,
    records: readonly Claimed[],
  ): Promise<{ answered: Answered | undefined; started: readonly string[] }[]> {
    if (!bound) return records.map(() => ({ answered: Replicas.unbound(), started: [] }));
    const readyThrough = row?.readyThrough ?? -1;
    let through = readyThrough;
    let clock = row?.clock ?? 0;
    const receipts = await Promise.all(
      records.map(({ record }) => Replicas.#resent(db, row, record)),
    );
    return records.map((claimed, at) => {
      const { record } = claimed;
      const receipt = receipts[at] ?? null;
      const answered = Replicas.#answer(receipt, handle, claimed, readyThrough, through, clock);
      if (answered === undefined) {
        through = record.counter;
        clock = record.clock + recordMinted(record);
      } else if (record.counter > readyThrough) through = Number.NEGATIVE_INFINITY;
      return { answered, started: receipt?.started ?? [] };
    });
  }

  /**
   * The answer `claimed` gets without running when its replica has settled through `readyThrough`
   * and the batch admitted through `through`, its clock at `clock`: its receipt, a refusal of an
   * acknowledged or out-of-order counter, or of a clock below the replica's; nothing when it is
   * admitted. Only a resend's claim is compared, so only a resend's is computed here.
   */
  static #answer(
    receipt: Receipt | null,
    handle: (counter: number) => string,
    { record, push }: Claimed,
    readyThrough: number,
    through: number,
    clock: number,
  ): Answered | undefined {
    if (record.counter <= readyThrough) {
      // A counter its device acknowledged is never sent again by a device that keeps its word.
      if (receipt === null) return { outcome: "acked", seq: 0, readyThrough };
      if (receipt.claim !== Claim.of(push, record))
        return { outcome: "reclaimed", seq: 0, readyThrough };
      return Replicas.#receipted(receipt, readyThrough, handle(record.counter));
    }
    if (record.counter !== through + 1) return { outcome: "out-of-order", seq: 0, readyThrough };
    // A record minting below its replica's clock would reuse an id an earlier record minted.
    if (record.clock < clock) return { outcome: "clock", seq: 0, readyThrough, clock };
    return undefined;
  }

  static #receipted(receipt: Receipt, readyThrough: number, handle: string): Answered {
    return {
      outcome: receipt.outcome,
      seq: receipt.seq,
      readyThrough,
      handle,
      ...(receipt.effects === undefined ? {} : { effects: receipt.effects }),
      ...(receipt.error === undefined ? {} : { error: receipt.error }),
      ...(receipt.heads === undefined ? {} : { heads: receipt.heads }),
    };
  }

  /** The answer the record gets without running; nothing when it is admitted. */
  answer(): Answered | undefined {
    if (!this.bound) return Replicas.unbound();
    const through = this.row?.readyThrough ?? -1;
    return Replicas.#answer(
      this.receipt,
      this.handle,
      this.claimed,
      through,
      through,
      this.row?.clock ?? 0,
    );
  }

  /**
   * The counters `released`, the lowest of the counters the replica's device still names pending
   * and its batch's first, moved past the point a push of the replica last released its record
   * rows to: the rows there are this replica's to collect (`Release`), and settling records it.
   */
  releases(released: number): Released | undefined {
    const from = this.row?.released ?? 0;
    if (released <= from) return undefined;
    this.#released = released;
    return { from, to: released };
  }

  /**
   * Settle the admitted record: its receipt joins those in flight, keeping the fields a Head'ed
   * record's run queued beyond those it writes (`heads`) and those its push `started` so a resend
   * is answered alike, those its
   * device acknowledged since the last settle retire, and its counter is ready. The writer's first settles its
   * admission row and files it under its root (`Ancestry`).
   */
  async settle(
    outcome: Settled,
    effects?: Effects,
    error?: Refused,
    heads: readonly Headed[] = [],
    started: readonly string[] = [],
  ): Promise<Answered> {
    const { record, push } = this.claimed;
    const receipt: Receipt = {
      counter: record.counter,
      claim: Claim.of(push, record),
      outcome,
      seq: -1,
      ...(effects === undefined ? {} : { effects }),
      ...(error === undefined ? {} : { error }),
      ...(heads.length === 0 ? {} : { heads: [...heads] }),
      ...(started.length === 0 ? {} : { started: [...started] }),
    };
    const hex = this.writer.hex;
    const kept = error?.data === undefined ? receipt : await this.#bounded(hex, receipt);
    const retires = this.acked > (this.row?.acked ?? -1);
    const fields = {
      readyThrough: record.counter,
      clock: record.clock + recordMinted(record),
      ...(retires ? { acked: this.acked } : {}),
      ...(this.#released === undefined ? {} : { released: this.#released }),
    };
    if (this.row === null) {
      await this.db.insert("admissions", {
        writer: hex,
        ...(this.identity === undefined ? {} : { identity: this.identity }),
        ...fields,
      });
      await Ancestry.file(this.db, this.root, this.writer);
    } else await this.db.patch(this.row._id, fields);
    if (retires)
      for await (const held of this.db
        .query("receipts")
        .withIndex("by_writer_and_counter", (q) => q.eq("writer", hex).lte("counter", this.acked)))
        await this.db.delete(held._id);
    await this.db.insert("receipts", { writer: hex, ...kept });
    return Replicas.#receipted(kept, record.counter, this.handle(record.counter));
  }

  /**
   * `receipt`, or, when the data its rejection carries would take it past Convex's document
   * bounds, a `limitExceeded` refusal with Convex's text and no data ({@link Oversized}), so
   * its insert never fails the push untyped. The receipt is measured as Convex stores it, with the
   * `_id` of the table's first row only when the bound depends on its length, as a hosted insert
   * reads it.
   */
  async #bounded(hex: string, receipt: Receipt): Promise<Receipt> {
    const { bytes, nesting } = Value.measure({ writer: hex, ...receipt });
    const crossed =
      Value.nested(nesting) ??
      DocumentSize.refusal(bytes + DocumentSize.id(await this.#idLength(bytes)));
    if (crossed === undefined) return receipt;
    const { error: _, ...rest } = receipt;
    return {
      ...rest,
      outcome: "limitExceeded",
      error: { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", reason: crossed },
    };
  }

  /** The length of a receipt's `_id` where a document `bytes` long but its `_id` depends on it. */
  async #idLength(bytes: number): Promise<number> {
    const shortest = DocumentSize.refusal(bytes + DocumentSize.id(LIMITS.shortestId));
    const longest = DocumentSize.refusal(bytes + DocumentSize.id(LIMITS.longestId));
    if (shortest !== undefined || longest === undefined) return LIMITS.shortestId;
    const first = await this.db.query("receipts").first();
    return first?._id.length ?? LIMITS.shortestId;
  }
}
