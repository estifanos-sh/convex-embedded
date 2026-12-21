import { ConvexError, convexToJson, jsonToConvex, type Value } from "convex/values";

import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { Meter } from "../meter";
import type { Doc, MutationCtx } from "../server";
import type { Bare, Committed, HeldVerdicts, Receipt } from "./answers";
import { Paged } from "../../server/paged";
import type { Reminted, Resend, Retired } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Resent } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Twice } from "../../../../../docs/spec/storage/outbox.md";
import type { Verdicts } from "../../../../../docs/spec/fields/merge.yaml";
import type { Flipped } from "../../../../../docs/spec/fields/log.yaml";

const FIELDS_BYTES = "fields".length + 1 + 2;
const BARE_BYTES = "bare".length + 1 + 2 + 2;
const CORRECTIONS_BYTES = "corrections".length + 1 + 2 + 2;
const PAGE_BYTES = 2;
/** {@link Reminted} */
const KEYED_BYTES = "keyed".length + 1 + 2 + 2;

const INDEX = "by_writer_and_through_and_from";
/** {@link Twice} */
const FORWARDS = "by_writer_and_ready_and_forwarded_and_part";
/** {@link Twice} */
const FORWARDED = "by_writer_and_forwarded_and_part";
const encoder = new TextEncoder();

/** {@link Twice} */
type Batched = Extract<Doc<"receipts">, { entries: unknown }>;

interface Stored {
  readonly kind: "stored";
  readonly docs: readonly Batched[];
  readonly from: number;
  readonly through: number;
  readonly entries: readonly Receipt[];
}

/** {@link Retired} */
interface Open {
  readonly kind: "open";
  readonly from: number;
  readonly entries: readonly Receipt[];
}

type Filed = Stored | Open;

/** {@link Resend} {@link Retired} */
export class Receipts {
  #read: Stored | null = null;
  readonly #filed: Receipt[] = [];
  #bytes = 0;

  constructor(
    private readonly db: MutationCtx["db"],
    readonly writer: string,
    private readonly under?: number,
  ) {}

  static alone(this: void, writer: string, receipt: Receipt): Record<string, unknown> {
    return { writer, from: receipt.counter, through: receipt.counter, entries: [receipt] };
  }

  /** {@link Resend} */
  async find(counter: number, acked = -1): Promise<Receipt | null> {
    if (counter <= acked) return null;
    const filed = await this.#holding(counter);
    return filed?.entries[counter - filed.from] ?? null;
  }

  async #holding(counter: number): Promise<Filed | null> {
    const open = this.#filed[0];
    if (
      open !== undefined &&
      open.counter <= counter &&
      counter - open.counter < this.#filed.length
    )
      return { kind: "open", from: open.counter, entries: this.#filed };
    const read = this.#read;
    if (read !== null && read.from <= counter && counter - read.from < read.entries.length)
      return read;
    const first = Receipts.#batched(
      await this.db
        .query("receipts")
        .withIndex(INDEX, (q) => q.eq("writer", this.writer).gte("through", counter))
        .first(),
    );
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
            .take(doc.parts ?? 1)
            .then((docs) => docs.map((doc) => Receipts.#batched(doc)));
    const parts = docs.flatMap(({ entries }) => entries);
    const filed: Stored = {
      kind: "stored",
      docs,
      from: doc.from,
      through: doc.through,
      entries: docs.length === 1 ? doc.entries : [Receipts.#merged(parts)],
    };
    this.#read = filed;
    return filed;
  }

  async #slice(through: number, counter: number): Promise<Batched | null> {
    const last = Receipts.#batched(
      await this.db
        .query("receipts")
        .withIndex(INDEX, (q) =>
          q.eq("writer", this.writer).eq("through", through).lte("from", counter),
        )
        .order("desc")
        .first(),
    );
    if (last === null) return null;
    return Receipts.#batched(
      await this.db
        .query("receipts")
        .withIndex(INDEX, (q) =>
          q.eq("writer", this.writer).eq("through", through).eq("from", last.from),
        )
        .first(),
    );
  }

  /** {@link Twice} */
  static #batched(this: void, doc: Doc<"receipts">): Batched;
  static #batched(this: void, doc: Doc<"receipts"> | null): Batched | null;
  static #batched(this: void, doc: Doc<"receipts"> | null): Batched | null {
    if (doc === null || "entries" in doc) return doc;
    throw new ConvexError({
      code: "EMBEDDED_INVARIANT",
      message: "a forwarded call's receipt read as a batch's",
    });
  }

  /** {@link Twice} */
  static async forwarded(
    this: void,
    db: MutationCtx["db"],
    key: { writer: string; ready: number; forwarded: string },
    answered: { value: Value } | undefined,
  ): Promise<{ value: Value } | null> {
    const parts = await db
      .query("receipts")
      .withIndex(FORWARDED, (q) => q.eq("writer", key.writer).eq("forwarded", key.forwarded))
      .collect();
    if (parts.length > 0)
      return {
        value: jsonToConvex(JSON.parse(parts.map((part) => Receipts.#part(part).text).join(""))),
      };
    if (answered === undefined) return null;
    const text = JSON.stringify(convexToJson(answered.value));
    const room =
      LIMITS.documentBytes -
      DocumentSize.measure({ ...key, part: Number.MAX_SAFE_INTEGER, text: "" }, LIMITS.longestId);
    const scratch = new Uint8Array(room);
    let part = 0;
    let at = 0;
    while (part === 0 || at < text.length) {
      const { read } = encoder.encodeInto(text.slice(at, at + room), scratch);
      await db.insert("receipts", { ...key, part, text: text.slice(at, at + read) });
      at += read;
      part += 1;
    }
    return null;
  }

  /** {@link Twice} */
  static #part(this: void, doc: Doc<"receipts">): Extract<Doc<"receipts">, { text: string }> {
    if ("text" in doc) return doc;
    throw new ConvexError({
      code: "EMBEDDED_INVARIANT",
      message: "a batch's receipt read as a forwarded call's",
    });
  }

  async file(receipt: Receipt): Promise<void> {
    const bytes = DocumentSize.value(receipt);
    const last = this.#filed.at(-1);
    // docs/spec/runtime/limits/fields.yaml, Batch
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

  /** {@link Resend} */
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

  /** {@link Verdicts} {@link Resend} {@link Resent} */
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
      if (filed === null || !Receipts.#same(holding, filed)) {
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

  static #same(this: void, a: Filed, b: Filed): boolean {
    return a === b || (a.kind === "open" && b.kind === "open");
  }

  /** {@link Resend} */
  async #patch(filed: Filed, entries: Receipt[]): Promise<void> {
    if (filed.kind === "open") {
      this.#filed.splice(0);
      this.#bytes = 0;
      for (const entry of entries) await this.file(entry);
      return;
    }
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

  async #delete(filed: Stored): Promise<void> {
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

  /** {@link Resend} {@link Retired} */
  async refuse(counter: number, field: string): Promise<void> {
    const filed = await this.#holding(counter);
    const at = filed === null ? -1 : counter - filed.from;
    const entry = filed?.entries[at];
    if (filed === null || entry === undefined) return;
    const entries = [...filed.entries];
    entries[at] = { ...entry, fields: [...(entry.fields ?? []), { field }] };
    if (entries.length === 1 || filed.kind === "open") return await this.#patch(filed, entries);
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

  /** {@link Retired} {@link Reminted} */
  async retire(retired: number, acked: number): Promise<number> {
    // {@link Twice}
    const forwarded = await this.db
      .query("receipts")
      .withIndex(FORWARDS, (q) => q.eq("writer", this.writer).gte("ready", -1).lte("ready", acked))
      .first();
    if (forwarded !== null) await this.db.delete("receipts", forwarded._id);
    const first = Receipts.#batched(
      await this.db
        .query("receipts")
        .withIndex(INDEX, (q) => q.eq("writer", this.writer).gt("through", retired))
        .first(),
    );
    if (first === null || first.through > acked) return retired;
    const page =
      (first.parts ?? 1) === 1
        ? [first]
        : await this.db
            .query("receipts")
            .withIndex(INDEX, (q) =>
              q.eq("writer", this.writer).eq("through", first.through).eq("from", first.from),
            )
            .take(first.parts ?? 1);
    for (const { _id } of page) await this.db.delete("receipts", _id);
    return first.through;
  }

  /** {@link Retired} */
  static async collect(
    this: void,
    ctx: MutationCtx,
    writer: string,
    after: number,
    acked: number,
  ): Promise<number | undefined> {
    const meter = new Meter(ctx);
    const line = Meter.plus(Meter.STEP, Meter.LINE);
    // {@link Twice}
    for await (const { _id } of ctx.db
      .query("receipts")
      .withIndex(FORWARDS, (q) => q.eq("writer", writer).gte("ready", -1).lte("ready", acked))) {
      await ctx.db.delete("receipts", _id);
      if ((await meter.shortfall(line)) !== undefined) return after;
    }
    for await (const doc of ctx.db
      .query("receipts")
      .withIndex(INDEX, (q) => q.eq("writer", writer).gt("through", after).lte("through", acked))) {
      const { _id, through } = Receipts.#batched(doc);
      await ctx.db.delete("receipts", _id);
      if ((await meter.shortfall(line)) !== undefined) return through;
    }
    return undefined;
  }
}
