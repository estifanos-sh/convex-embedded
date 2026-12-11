import { ConvexError } from "convex/values";

import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { Meter } from "../meter";
import type { Doc, MutationCtx } from "../server";
import type { Bare, Committed, HeldVerdicts, Receipt } from "./answers";
import { Paged } from "../../server/paged";
import type { Reminted, Resend, Retired } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Resent } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Verdicts } from "../../../../../docs/spec/fields/merge.yaml";
import type { Flipped } from "../../../../../docs/spec/fields/log.yaml";

/** What a receipt's `fields` adds before its first entry: its key and its array. */
const FIELDS_BYTES = "fields".length + 1 + 2;
/** What a receipt's `bare` adds before its first entry: its key, its pages and the first page. */
const BARE_BYTES = "bare".length + 1 + 2 + 2;
/** What a held `corrections` adds before its first entry: its key, its pages and the first page. */
const CORRECTIONS_BYTES = "corrections".length + 1 + 2 + 2;
/** What another page of corrections adds. */
const PAGE_BYTES = 2;
/** {@link Reminted} */
const KEYED_BYTES = "keyed".length + 1 + 2 + 2;

const INDEX = "by_writer_and_through_and_from";

/** The receipts of a document as a call reads them: its documents, one or a receipt's parts, and
 * the `through` they are filed under. */
interface Filed {
  readonly docs: readonly Doc<"receipts">[];
  readonly from: number;
  readonly through: number;
  readonly entries: readonly Receipt[];
}

/**
 * {@link Resend}: a writer's receipts, one document a component call that settled records, each
 * record's at its place from the document's `from`, filed under its last counter, `through`; a
 * document a call files again keeps the `through` of the one it replaces ({@link Retired}), so a
 * counter's receipt is the one at its place in the document of the least `through` at or past it
 * whose `from` is the greatest at or below it. A call files its records' receipts as they settle
 * and writes them at its close, starting another document only where the next would carry one
 * past Convex's document bounds.
 */
export class Receipts {
  #read: Filed | null = null;
  readonly #filed: Receipt[] = [];
  #bytes = 0;

  /** `under`: the `through` every document it files keeps, where it files receipts again. */
  constructor(
    private readonly db: MutationCtx["db"],
    private readonly writer: string,
    private readonly under?: number,
  ) {}

  /** The receipt document holding `receipt` alone, which a receipt must fit as Convex stores it. */
  static alone(this: void, writer: string, receipt: Receipt): Record<string, unknown> {
    return { writer, from: receipt.counter, through: receipt.counter, entries: [receipt] };
  }

  /** `counter`'s receipt, none once `acked` passed it or its document retired ({@link Resend}). */
  async find(counter: number, acked = -1): Promise<Receipt | null> {
    if (counter <= acked) return null;
    const filed = await this.#holding(counter);
    return filed?.entries[counter - filed.from] ?? null;
  }

  async #holding(counter: number): Promise<Filed | null> {
    const read = this.#read;
    if (read !== null && read.from <= counter && counter - read.from < read.entries.length)
      return read;
    const first = await this.db
      .query("receipts")
      .withIndex(INDEX, (q) => q.eq("writer", this.writer).gte("through", counter))
      .first();
    const doc =
      first === null || first.from > counter || counter - first.from < first.entries.length
        ? first
        : await this.#slice(first.through, counter);
    if (doc === null || doc.from > counter) {
      this.#read = null;
      return null;
    }
    const docs =
      (doc.parts ?? 1) === 1
        ? [doc]
        : await this.db
            .query("receipts")
            .withIndex(INDEX, (q) =>
              q.eq("writer", this.writer).eq("through", doc.through).eq("from", doc.from),
            )
            .take(doc.parts ?? 1);
    const parts = docs.flatMap(({ entries }) => entries);
    const filed = {
      docs,
      from: doc.from,
      through: doc.through,
      entries: docs.length === 1 ? doc.entries : [Receipts.#merged(parts)],
    };
    this.#read = filed;
    return filed;
  }

  /** Of the documents filed under `through`, the first of the one whose `from` is the greatest at
   * or below `counter`: a document filed again, or the first of a receipt's parts. */
  async #slice(through: number, counter: number): Promise<Doc<"receipts"> | null> {
    const last = await this.db
      .query("receipts")
      .withIndex(INDEX, (q) =>
        q.eq("writer", this.writer).eq("through", through).lte("from", counter),
      )
      .order("desc")
      .first();
    if (last === null) return null;
    return await this.db
      .query("receipts")
      .withIndex(INDEX, (q) =>
        q.eq("writer", this.writer).eq("through", through).eq("from", last.from),
      )
      .first();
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
    await this.#insert(this.#filed.splice(0), this.under);
  }

  async #insert(entries: Receipt[], under?: number): Promise<void> {
    const first = entries[0];
    const last = entries.at(-1);
    if (first === undefined || last === undefined) return;
    const through = under ?? last.counter;
    const doc = { writer: this.writer, from: first.counter, through, entries };
    if (entries.length > 1 || DocumentSize.measure(doc, LIMITS.longestId) <= LIMITS.documentBytes) {
      await this.db.insert("receipts", doc);
      return;
    }
    const parts = Receipts.#parts(this.writer, first);
    for (const [at, part] of parts.entries())
      await this.db.insert("receipts", {
        ...doc,
        entries: [part],
        ...(at === 0 ? { parts: parts.length } : {}),
      });
  }

  /**
   * {@link Resend}: a receipt past a document's bounds alone as the documents it fills in order,
   * each holding its counter, claim, seed and outcome and the next slice of its lists that fits:
   * its inserts' and verdicts' text, its fields, its bare fields and its corrections; the first
   * its error and the rest of its effects. A record's receipt so costs a document a document's
   * bytes it holds.
   */
  static #parts(this: void, writer: string, receipt: Receipt): Receipt[] {
    const { effects, error, fields = [], bare: paged = [], held, keyed: rows, ...head } = receipt;
    const bare = Paged.decode(paged);
    const keyed = Paged.decode(rows ?? []);
    let row = 0;
    let sliced = 0;
    const corrections = Paged.decode(held?.corrections ?? []);
    const parts: Receipt[] = [];
    let inserts = effects?.inserts ?? "";
    let each = held?.each ?? "";
    let field = 0;
    let answered = 0;
    let correction = 0;
    while (
      parts.length === 0 ||
      inserts.length + each.length > 0 ||
      field < fields.length ||
      answered < bare.length ||
      correction < corrections.length ||
      row < keyed.length
    ) {
      const first = parts.length === 0;
      const part: Receipt = {
        ...head,
        ...(first && error !== undefined ? { error } : {}),
        ...(effects === undefined
          ? {}
          : {
              effects: first
                ? { ...effects, inserts: "" }
                : { inserts: "", schedules: [], uploads: [], revisions: [] },
            }),
        ...(held === undefined
          ? {}
          : {
              held: { each: "", ...(first && held.code !== undefined ? { code: held.code } : {}) },
            }),
      };
      const room =
        LIMITS.documentBytes - DocumentSize.measure(Receipts.alone(writer, part), LIMITS.longestId);
      let left = room;
      // Both texts are ASCII, a byte a character: hosted ids and one verdict letter each.
      const text = (from: string): [string, string] => {
        const taken = from.slice(0, Math.max(0, left));
        left -= taken.length;
        return [taken, from.slice(taken.length)];
      };
      if (part.effects !== undefined) [part.effects.inserts, inserts] = text(inserts);
      if (part.held !== undefined) [part.held.each, each] = text(each);
      const kept: Committed[] = [];
      for (; field < fields.length && kept.length < LIMITS.arrayItems; field += 1) {
        const item = fields[field] ?? Receipts.#unfit();
        const bytes = DocumentSize.value(item) + (kept.length === 0 ? FIELDS_BYTES : 0);
        if (bytes > left) break;
        left -= bytes;
        kept.push(item);
      }
      if (kept.length > 0) part.fields = kept;
      const unstarted: Bare[] = [];
      for (; answered < bare.length; answered += 1) {
        const item = bare[answered] ?? Receipts.#unfit();
        const bytes =
          DocumentSize.value(item) +
          (unstarted.length === 0
            ? BARE_BYTES
            : unstarted.length % LIMITS.arrayItems === 0
              ? PAGE_BYTES
              : 0);
        if (bytes > left) break;
        left -= bytes;
        unstarted.push(item);
      }
      if (unstarted.length > 0) part.bare = Paged.encode(unstarted);
      const corrected: { at: number; correction: ArrayBuffer }[] = [];
      for (; part.held !== undefined && correction < corrections.length; correction += 1) {
        const item = corrections[correction] ?? Receipts.#unfit();
        const bytes =
          DocumentSize.value(item) +
          (corrected.length === 0
            ? CORRECTIONS_BYTES
            : corrected.length % LIMITS.arrayItems === 0
              ? PAGE_BYTES
              : 0);
        if (bytes > left) break;
        left -= bytes;
        corrected.push(item);
      }
      if (part.held !== undefined && corrected.length > 0)
        part.held.corrections = Paged.encode(corrected);
      const slices: (typeof keyed)[number][] = [];
      for (; row < keyed.length;) {
        const item = keyed[row] ?? Receipts.#unfit();
        const whole = { ...item, row: item.row.slice(sliced) };
        const { more: _, ...rest } = whole;
        const bytes =
          DocumentSize.value(rest) +
          (slices.length === 0
            ? KEYED_BYTES
            : slices.length % LIMITS.arrayItems === 0
              ? PAGE_BYTES
              : 0);
        if (bytes <= left) {
          left -= bytes;
          slices.push(whole);
          row += 1;
          sliced = 0;
          continue;
        }
        const room = left - (bytes - whole.row.byteLength) - "more".length - 2;
        if (room <= 0) break;
        slices.push({ ...whole, row: whole.row.slice(0, room), more: true });
        sliced += room;
        left = 0;
        break;
      }
      if (slices.length > 0) part.keyed = Paged.encode(slices);
      if (!first && left === room) Receipts.#unfit();
      parts.push(part);
    }
    return parts;
  }

  /** A receipt of `parts` as one, each list's slices in order. */
  static #merged(this: void, parts: readonly Receipt[]): Receipt {
    const [first] = parts;
    if (first === undefined) throw Receipts.#unfit();
    const fields = parts.flatMap((part) => part.fields ?? []);
    const bare = parts.flatMap((part) => Paged.decode(part.bare ?? []));
    const corrections = parts.flatMap((part) => Paged.decode(part.held?.corrections ?? []));
    const keyed = parts.flatMap((part) => Paged.decode(part.keyed ?? []));
    const { fields: _, bare: __, keyed: ___, ...head } = first;
    return {
      ...head,
      ...(first.effects === undefined
        ? {}
        : {
            effects: {
              ...first.effects,
              inserts: parts.map((part) => part.effects?.inserts ?? "").join(""),
            },
          }),
      ...(fields.length === 0 ? {} : { fields }),
      ...(bare.length === 0 ? {} : { bare: Paged.encode(bare) }),
      ...(keyed.length === 0 ? {} : { keyed: Paged.encode(keyed) }),
      ...(first.held === undefined
        ? {}
        : {
            held: {
              ...first.held,
              each: parts.map((part) => part.held?.each ?? "").join(""),
              ...(corrections.length === 0 ? {} : { corrections: Paged.encode(corrections) }),
            },
          }),
    };
  }

  static #unfit(this: void): never {
    throw new ConvexError({
      code: "EMBEDDED_INVARIANT",
      message: "a receipt's slice fits no document of its own",
    });
  }

  /** Keeps each record's held verdicts, those {@link Verdicts} answers, and the fields its call
   * held bare, on its receipt, one patch a document, so a resend is answered them ({@link Resend},
   * {@link Resent}). */
  async hold(
    verdicts: readonly {
      counter: number;
      held?: HeldVerdicts;
      bare?: readonly (readonly Bare[])[];
    }[],
  ): Promise<void> {
    let filed: Filed | null = null;
    let entries: Receipt[] = [];
    for (const { counter, held, bare } of verdicts) {
      const holding = await this.#holding(counter);
      if (holding === null)
        throw new ConvexError({
          code: "EMBEDDED_INVARIANT",
          message: "a held record's verdict or bare field names no receipt",
        });
      if (holding !== filed) {
        if (filed !== null) await this.#patch(filed, entries);
        filed = holding;
        entries = [...holding.entries];
      }
      const at = counter - holding.from;
      const entry = entries[at];
      if (entry !== undefined)
        entries[at] = {
          ...entry,
          ...(held === undefined ? {} : { held }),
          ...(bare === undefined ? {} : { bare: bare.map((page) => [...page]) }),
        };
    }
    if (filed !== null) await this.#patch(filed, entries);
  }

  /** `filed` holding `entries`, packed again as a call files them where they no longer fit its
   * one document ({@link Resend}). */
  async #patch(filed: Filed, entries: Receipt[]): Promise<void> {
    const [doc] = filed.docs;
    if (
      doc !== undefined &&
      filed.docs.length === 1 &&
      DocumentSize.measure({ ...doc, entries }, LIMITS.longestId) <= LIMITS.documentBytes
    ) {
      await this.db.patch("receipts", doc._id, { entries });
      if (this.#read === filed) this.#read = { ...filed, docs: [{ ...doc, entries }], entries };
      return;
    }
    await this.#delete(filed);
    const packed = new Receipts(this.db, this.writer, filed.through);
    for (const entry of entries) await packed.file(entry);
    await packed.close();
  }

  async #delete(filed: Filed): Promise<void> {
    for (const { _id } of filed.docs) await this.db.delete("receipts", _id);
    this.#read = null;
  }

  /** {@link Flipped}, {@link Resend} */
  async flip(counter: number, code: string): Promise<void> {
    const filed = await this.#holding(counter);
    const at = filed === null ? -1 : counter - filed.from;
    const entry = filed?.entries[at];
    if (filed === null || entry === undefined) return;
    const limit = code === "EMBEDDED_INADMISSIBLE";
    const { effects: _, held, ...rest } = entry;
    const entries = [...filed.entries];
    entries[at] = {
      ...rest,
      outcome: limit ? "limitExceeded" : "rejected",
      error: limit
        ? { code, refusal: "limitExceeded", reason: "its fold refused it" }
        : { code: "EMBEDDED_REJECTED", reason: `its fold refused it ${code}` },
      held: { each: "x".repeat(held?.each.length ?? 0), code },
    };
    await this.#patch(filed, entries);
  }

  /** Names `field` among the fields `counter`'s receipt answers, where it is held, moving that
   * receipt into a document of its own and halving the rest of its document around it, so the
   * receipts of a call whose records flip one by one are each written again at most a logarithmic
   * number of times ({@link Resend}), each part under the document's own `through`, which the
   * retire that would have taken the document takes with it ({@link Retired}). */
  async refuse(counter: number, field: string): Promise<void> {
    const filed = await this.#holding(counter);
    const at = filed === null ? -1 : counter - filed.from;
    const entry = filed?.entries[at];
    if (filed === null || entry === undefined) return;
    const entries = [...filed.entries];
    entries[at] = { ...entry, fields: [...(entry.fields ?? []), { field }] };
    if (entries.length === 1) return await this.#patch(filed, entries);
    await this.#delete(filed);
    let low = 0;
    let high = entries.length;
    while (high - low > 1) {
      const middle = (low + high) >>> 1;
      if (at < middle) {
        await this.#insert(entries.slice(middle, high), filed.through);
        high = middle;
      } else {
        await this.#insert(entries.slice(low, middle), filed.through);
        low = middle;
      }
    }
    await this.#insert(entries.slice(low, high), filed.through);
  }

  /**
   * {@link Retired}: the writer's receipt documents `acked` passed whole and `after` had not, as
   * many as the transaction holds short of the line at which Convex warns of it; where it stopped
   * short with a document left, the counter the next step retires past, which repeats the last
   * `through` it deleted, so the rest of a receipt in parts is not skipped; the document `acked`
   * stops inside keeps no held rows of a record it covers ({@link Reminted}).
   */
  static async retire(
    this: void,
    ctx: MutationCtx,
    writer: string,
    after: number,
    acked: number,
  ): Promise<number | undefined> {
    const meter = new Meter(ctx);
    const line = Meter.plus(Meter.STEP, Meter.LINE);
    let stopped: number | undefined;
    for await (const { _id, through } of ctx.db
      .query("receipts")
      .withIndex(INDEX, (q) => q.eq("writer", writer).gt("through", after).lte("through", acked))) {
      if (stopped !== undefined) return stopped - 1;
      await ctx.db.delete("receipts", _id);
      if ((await meter.shortfall(line)) !== undefined) stopped = through;
    }
    const left = await ctx.db
      .query("receipts")
      .withIndex(INDEX, (q) => q.eq("writer", writer).gt("through", acked))
      .first();
    if (left === null || left.from > acked || (left.parts ?? 1) > 1) return undefined;
    const entries = left.entries.map((entry) => {
      if (entry.counter > acked || entry.keyed === undefined) return entry;
      const { keyed: _, ...rest } = entry;
      return rest;
    });
    if (entries.some((entry, at) => entry !== left.entries[at]))
      await ctx.db.patch("receipts", left._id, { entries });
    return undefined;
  }
}
