import { ConvexError } from "convex/values";

import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import type { Doc, MutationCtx } from "../server";
import type { HeldAnswer, Receipt } from "./answers";
import type { Resend, Retired } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Verdicts } from "../../../../../docs/spec/fields/merge.yaml";

/** {@link Retired} */
const RETIRED = 2;

/**
 * {@link Resend}: a writer's receipts, one document a component call that settled records, each
 * record's at its place from the document's `from` through its `through`; a counter's receipt is
 * found by the first document of the writer whose `through` is at or past it. A call files its
 * records' receipts as they settle and writes them at its close, starting another document only
 * where the next would carry one past Convex's document bounds.
 */
export class Receipts {
  #read: Doc<"receipts"> | null = null;
  readonly #filed: Receipt[] = [];
  #bytes = 0;

  constructor(
    private readonly db: MutationCtx["db"],
    private readonly writer: string,
  ) {}

  /** The receipt document holding `receipt` alone, which a receipt must fit as Convex stores it. */
  static alone(this: void, writer: string, receipt: Receipt): Record<string, unknown> {
    return { writer, from: receipt.counter, through: receipt.counter, entries: [receipt] };
  }

  /** `counter`'s receipt, none once `acked` passed it or its document retired. */
  async find(counter: number, acked = -1): Promise<Receipt | null> {
    if (counter <= acked) return null;
    const doc = await this.#holding(counter);
    return doc?.entries[counter - doc.from] ?? null;
  }

  async #holding(counter: number): Promise<Doc<"receipts"> | null> {
    const read = this.#read;
    if (read !== null && read.from <= counter && counter <= read.through) return read;
    const doc = await this.db
      .query("receipts")
      .withIndex("by_writer_and_through", (q) =>
        q.eq("writer", this.writer).gte("through", counter),
      )
      .first();
    this.#read = doc;
    return doc !== null && doc.from <= counter ? doc : null;
  }

  /** Files a settled record's receipt, the next counter after the last filed. */
  async file(receipt: Receipt): Promise<void> {
    const bytes = DocumentSize.value(receipt);
    const last = this.#filed.at(-1);
    if (
      last !== undefined &&
      (last.counter + 1 !== receipt.counter ||
        this.#filed.length === LIMITS.arrayItems ||
        this.#bytes + bytes > LIMITS.documentBytes)
    )
      await this.close();
    if (this.#filed.length === 0)
      this.#bytes = DocumentSize.measure(
        { writer: this.writer, from: receipt.counter, through: receipt.counter, entries: [] },
        LIMITS.longestId,
      );
    this.#filed.push(receipt);
    this.#bytes += bytes;
  }

  async close(): Promise<void> {
    await this.#insert(this.#filed.splice(0));
  }

  async #insert(entries: Receipt[]): Promise<void> {
    const first = entries[0];
    const last = entries.at(-1);
    if (first === undefined || last === undefined) return;
    await this.db.insert("receipts", {
      writer: this.writer,
      from: first.counter,
      through: last.counter,
      entries,
    });
  }

  /** Keeps each record's held verdicts, those {@link Verdicts} answers, on its receipt, one patch
   * a document, so a resend is answered them ({@link Resend}). */
  async hold(verdicts: readonly { counter: number; held: readonly HeldAnswer[] }[]): Promise<void> {
    let doc: Doc<"receipts"> | null = null;
    let entries: Receipt[] = [];
    for (const { counter, held } of verdicts) {
      const holding = await this.#holding(counter);
      if (holding === null)
        throw new ConvexError({
          code: "EMBEDDED_INVARIANT",
          message: "a held record's verdict names no receipt",
        });
      if (holding !== doc) {
        if (doc !== null) await this.#patch(doc, entries);
        doc = holding;
        entries = [...holding.entries];
      }
      const at = counter - holding.from;
      const entry = entries[at];
      if (entry !== undefined) entries[at] = { ...entry, held: [...held] };
    }
    if (doc !== null) await this.#patch(doc, entries);
  }

  /** `doc` holding `entries`, packed again as a call files them where they no longer fit it
   * ({@link Resend}). */
  async #patch(doc: Doc<"receipts">, entries: Receipt[]): Promise<void> {
    if (DocumentSize.measure({ ...doc, entries }, LIMITS.longestId) <= LIMITS.documentBytes) {
      await this.db.patch("receipts", doc._id, { entries });
      if (this.#read === doc) this.#read = { ...doc, entries };
      return;
    }
    await this.db.delete("receipts", doc._id);
    this.#read = null;
    const packed = new Receipts(this.db, this.writer);
    for (const entry of entries) await packed.file(entry);
    await packed.close();
  }

  /** Names `field` among the fields `counter`'s receipt answers, where it is held, moving that
   * receipt into a document of its own and halving the rest of its document around it, so the
   * receipts of a call whose records flip one by one are each written again at most a logarithmic
   * number of times ({@link Resend}). */
  async refuse(counter: number, field: string): Promise<void> {
    const doc = await this.#holding(counter);
    const at = doc === null ? -1 : counter - doc.from;
    const entry = doc?.entries[at];
    if (doc === null || entry === undefined) return;
    const entries = [...doc.entries];
    entries[at] = { ...entry, fields: [...(entry.fields ?? []), { field }] };
    if (entries.length === 1) return await this.#patch(doc, entries);
    await this.db.delete("receipts", doc._id);
    this.#read = null;
    let low = 0;
    let high = entries.length;
    while (high - low > 1) {
      const middle = (low + high) >>> 1;
      if (at < middle) {
        await this.#insert(entries.slice(middle, high));
        high = middle;
      } else {
        await this.#insert(entries.slice(low, middle));
        low = middle;
      }
    }
    await this.#insert(entries.slice(low, high));
  }

  /** {@link Retired}: at most two of the writer's receipt documents `acked` passed whole. */
  static async retire(
    this: void,
    db: MutationCtx["db"],
    writer: string,
    acked: number,
  ): Promise<void> {
    for (const done of await db
      .query("receipts")
      .withIndex("by_writer_and_through", (q) => q.eq("writer", writer).lte("through", acked))
      .take(RETIRED))
      await db.delete(done._id);
  }
}
