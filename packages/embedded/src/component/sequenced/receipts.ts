import { ConvexError, convexToJson, jsonToConvex, type Infer, type Value, v } from "convex/values";

import { type Skip, Skips } from "./skips";
import { hostedError, inadmissible } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { record } from "../../lib/record";
import { DocumentSize } from "../../lib/size";
import { type Bound, Walk } from "../walk";
import type { Doc, MutationCtx } from "../server";
import type { Fields, Patch } from "../chunked/store";
import type { ForwardOutcome } from "../../server/batch";
import {
  type Bare,
  type Committed,
  retiredForwardValidator,
  type HeldVerdicts,
  type Receipt,
  type RetireAt,
  type RetiredAmends,
  type RetiredForwards,
} from "./answers";
import { Paged } from "../../server/paged";
import type {
  Amended,
  Gap,
  Reminted,
  Resend,
  Retired,
  Slot,
} from "../../../../../docs/spec/mutations/admission.yaml";
import type { Resent } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Twice } from "../../../../../docs/spec/storage/outbox.md";
import type { Verdicts } from "../../../../../docs/spec/fields/merge.yaml";
import type { Flipped } from "../../../../../docs/spec/fields/log.yaml";

const FIELDS_BYTES = "fields".length + 1 + 2;
const BARE_BYTES = "bare".length + 1 + 2 + 2;
const BIRTHS_BYTES = "births".length + 1 + 2 + 2;
const CORRECTIONS_BYTES = "corrections".length + 1 + 2 + 2;
const PAGE_BYTES = 2;
/** {@link Reminted} */
const KEYED_BYTES = "keyed".length + 1 + 2 + 2;

const INDEX = "by_writer_and_through_and_from";
/** {@link Twice} */
const FORWARDS = "by_writer_and_ready";
/** {@link Twice} */
const FORWARDED = "by_writer_and_forwarded_and_part";
const encoder = new TextEncoder();
/** {@link Slot}; docs/spec/sync/push.yaml, Durable */
const SLOT = 2;
/** {@link Twice} */
const CHARACTER_BYTES = 4;

/** {@link Twice} */
type Batched = Extract<Doc<"receipts">, { entries: unknown }>;

/** {@link Slot} */
const WIDEST: RetireBounds & typeof Skips.WIDEST = {
  ...Skips.WIDEST,
  retireAt: { kind: "at", counter: Number.MAX_SAFE_INTEGER },
  retiredAmends: { kind: "past", counter: Number.MAX_SAFE_INTEGER, at: Number.MAX_SAFE_INTEGER },
  retiredForwards: {
    kind: "past",
    past: { ready: Number.MAX_SAFE_INTEGER, at: Number.MAX_SAFE_INTEGER },
  },
};

/** {@link Retired} */
export type RetireBounds = Pick<
  Fields<"admissions">,
  "retiredForwards" | "retiredAmends" | "retireAt"
>;

/** {@link Retired} */
const covered = v.object({ ready: v.number(), counter: v.number() });
export const collectionValidator = v.union(
  v.object({
    kind: v.literal("forwards"),
    after: v.number(),
    above: v.optional(covered),
    past: v.optional(retiredForwardValidator()),
  }),
  v.object({
    kind: v.literal("amends"),
    after: v.number(),
    covered: v.number(),
    above: v.optional(v.number()),
    past: v.optional(v.object({ counter: v.number(), at: v.number() })),
  }),
  v.object({
    kind: v.literal("receipts"),
    after: v.number(),
    covered,
    past: v.optional(v.object({ through: v.number(), from: v.number(), at: v.number() })),
  }),
);
export type Collection = Infer<typeof collectionValidator>;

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
  readonly entries: readonly Receipt[];
}

/** {@link Resend} */
interface Slotted {
  readonly kind: "slot";
  readonly entries: readonly Receipt[];
}

type Filed = Stored | Open | Slotted;

/** {@link Resend} {@link Retired} */
export class Receipts {
  #read: Stored | null = null;
  #filed: Receipt[] = [];
  readonly #paging: Receipt[] = [];
  #bytes = 0;
  #slot: readonly Receipt[];
  #moved = false;
  #paged: number | undefined;

  constructor(
    private readonly db: MutationCtx["db"],
    readonly writer: string,
    slot: readonly Receipt[] = [],
    private readonly under?: number,
  ) {
    this.#slot = slot;
  }

  /** {@link Resend} */
  static async open(
    this: void,
    db: MutationCtx["db"],
    writer: string,
  ): Promise<{ receipts: Receipts; row: Doc<"admissions"> | null }> {
    const row = await db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .unique();
    return { receipts: new Receipts(db, writer, row?.slot), row };
  }

  /** {@link Resend} {@link Slot} */
  async kept(row: Doc<"admissions"> | null, held: Patch<"admissions"> = {}): Promise<void> {
    const closed = await this.close(row === null ? null : { ...row, ...held }, row?.acked ?? -1);
    if (row !== null && (closed !== undefined || Object.keys(held).length > 0))
      await this.db.patch("admissions", row._id, { ...held, ...closed });
  }

  /** {@link Retired} */
  static #lower(this: void, at: RetireAt | undefined, counter: number): RetireAt | undefined {
    return at === undefined || (at.kind === "at" && at.counter <= counter)
      ? undefined
      : { kind: "at", counter };
  }

  static alone(this: void, writer: string, receipt: Receipt): Record<string, unknown> {
    return { writer, from: receipt.counter, through: receipt.counter, entries: [receipt] };
  }

  /** {@link Resend} */
  async find(counter: number, acked = -1): Promise<Receipt | null> {
    if (counter <= acked) return null;
    const filed = await this.#holding(counter);
    const receipt = filed === null ? undefined : filed.entries[Receipts.#at(filed, counter)];
    if (receipt === undefined) return null;
    const refused: { field: string }[] = [];
    let flipped: string | undefined;
    for (const amend of await this.db
      .query("amends")
      .withIndex("by_writer_and_counter", (q) => q.eq("writer", this.writer).eq("counter", counter))
      .collect()) {
      if (amend.kind === "refused") refused.push({ field: amend.field });
      else flipped = amend.code;
    }
    const fielded =
      refused.length === 0
        ? receipt
        : { ...receipt, fields: [...(receipt.fields ?? []), ...refused] };
    return flipped === undefined ? fielded : Receipts.#flipped(fielded, flipped);
  }

  /** {@link Amended}, {@link Flipped} */
  static #flipped(this: void, receipt: Receipt, code: string): Receipt {
    const limit = code === "EMBEDDED_INADMISSIBLE";
    const { effects: _, held, ...rest } = receipt;
    return {
      ...rest,
      outcome: limit ? "limitExceeded" : "rejected",
      error: limit
        ? { code, refusal: "limitExceeded", reason: "its fold refused it" }
        : { code: "EMBEDDED_REJECTED", reason: `its fold refused it ${code}` },
      held: { each: "x".repeat(held?.each.length ?? 0), code },
    };
  }

  /** {@link Gap} */
  static #at(this: void, filed: Filed, counter: number): number {
    return filed.kind === "stored"
      ? counter - filed.from
      : filed.entries.findIndex((entry) => entry.counter === counter);
  }

  async #holding(counter: number): Promise<Filed | null> {
    const open: Open = { kind: "open", entries: this.#filed };
    if (Receipts.#at(open, counter) >= 0) return open;
    const slot: Slotted = { kind: "slot", entries: this.#slot };
    if (Receipts.#at(slot, counter) >= 0) return slot;
    const read = this.#read;
    if (read !== null && read.from <= counter && counter - read.from < read.entries.length)
      return read;
    const first = await this.#first((q) => q.eq("writer", this.writer).gte("through", counter));
    const doc =
      first === null || first.from > counter || counter - first.from < first.entries.length
        ? first
        : await this.#slice(first.through, counter);
    if (doc === null || doc.from > counter) {
      this.#read = null;
      return null;
    }
    const docs = await this.#parted(doc);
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

  async #first(bound: Bound<"receipts", typeof INDEX>): Promise<Batched | null> {
    return Receipts.#batched(await this.db.query("receipts").withIndex(INDEX, bound).first());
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

  /** {@link Resend} */
  async #parted(doc: Batched): Promise<Batched[]> {
    if ((doc.parts ?? 1) === 1) return [doc];
    const docs = await this.db
      .query("receipts")
      .withIndex(INDEX, (q) =>
        q.eq("writer", this.writer).eq("through", doc.through).eq("from", doc.from),
      )
      .take(doc.parts ?? 1);
    return docs.map((part) => Receipts.#batched(part));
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

  static #forwarded(this: void, doc: Doc<"receipts">): Exclude<Doc<"receipts">, Batched> {
    if (!("entries" in doc)) return doc;
    throw new ConvexError({
      code: "EMBEDDED_INVARIANT",
      message: "a batch's receipt read as a forwarded call's",
    });
  }

  /** {@link Twice} */
  static async told(
    this: void,
    db: MutationCtx["db"],
    row: Doc<"admissions"> | null,
    { writer, forwarded, next }: { writer: string; forwarded: string; next: number | undefined },
  ): Promise<ForwardOutcome | "reclaimed" | undefined> {
    const parts = await db
      .query("receipts")
      .withIndex(FORWARDED, (q) => q.eq("writer", writer).eq("forwarded", forwarded))
      .collect();
    if (parts.length > 0) return Receipts.#outcome(parts.map((part) => Receipts.#forwarded(part)));
    // docs/spec/storage/outbox.md, Late
    if (row?.ended !== undefined || (next !== undefined && next <= (row?.acked ?? -1)))
      return "reclaimed";
    return undefined;
  }

  /** {@link Twice} */
  static written(this: void, outcome: ForwardOutcome): { text: string } | { refusal: string } {
    const written = (kept: Value) => JSON.stringify(convexToJson(kept));
    return "value" in outcome
      ? { text: written(outcome.value) }
      : { refusal: written(outcome.refused) };
  }

  /** {@link Twice} */
  static async keep(
    this: void,
    db: MutationCtx["db"],
    row: Doc<"admissions"> | null,
    { writer, forwarded }: { writer: string; forwarded: string },
    outcome: ForwardOutcome,
  ): Promise<void> {
    const key = { writer, ready: (row?.readyThrough ?? -1) + 1, forwarded };
    const written = Receipts.written(outcome);
    const text = "text" in written ? written.text : written.refusal;
    const kept = (part: number, slice: string) => ({
      ...key,
      part,
      ...("text" in written ? { text: slice } : { refusal: slice }),
    });
    const bare = DocumentSize.measure(kept(Number.MAX_SAFE_INTEGER, ""), LIMITS.longestId);
    const refused = DocumentSize.refusal(bare + CHARACTER_BYTES);
    if (refused !== undefined) throw inadmissible("limitExceeded", refused);
    const room = LIMITS.documentBytes - bare;
    const scratch = new Uint8Array(room);
    let part = 0;
    let at = 0;
    while (part === 0 || at < text.length) {
      const { read } = encoder.encodeInto(text.slice(at, at + room), scratch);
      await db.insert("receipts", kept(part, text.slice(at, at + read)));
      at += read;
      part += 1;
    }
    const retireAt = row === null ? undefined : Receipts.#lower(row.retireAt, key.ready);
    if (row !== null && retireAt !== undefined) await db.patch("admissions", row._id, { retireAt });
  }

  /** {@link Twice} */
  static #outcome(this: void, parts: readonly Exclude<Doc<"receipts">, Batched>[]): ForwardOutcome {
    const text = parts.map((part) => ("text" in part ? part.text : part.refusal)).join("");
    const kept = jsonToConvex(JSON.parse(text));
    if (parts.every((part) => "text" in part)) return { value: kept };
    const refused = record(kept);
    if (typeof refused?.message !== "string")
      throw hostedError("EMBEDDED_INVARIANT", "a forwarded call's refusal holds no message");
    return { refused: { ...refused, message: refused.message } };
  }

  file(receipt: Receipt): void {
    this.#filed.push(receipt);
  }

  /** {@link Slot} {@link Retired} */
  async close(
    row: Fields<"admissions"> | null,
    acked: number,
  ): Promise<{ slot: Receipt[] | undefined; retireAt?: RetireAt } | undefined> {
    if (
      this.#filed.length === 0 &&
      !this.#moved &&
      (row === null ||
        DocumentSize.measure({ ...row, ...WIDEST }, LIMITS.longestId) <= LIMITS.documentBytes)
    )
      return undefined;
    const held = [...this.#slot, ...this.#filed].filter(({ counter }) => counter > acked);
    const fitted = row === null ? null : { ...row, ...WIDEST };
    let at = row === null ? held.length : Math.max(0, held.length - SLOT);
    let bytes =
      row === null
        ? 0
        : DocumentSize.measure({ ...fitted, slot: held.slice(at) }, LIMITS.longestId);
    while (at < held.length && bytes > LIMITS.documentBytes) {
      bytes -= DocumentSize.value(held[at]);
      at += 1;
    }
    if (
      row !== null &&
      at < held.length &&
      DocumentSize.measure({ ...fitted, slot: held.slice(at) }, LIMITS.longestId) >
        LIMITS.documentBytes
    )
      throw hostedError("EMBEDDED_INVARIANT", "an admission row's slot outgrew its measure");
    for (const receipt of held.slice(0, at)) await this.#page(receipt);
    await this.#flush();
    this.#filed = [];
    this.#slot = held.slice(at);
    this.#moved = false;
    const paged = this.#paged;
    this.#paged = undefined;
    const retireAt = paged === undefined ? undefined : Receipts.#lower(row?.retireAt, paged);
    return {
      slot: this.#slot.length === 0 ? undefined : [...this.#slot],
      ...(retireAt === undefined ? {} : { retireAt }),
    };
  }

  async #page(receipt: Receipt): Promise<void> {
    const bytes = DocumentSize.value(receipt);
    const last = this.#paging.at(-1);
    // docs/spec/runtime/limits/fields.yaml, Batch
    if (
      last !== undefined &&
      (last.counter + 1 !== receipt.counter ||
        this.#paging.length === LIMITS.arrayItems ||
        this.#bytes + bytes > LIMITS.documentBytes)
    )
      await this.#flush();
    if (this.#paging.length === 0)
      this.#bytes = DocumentSize.measure(
        { writer: this.writer, from: receipt.counter, through: receipt.counter, entries: [] },
        LIMITS.longestId,
      );
    this.#paging.push(receipt);
    this.#bytes += bytes;
  }

  async #flush(): Promise<void> {
    await this.#insert(this.#paging.splice(0), this.under);
  }

  async #insert(entries: Receipt[], under?: number): Promise<void> {
    const first = entries[0];
    const last = entries.at(-1);
    if (first === undefined || last === undefined) return;
    const through = under ?? last.counter;
    this.#paged = Math.min(this.#paged ?? through, through);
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
    const {
      effects,
      error,
      fields = [],
      bare: paged = [],
      births: born = [],
      held,
      keyed: rows,
      ...head
    } = receipt;
    const bare = Paged.decode(paged);
    const births = Paged.decode(born);
    const keyed = Paged.decode(rows ?? []);
    let row = 0;
    let sliced = 0;
    const corrections = Paged.decode(held?.corrections ?? []);
    const parts: Receipt[] = [];
    let inserts = effects?.inserts ?? "";
    let each = held?.each ?? "";
    let field = 0;
    let answered = 0;
    let birth = 0;
    let correction = 0;
    while (
      parts.length === 0 ||
      inserts.length + each.length > 0 ||
      field < fields.length ||
      answered < bare.length ||
      birth < births.length ||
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
        LIMITS.documentBytes -
        DocumentSize.measure(
          {
            ...Receipts.alone(writer, part),
            ...(first ? { parts: Number.MAX_SAFE_INTEGER } : {}),
          },
          LIMITS.longestId,
        );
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
      const unstarted = Receipts.#fit(bare, answered, BARE_BYTES, left);
      [answered, left] = [unstarted.at, unstarted.left];
      if (unstarted.taken.length > 0) part.bare = Paged.encode(unstarted.taken);
      const inserted = Receipts.#fit(births, birth, BIRTHS_BYTES, left);
      [birth, left] = [inserted.at, inserted.left];
      if (inserted.taken.length > 0) part.births = Paged.encode(inserted.taken);
      if (part.held !== undefined) {
        const corrected = Receipts.#fit(corrections, correction, CORRECTIONS_BYTES, left);
        [correction, left] = [corrected.at, corrected.left];
        if (corrected.taken.length > 0) part.held.corrections = Paged.encode(corrected.taken);
      }
      const slices: (typeof keyed)[number][] = [];
      for (; row < keyed.length;) {
        const item = keyed[row] ?? Receipts.#unfit();
        const whole = { ...item, row: item.row.slice(sliced) };
        const { more: _, ...rest } = whole;
        const bytes = DocumentSize.value(rest) + Receipts.#added(slices.length, KEYED_BYTES);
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
    const births = parts.flatMap((part) => Paged.decode(part.births ?? []));
    const corrections = parts.flatMap((part) => Paged.decode(part.held?.corrections ?? []));
    const keyed = parts.flatMap((part) => Paged.decode(part.keyed ?? []));
    const { fields: _, bare: __, births: ___, keyed: ____, ...head } = first;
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
      ...(births.length === 0 ? {} : { births: Paged.encode(births) }),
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

  static #fit<T extends Value>(
    this: void,
    items: readonly T[],
    from: number,
    head: number,
    room: number,
  ): { taken: T[]; at: number; left: number } {
    const taken: T[] = [];
    let [at, left] = [from, room];
    for (; at < items.length; at += 1) {
      const item = items[at] ?? Receipts.#unfit();
      const bytes = DocumentSize.value(item) + Receipts.#added(taken.length, head);
      if (bytes > left) break;
      left -= bytes;
      taken.push(item);
    }
    return { taken, at, left };
  }

  static #added(this: void, count: number, head: number): number {
    return count === 0 ? head : count % LIMITS.arrayItems === 0 ? PAGE_BYTES : 0;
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
      const at = Receipts.#at(holding, counter);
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
    return a === b || (a.kind !== "stored" && a.kind === b.kind);
  }

  /** {@link Resend} */
  async #patch(filed: Filed, entries: Receipt[]): Promise<void> {
    if (filed.kind === "open") {
      this.#filed = entries;
      return;
    }
    if (filed.kind === "slot") {
      this.#slot = entries;
      this.#moved = true;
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
    const packed = new Receipts(this.db, this.writer, undefined, filed.through);
    for (const entry of entries) await packed.#page(entry);
    await packed.#flush();
  }

  async #delete(filed: Stored): Promise<void> {
    for (const { _id } of filed.docs) await this.db.delete("receipts", _id);
    this.#read = null;
  }

  /** {@link Retired} {@link Reminted} */
  async retire(
    retired: number,
    acked: number,
    row: RetireBounds,
    amendable: Skip,
  ): Promise<{ through: number; owed: boolean; bounds: RetireBounds }> {
    // {@link Amended}, {@link Marked}
    const [amend, amended] = Receipts.#amendless(row.retiredAmends, amendable)
      ? []
      : await Walk.take(
          this.db,
          "amends",
          "by_writer_and_counter",
          Receipts.#amends(this.writer, row.retiredAmends, acked),
          2,
        );
    if (amend !== undefined) await this.db.delete("amends", amend._id);
    const retiredAmends: RetiredAmends =
      amend === undefined || amended === undefined
        ? { kind: "above", counter: acked }
        : { kind: "past", counter: amend.counter, at: amend._creationTime };
    const at = row.retireAt;
    if (at !== undefined && (at.kind === "none" || at.counter > acked))
      return { through: retired, owed: amended !== undefined, bounds: { retiredAmends } };
    // {@link Twice}
    const [head, after] = await Walk.take(
      this.db,
      "receipts",
      FORWARDS,
      Receipts.#forwards(this.writer, row.retiredForwards, undefined),
      2,
    );
    const forwarded =
      head !== undefined && Receipts.#forwarded(head).ready <= acked ? head : undefined;
    const next = forwarded === undefined ? head : after;
    const ready = next === undefined ? undefined : Receipts.#forwarded(next).ready;
    const owed = ready !== undefined && ready <= acked;
    if (forwarded !== undefined) await this.db.delete("receipts", forwarded._id);
    const retiredForwards: RetiredForwards =
      forwarded === undefined || !owed
        ? { kind: "above", ready: acked }
        : { kind: "past", past: Receipts.#retired(forwarded) };
    const first = await this.#first((q) => q.eq("writer", this.writer).gt("through", retired));
    const parted = first !== null && first.through <= acked;
    if (first !== null && parted)
      for (const { _id } of await this.#parted(first)) await this.db.delete("receipts", _id);
    const page = first === null ? undefined : parted ? first.through + 1 : first.through;
    const lowest = ready === undefined ? page : page === undefined ? ready : Math.min(ready, page);
    return {
      through: first !== null && parted ? first.through : retired,
      owed: owed || amended !== undefined,
      bounds: {
        retiredAmends,
        retiredForwards,
        retireAt: lowest === undefined ? { kind: "none" } : { kind: "at", counter: lowest },
      },
    };
  }

  /** {@link Marked} */
  static #amendless(this: void, retired: RetiredAmends | undefined, amendable: Skip): boolean {
    return (
      amendable.kind === "none" ||
      (retired?.kind === "above" && retired.counter >= amendable.counter)
    );
  }

  /** {@link Amended} */
  static #amends(
    this: void,
    writer: string,
    from: RetiredAmends | undefined,
    acked: number,
  ): Bound<"amends", "by_writer_and_counter">[] {
    const rest: Bound<"amends", "by_writer_and_counter"> = (q) =>
      (from === undefined
        ? q.eq("writer", writer)
        : q.eq("writer", writer).gt("counter", from.counter)
      ).lte("counter", acked);
    if (from?.kind === "above" && from.counter >= acked) return [];
    if (from?.kind !== "past") return [rest];
    return [
      (q) => q.eq("writer", writer).eq("counter", from.counter).gt("_creationTime", from.at),
      rest,
    ];
  }

  /** {@link Amended} */
  static #later(
    this: void,
    a: RetiredAmends | undefined,
    b: RetiredAmends | undefined,
  ): RetiredAmends | undefined {
    if (a === undefined || b === undefined) return a ?? b;
    if (a.counter !== b.counter) return a.counter > b.counter ? a : b;
    if (a.kind === "above") return a;
    if (b.kind === "above") return b;
    return a.at >= b.at ? a : b;
  }

  /** {@link Amended} */
  static amended(
    this: void,
    at: Collection,
    next: Collection | undefined,
    row: { readonly acked?: number; readonly retiredAmends?: RetiredAmends },
  ): RetiredAmends | undefined {
    if (at.kind === "receipts" || (next?.kind === "forwards" && next.past !== undefined))
      return undefined;
    const reached: RetiredAmends =
      next?.kind === "amends" && next.past !== undefined
        ? { kind: "past", counter: next.past.counter, at: next.past.at }
        : { kind: "above", counter: row.acked ?? -1 };
    const bound = row.retiredAmends;
    return Receipts.#later(bound, reached) === bound ? undefined : reached;
  }

  /** {@link Twice} */
  static #retired(
    this: void,
    doc: Doc<"receipts">,
  ): Infer<ReturnType<typeof retiredForwardValidator>> {
    return { ready: Receipts.#forwarded(doc).ready, at: doc._creationTime };
  }

  /** {@link Twice} */
  static #further(
    this: void,
    a: RetiredForwards | undefined,
    b: RetiredForwards | undefined,
  ): RetiredForwards | undefined {
    if (a === undefined || b === undefined) return a ?? b;
    const [ready, other] = [Receipts.#ready(a), Receipts.#ready(b)];
    if (ready !== other) return ready > other ? a : b;
    if (a.kind === "above") return a;
    if (b.kind === "above") return b;
    return a.past.at >= b.past.at ? a : b;
  }

  /** {@link Twice} */
  static #floor(
    this: void,
    bound: RetiredForwards | undefined,
    above: number | undefined,
  ): RetiredForwards | undefined {
    if (above === undefined || (bound !== undefined && Receipts.#ready(bound) > above))
      return bound;
    return { kind: "above", ready: Math.max(above, bound?.kind === "above" ? bound.ready : -1) };
  }

  /** {@link Twice} */
  static #beyond(
    this: void,
    past: Infer<ReturnType<typeof retiredForwardValidator>>,
    bound: RetiredForwards | undefined,
  ): boolean {
    if (bound === undefined) return true;
    if (bound.kind === "above") return past.ready > bound.ready;
    const was = bound.past;
    return past.ready !== was.ready ? past.ready > was.ready : past.at > was.at;
  }

  static #ready(this: void, bound: RetiredForwards): number {
    return bound.kind === "past" ? bound.past.ready : bound.ready;
  }

  /** {@link Twice} */
  static progressed(
    this: void,
    at: Collection,
    next: Collection | undefined,
    row: {
      readonly acked?: number;
      readonly retiredForwards?: RetiredForwards;
    },
  ): RetiredForwards | undefined {
    if (at.kind !== "forwards") return undefined;
    const bound = row.retiredForwards;
    if (next?.kind === "forwards" && next.past !== undefined) {
      const { past } = next;
      return Receipts.#beyond(past, bound) ? { kind: "past", past } : undefined;
    }
    const above = row.acked ?? -1;
    return bound === undefined ||
      above > Receipts.#ready(bound) ||
      (bound.kind === "past" && above === bound.past.ready)
      ? { kind: "above", ready: above }
      : undefined;
  }

  /** {@link Retired} */
  static retired(
    this: void,
    next: Collection | undefined,
    row: { readonly acked?: number; readonly retiredThrough?: number },
  ): number | undefined {
    const ended =
      next === undefined ||
      (next.kind === "forwards" && next.above !== undefined && next.past === undefined);
    const reached = ended
      ? (row.acked ?? -1)
      : next.kind === "receipts" && next.past !== undefined
        ? next.past.through - 1
        : undefined;
    return reached !== undefined && reached > (row.retiredThrough ?? -1) ? reached : undefined;
  }

  /** {@link Twice} */
  static #forwards(
    this: void,
    writer: string,
    from: RetiredForwards | undefined,
    acked: number | undefined,
  ): Bound<"receipts", typeof FORWARDS>[] {
    const below = from?.kind === "past" ? from.past.ready : from?.ready;
    if (from?.kind === "above" && acked !== undefined && from.ready >= acked) return [];
    const rest: Bound<"receipts", typeof FORWARDS> = (q) => {
      const started =
        below === undefined
          ? q.eq("writer", writer).gte("ready", -1)
          : q.eq("writer", writer).gt("ready", below);
      return acked === undefined ? started : started.lte("ready", acked);
    };
    if (from?.kind !== "past") return [rest];
    const { past } = from;
    return [
      (q) => q.eq("writer", writer).eq("ready", past.ready).gt("_creationTime", past.at),
      rest,
    ];
  }

  /** {@link Retired} */
  static async collect(
    this: void,
    ctx: MutationCtx,
    writer: string,
    at: Collection,
    acked: number,
    bound: RetiredForwards | undefined,
    below: RetiredAmends | undefined,
    retired = -1,
  ): Promise<Collection | undefined> {
    const walk = new Walk(ctx);
    const { after } = at;
    const ready =
      at.kind === "forwards" ? acked : at.kind === "amends" ? at.covered : at.covered.ready;
    const counter = at.kind === "receipts" ? at.covered.counter : acked;
    // {@link Twice}
    if (at.kind === "forwards") {
      const { past, above } = at;
      const stopped = await walk.delete(
        "receipts",
        walk.ranges(
          "receipts",
          FORWARDS,
          Receipts.#forwards(
            writer,
            Receipts.#further(
              past === undefined ? undefined : { kind: "past", past },
              Receipts.#floor(bound, above?.ready),
            ),
            acked,
          ),
        ),
        (doc): Collection => ({
          kind: "forwards",
          after,
          ...(above === undefined ? {} : { above }),
          past: Receipts.#retired(doc),
        }),
      );
      if (stopped !== undefined) return stopped;
    }
    // {@link Amended}
    if (at.kind !== "receipts") {
      const above = at.kind === "forwards" ? at.above?.counter : at.above;
      const past = at.kind === "amends" ? at.past : undefined;
      const from = Receipts.#later(
        Receipts.#later(
          past === undefined ? undefined : { kind: "past", ...past },
          above === undefined ? undefined : { kind: "above", counter: above },
        ),
        below,
      );
      const stopped = await walk.delete(
        "amends",
        walk.ranges("amends", "by_writer_and_counter", Receipts.#amends(writer, from, acked)),
        (doc): Collection => ({
          kind: "amends",
          after,
          covered: ready,
          ...(above === undefined ? {} : { above }),
          past: { counter: doc.counter, at: doc._creationTime },
        }),
      );
      if (stopped !== undefined) return stopped;
    }
    const paused = at.kind === "receipts" ? at.past : undefined;
    const past = paused !== undefined && paused.through > retired ? paused : undefined;
    const stopped = await walk.delete(
      "receipts",
      Receipts.batches(
        walk,
        writer,
        past && { through: past.through, from: past.from, created: past.at },
        (q) =>
          q
            .eq("writer", writer)
            .gt("through", past === undefined ? Math.max(after, retired) : past.through)
            .lte("through", acked),
      ),
      (doc): Collection => {
        const { through, from, _creationTime } = Receipts.#batched(doc);
        return {
          kind: "receipts",
          after,
          covered: { ready, counter },
          past: { through, from, at: _creationTime },
        };
      },
    );
    if (stopped !== undefined) return stopped;
    return acked > ready
      ? { kind: "forwards", after: acked, above: { ready, counter } }
      : undefined;
  }

  /** {@link Retired} */
  static batches(
    this: void,
    walk: Walk,
    writer: string,
    past:
      | { readonly through?: number; readonly from?: number; readonly created: number }
      | undefined,
    rest: Bound<"receipts", typeof INDEX>,
  ): AsyncIterable<Doc<"receipts">> {
    return walk.ranges("receipts", INDEX, [
      past &&
        ((q) =>
          q
            .eq("writer", writer)
            .eq("through", past.through)
            .eq("from", past.from)
            .gt("_creationTime", past.created)),
      past && ((q) => q.eq("writer", writer).eq("through", past.through).gt("from", past.from)),
      rest,
    ]);
  }
}
