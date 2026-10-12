import { ConvexError } from "convex/values";

import { Record } from "../../sequence/proto/op";
import type { Doc, MutationCtx } from "../server";
import type { Answered, Settled } from "./answers";
import { Writer } from "../../sequence/proto/id";
import { Bytes } from "./bytes";
import { Capabilities } from "./capabilities";
import { Claim, type Envelope } from "./claim";

/**
 * A replica's admission (§P6, §4.4): one row holding its cursor, its clock and the receipts its
 * device has not yet acknowledged, so a push reads and writes one document for all of it. A push
 * names the newest counter whose answer its device holds (`acked`); the receipts through it
 * retire, so the row keeps only the records in flight, a few at most.
 */
export class Replicas {
  private constructor(
    private readonly db: MutationCtx["db"],
    private readonly row: Doc<"admissions"> | null,
    private readonly hex: string,
    private readonly field: string,
    private readonly claim: string,
    private readonly acked: number,
    private readonly handles: { readonly capabilities: Capabilities; readonly replicaId: string },
    /** The record pushed. */
    readonly record: Record,
  ) {}

  /**
   * The admission of one replica's push of `record`: its envelope names it by the counter the
   * record carries, and its claim is the record's (§P6). `secret` is the component's, read once
   * for the push.
   */
  static async open(
    db: MutationCtx["db"],
    secret: Uint8Array,
    push: {
      readonly field: string;
      readonly writer: ArrayBuffer;
      readonly record: ArrayBuffer;
      readonly push: Envelope;
      readonly acked: number;
    },
  ): Promise<Replicas> {
    const record = Record.decode(Bytes.of(push.record));
    if (push.push.mutationId !== record.counter)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: `a push names mutation ${push.push.mutationId} for record ${record.counter}`,
      });
    const claim = Claim.of(push.push, [
      { fieldRef: push.field, base: record.base, ops: Record.changes(record.changes) },
    ]);
    const hex = new Writer(Bytes.of(push.writer)).hex;
    // A replica writes only as the writer its deployment and replica id derive (§2.1), so no push
    // admits, clocks or settles another replica's records.
    if (Writer.replica(push.push.deployment, push.push.replicaId).hex !== hex)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: "a push's writer is not the one its deployment and replica derive",
      });
    const row = await db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", hex))
      .unique();
    const handles = { capabilities: new Capabilities(secret), replicaId: push.push.replicaId };
    return new Replicas(db, row, hex, push.field, claim, push.acked, handles, record);
  }

  get #through(): number {
    return this.row?.readyThrough ?? -1;
  }

  #handle(counter: number): string {
    return this.handles.capabilities.handle(this.handles.replicaId, counter);
  }

  /**
   * The answer the record gets without running: its receipt, a refusal of an acknowledged or
   * out-of-order counter, or of a clock below the replica's; nothing when it is admitted.
   */
  answer(): Answered | undefined {
    const { record } = this;
    const readyThrough = this.#through;
    if (record.counter <= readyThrough) {
      const receipt = this.row?.receipts.find((held) => held.counter === record.counter);
      // A counter its device acknowledged is never sent again by a device that keeps its word.
      if (receipt === undefined) return { outcome: "acked", seq: 0, readyThrough };
      if (receipt.claim !== this.claim) return { outcome: "reclaimed", seq: 0, readyThrough };
      return {
        outcome: receipt.outcome,
        seq: receipt.seq,
        readyThrough,
        handle: this.#handle(record.counter),
      };
    }
    if (record.counter !== readyThrough + 1)
      return { outcome: "out-of-order", seq: 0, readyThrough };
    // A record minting below its replica's clock would reuse an id an earlier record minted.
    if (record.clock < (this.row?.clock ?? 0)) return { outcome: "clock", seq: 0, readyThrough };
    return undefined;
  }

  /** Settle the admitted record: its receipt joins those in flight, and its counter is ready. */
  async settle(outcome: Settled, seq: number): Promise<Answered> {
    const { record } = this;
    const receipt = {
      counter: record.counter,
      field: this.field,
      claim: this.claim,
      outcome,
      seq,
    };
    const fields = {
      readyThrough: record.counter,
      clock: record.clock + Record.minted(record.changes),
      receipts: [
        ...(this.row?.receipts ?? []).filter((held) => held.counter > this.acked),
        receipt,
      ],
    };
    if (this.row === null) await this.db.insert("admissions", { writer: this.hex, ...fields });
    else await this.db.patch(this.row._id, fields);
    return { outcome, seq, readyThrough: record.counter, handle: this.#handle(record.counter) };
  }
}
