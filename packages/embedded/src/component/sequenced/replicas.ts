import { ConvexError } from "convex/values";

import { Writer } from "../../sequence/id";
import { decodeRecord, type Record, recordMinted } from "../../sequence/op";
import type { Meter } from "../meter";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { Answered, Effects, Receipt, Refused, Settled } from "./answers";
import { Bytes } from "./bytes";
import { Capabilities } from "./capabilities";
import { Claim, type Envelope } from "./claim";

/** One record a push carries: its bytes, and what its claim names of the mutation that ran it. */
export interface Pushed {
  readonly record: ArrayBuffer;
  readonly push: Envelope;
}

/** A pushed record, decoded, with its claim. */
export interface Claimed {
  readonly record: Record;
  readonly claim: string;
}

/**
 * A replica's admission (§P6, §4.4): one row holding its cursor, its clock and the receipts its
 * device has not yet acknowledged, so a push reads and writes one document for all of it. A push
 * names the newest counter whose answer its device holds (`acked`); the receipts through it
 * retire, so the row keeps only the records in flight, a few at most. A record writes any number
 * of fields, and none: a mutation that writes no collaborative field is a record of no field,
 * admitted in the replica's one counter like any other.
 */
export class Replicas {
  /** Where the replica's collection of its record rows reached in this push, once it ran. */
  #collected: number | undefined;

  private constructor(
    private readonly db: MutationCtx["db"],
    private readonly row: Doc<"admissions"> | null,
    private readonly hex: string,
    private readonly claimed: Claimed,
    private readonly acked: number,
    private readonly handle: (counter: number) => string,
  ) {}

  get record(): Record {
    return this.claimed.record;
  }

  /** A pushed record, decoded, with its claim, once its envelope is its writer's replica's. */
  static claim(this: void, writer: ArrayBuffer, pushed: Pushed): Claimed {
    const record = decodeRecord(Bytes.of(pushed.record));
    if (pushed.push.mutationId !== record.counter)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: `a push names mutation ${pushed.push.mutationId} for record ${record.counter}`,
      });
    // A replica writes only as the writer its deployment and replica id derive (§2.1), so no push
    // admits, clocks or settles another replica's records.
    if (
      Writer.replica(pushed.push.deployment, pushed.push.replicaId).hex !==
      new Writer(Bytes.of(writer)).hex
    )
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: "a push's writer is not the one its deployment and replica derive",
      });
    return { record, claim: Claim.of(pushed.push, Bytes.of(pushed.record)) };
  }

  static async row(this: void, db: QueryCtx["db"], hex: string): Promise<Doc<"admissions"> | null> {
    return await db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", hex))
      .unique();
  }

  /**
   * The admission of one replica's push of a record; `secret` is the component's, read beside the
   * replica's row.
   */
  static async open(
    db: MutationCtx["db"],
    secret: Promise<Uint8Array>,
    push: Pushed & { readonly writer: ArrayBuffer; readonly acked: number },
  ): Promise<Replicas> {
    const claimed = Replicas.claim(push.writer, push);
    const hex = new Writer(Bytes.of(push.writer)).hex;
    const [key, row] = await Promise.all([secret, Replicas.row(db, hex)]);
    const capabilities = new Capabilities(key);
    const handle = (counter: number) => capabilities.handle(push.push.replicaId, counter);
    return new Replicas(db, row, hex, claimed, push.acked, handle);
  }

  /**
   * What each record of a batch gets before it runs, in order, as if every one admitted before it
   * settles: a receipt or a refusal of its own, or nothing when it is admitted. Admission is in the
   * replica's counter order, so once one is not admitted no later one is.
   */
  static admit(
    row: Doc<"admissions"> | null,
    handle: (counter: number) => string,
    records: readonly Claimed[],
  ): (Answered | undefined)[] {
    const readyThrough = row?.readyThrough ?? -1;
    let through = readyThrough;
    let clock = row?.clock ?? 0;
    return records.map(({ record, claim }) => {
      const answered = Replicas.#answer(row, handle, record, claim, readyThrough, through, clock);
      if (answered === undefined) {
        through = record.counter;
        clock = record.clock + recordMinted(record);
      } else if (record.counter > readyThrough) through = Number.NEGATIVE_INFINITY;
      return answered;
    });
  }

  /**
   * The answer `record` gets without running when its replica has settled through `readyThrough`
   * and the batch admitted through `through`, its clock at `clock`: its receipt, a refusal of an
   * acknowledged or out-of-order counter, or of a clock below the replica's; nothing when it is
   * admitted.
   */
  static #answer(
    row: Doc<"admissions"> | null,
    handle: (counter: number) => string,
    record: Record,
    claim: string,
    readyThrough: number,
    through: number,
    clock: number,
  ): Answered | undefined {
    if (record.counter <= readyThrough) {
      const receipt = row?.receipts.find((held) => held.counter === record.counter);
      // A counter its device acknowledged is never sent again by a device that keeps its word.
      if (receipt === undefined) return { outcome: "acked", seq: 0, readyThrough };
      if (receipt.claim !== claim) return { outcome: "reclaimed", seq: 0, readyThrough };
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
    };
  }

  /** The answer the record gets without running; nothing when it is admitted. */
  answer(): Answered | undefined {
    const through = this.row?.readyThrough ?? -1;
    const { record, claim } = this.claimed;
    return Replicas.#answer(
      this.row,
      this.handle,
      record,
      claim,
      through,
      through,
      this.row?.clock ?? 0,
    );
  }

  /**
   * Delete the replica's merged record rows its pushes no longer read, as many as `meter` leaves
   * room for: those below `released`, the lowest of the counters its device still names pending
   * and this record's own. A device names every merged record it has not yet held
   * canonical, and holds one canonical only once the batch that placed it committed, so a record
   * below `released` is placed; one still queued (a device that named its pending wrongly) stops
   * the sweep, which never takes a record its sequencer has yet to read. The range holds merged
   * records alone, so the batch that places and deletes a Head record never meets it.
   */
  async collect(released: number, meter: Meter): Promise<void> {
    const from = this.row?.collected ?? 0;
    if (released <= from) return;
    const room = await meter.room(Number.POSITIVE_INFINITY);
    const dead = await this.db
      .query("records")
      .withIndex("by_hex_and_merged_and_counter", (q) =>
        q.eq("hex", this.hex).eq("merged", true).gte("counter", from).lt("counter", released),
      )
      .take(room);
    const queued = await Promise.all(
      dead.map((record) =>
        this.db
          .query("queue")
          .withIndex("by_record", (q) => q.eq("record", record._id))
          .first(),
      ),
    );
    const stop = queued.findIndex((entry) => entry !== null);
    const taken = stop < 0 ? dead : dead.slice(0, stop);
    await Promise.all(taken.map((record) => this.db.delete(record._id)));
    this.#collected =
      stop >= 0
        ? (dead[stop]?.counter ?? from)
        : dead.length < room
          ? released
          : (dead.at(-1)?.counter ?? from);
  }

  /** Settle the admitted record: its receipt joins those in flight, and its counter is ready. */
  async settle(outcome: Settled, effects?: Effects, error?: Refused): Promise<Answered> {
    const { record, claim } = this.claimed;
    const receipt: Receipt = {
      counter: record.counter,
      claim,
      outcome,
      seq: -1,
      ...(effects === undefined ? {} : { effects }),
      ...(error === undefined ? {} : { error }),
    };
    const fields = {
      readyThrough: record.counter,
      clock: record.clock + recordMinted(record),
      receipts: [
        ...(this.row?.receipts ?? []).filter((held) => held.counter > this.acked),
        receipt,
      ],
      ...(this.#collected === undefined ? {} : { collected: this.#collected }),
    };
    if (this.row === null) await this.db.insert("admissions", { writer: this.hex, ...fields });
    else await this.db.patch(this.row._id, fields);
    return Replicas.#receipted(receipt, record.counter, this.handle(record.counter));
  }
}
