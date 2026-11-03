import { convexToJson, type JSONValue, jsonToConvex, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { BUDGET } from "../sequence/v2/store";
import { Meter } from "./meter";
import { decodeRoots } from "../sequence/v2/roots";
import type { Kind } from "../sequence/schema";
import { Values } from "../sequence/values";
import type { Planned } from "./plan";
import type { Doc, Id, MutationCtx } from "./server";
import { Bytes } from "./sequenced/bytes";
import type { Head } from "./sequenced/fields";
import { Hosted } from "./sequenced/hosted";
import { Rendered } from "./sequenced/rendered";
import type { Place } from "./sequenced/shown";
import { Rope } from "./sequenced/rope";
import type { Handles, Searched } from "./sequenced/handles";
import { Secret } from "./sequenced/secret";
import { Segments } from "./sequenced/segments";
import { type Count, Store } from "./sequenced/store";
import { Texts } from "./sequenced/texts";
import { Writes } from "./sequenced/writes";
import { Slice } from "./slice";
import type {
  Cost,
  Frozen,
  Kept as KeptLaw,
  Restored,
  Unplaced,
  Work,
} from "../../../../docs/spec/sync/reset.md";

/**
 * UTF-16 units a part holds: at most three UTF-8 bytes each, so a part and its row's place stay
 * inside a document.
 */
const PART = Math.floor(LIMITS.documentBytes / 4);

export type Working =
  | { readonly step: "keep"; readonly head: Doc<"heads"> }
  | { readonly step: "plan"; readonly header: Header }
  | { readonly step: "start" }
  | { readonly step: "create" | "place"; readonly write: Write; readonly searched: boolean };

/** Microseconds of Convex's execution per unit, fitted to the reset check's slices. */
const RATE = {
  kept: 460,
  start: 500,
  create: 1700,
  write: 1900,
  keptByte: 0.033,
  plannedByte: 0.078,
  placedByte: 0.08,
  entry: 0.4,
};

/** A kept value's first row, which names its field and row, and its refusal once unplaced. */
export type Header = Doc<"kept">;

/** A value a head renders, and the rows read for it, which its keep deletes ({@link KeptLaw}). */
export interface Rendering {
  readonly value: Value;
  readonly rows: readonly Id<"orderPages" | "viewPages" | "ids" | "rendered">[];
}

export interface Shared {
  readonly secret: Doc<"keys"> | null;
}

/** A write of a kept value's plan, as its row holds it. */
export type Plans = Doc<"plans">;

export type Write = Omit<Plans, "_id" | "_creationTime"> & { readonly _id?: Plans["_id"] };

/**
 * The collaborative values a reset carries across the state it clears ({@link KeptLaw},
 * {@link Frozen}): each started field's value as its head renders it, Convex JSON in parts after a
 * header naming its row, written before its head goes, and placed again once nothing the older
 * contract wrote is left ({@link Restored}) by the writes its plan holds, or kept, refused, when
 * none places it ({@link Unplaced}).
 */
export class Kept {
  readonly #writes: Writes;

  constructor(private readonly ctx: MutationCtx) {
    this.#writes = new Writes(ctx.db);
  }

  /** {@link Cost} */
  static reading(this: void, header: Header): Partial<Usage> {
    const parts = Kept.#parts(header.bytes ?? LIMITS.documentBytes);
    return {
      databaseQueries: 1,
      documentsRead: parts,
      bytesRead: (header.bytes ?? LIMITS.documentBytes) + parts * Kept.#part(header.ref),
    };
  }

  /** {@link Cost}: each row deleted, found by its `ref` unless its `rows` were read. */
  static dropping(this: void, header: Header | null, rows?: readonly unknown[]): Partial<Usage> {
    if (header === null) return {};
    const parts = Kept.#parts(header.bytes ?? LIMITS.documentBytes);
    const bytes =
      Store.size(header) + (header.bytes ?? LIMITS.documentBytes) + parts * Kept.#part(header.ref);
    const found = rows === undefined ? 2 : 1;
    return {
      databaseQueries: parts + found,
      documentsRead: found * (parts + 1),
      bytesRead: found * bytes,
      documentsWritten: parts + 1,
    };
  }

  static keeping(
    this: void,
    head: Doc<"heads">,
    header: Header | null,
  ): Partial<Usage> | undefined {
    const gone = Meter.plus(Slice.again(Store.size(head)), { documentsWritten: 1 });
    if (head.table === undefined || header?.tried === "") return gone;
    const text = Texts.of(head.kind);
    const shown = text === "rich" ? head.stored : head.shown;
    if (shown === undefined) return undefined;
    const taken = {
      databaseQueries: shown.rows,
      documentsRead: shown.rows,
      bytesRead: shown.bytes,
      documentsWritten: shown.rows,
    };
    const json = text === undefined ? shown.bytes : 6 * shown.bytes + 2;
    const parts = Kept.#parts(json);
    const writer = new Hosted(head.field, undefined).writer.hex;
    const written = Meter.plus(Meter.plus(Kept.#header(head), Kept.#admission(writer)), {
      documentsWritten: parts,
      bytesWritten: json + parts * Kept.#part(head.field),
    });
    return Meter.plus(
      Meter.plus(Kept.#read(shown, text), Meter.plus(written, taken)),
      Meter.plus(Kept.dropping(header), gone),
    );
  }

  static writing(this: void, ref: string, writes: readonly Planned[]): Partial<Usage> {
    const row = Store.size({
      ref,
      write: 0,
      changes: new ArrayBuffer(0),
      clock: 0,
      minted: 0,
      entries: 0,
      rendered: 0,
      edits: 0,
      levels: 0,
      height: 0,
    });
    return {
      documentsWritten: writes.length,
      bytesWritten: writes.reduce((sum, { changes }) => sum + row + changes.length, 0),
    };
  }

  static placing(
    this: void,
    header: Header,
    head: Head | null,
    write: Write,
    searched: boolean,
    shared: Shared | undefined,
    manifest: Partial<Usage>,
  ): Partial<Usage> | undefined {
    const stored = head === null ? Kept.#none : head.stored;
    const { table, rowId, name } = header;
    if (stored === undefined || table === undefined || rowId === undefined || name === undefined)
      return undefined;
    const changes = write.changes.byteLength;
    const writer = new Hosted(header.ref, undefined).writer.hex;
    const added = 3 * changes + write.entries;
    const levels = Kept.#TREES * write.height + write.levels;
    const splices = write.rendered > 0 ? write.edits : 0;
    const place = { table, rowId, field: name };
    const rope = Rope.grown(place, header.ref, write.rendered, splices, head?.shown?.rows ?? 0);
    const rewritten = splices > 0 ? (head?.shown ?? stored) : Kept.#none;
    const read = {
      databaseQueries: Segments.LEVELS * stored.rows + rope.queries + rewritten.rows + 4,
      documentsRead: stored.rows + Math.ceil(changes / BUDGET) + rope.queries + rewritten.rows,
      bytesRead:
        stored.bytes +
        rewritten.bytes +
        changes +
        Store.size({ field: header.ref, floor: 0 }) +
        Kept.#ancestry(writer),
    };
    const held = write._id === undefined ? 0 : 1;
    const plan = held === 0 ? {} : Slice.again(Store.size(write));
    const written = {
      documentsWritten:
        stored.rows +
        Math.ceil(added / BUDGET) +
        Kept.#TREES +
        Segments.LEVELS +
        Math.ceil(stored.rows / Store.CHUNK) +
        rope.rows +
        levels +
        2 +
        held,
      bytesWritten:
        stored.bytes +
        added +
        (Math.ceil(added / BUDGET) + Kept.#TREES + Segments.LEVELS + levels) *
          Kept.#opened(header.ref) +
        rope.bytes +
        held * Store.size(write) +
        stored.rows * DocumentSize.id(LIMITS.longestId) +
        Store.size({ table: "", rowId: "", start: "", ref: header.ref }),
    };
    const value = header.bytes ?? LIMITS.documentBytes;
    const mark = Store.size({
      field: header.ref,
      ts: 0,
      snap: 0,
      version: "x".repeat(LIMITS.longestId),
    });
    const search = searched
      ? Meter.plus(Meter.CALL, {
          databaseQueries: 2,
          documentsRead: 2,
          bytesRead: value + mark,
          documentsWritten: 4,
          bytesWritten: 2 * value + 2 * mark,
        })
      : {};
    const moved = Meter.plus(
      head === null
        ? Meter.plus(Kept.#started(header, write.entries), Kept.#secret(shared))
        : Kept.#head(head, write.entries),
      head === null || head.seq === 0 ? manifest : {},
    );
    return Meter.plus(
      Meter.plus(Meter.plus(read, written), Meter.plus(moved, Kept.#admission(writer))),
      Meter.plus(search, plan),
    );
  }

  static readonly #none = { rows: 0, bytes: 0 };

  static #started(this: void, header: Header, entries: number): Partial<Usage> {
    const row = Store.size(header) + BUDGET;
    return { documentsWritten: 2, bytesWritten: 2 * row + entries };
  }

  /** {@link Work} */
  static work(this: void, of: Working): number {
    switch (of.step) {
      case "keep": {
        const { head } = of;
        const shown = Texts.of(head.kind) === "rich" ? head.stored : head.shown;
        return (
          RATE.kept +
          RATE.keptByte * (shown?.bytes ?? LIMITS.documentBytes) +
          Slice.ROW * (shown?.rows ?? 0)
        );
      }
      case "plan":
        return RATE.plannedByte * (of.header.bytes ?? LIMITS.documentBytes);
      case "start":
        return RATE.start;
      case "create":
      case "place": {
        const { write } = of;
        return (
          (of.step === "create" ? RATE.create : RATE.write) +
          Kept.placed(write.changes.byteLength, write.rendered, write.entries) +
          (of.searched ? Slice.CALL : 0)
        );
      }
    }
  }

  /** {@link Work}: a write's own, past what every write takes, by what its plan counts. */
  static placed(this: void, changes: number, rendered: number, entries: number): number {
    return RATE.placedByte * (changes + rendered) + RATE.entry * entries;
  }

  /** {@link Work}: the most {@link placed} a write of more than one scalar or item takes. */
  static readonly ROOM = Slice.WORK - Math.max(RATE.create, RATE.write) - Slice.CALL;

  static #parts(this: void, bytes: number): number {
    return Math.ceil(bytes / (PART - 1));
  }

  static #part(this: void, ref: string): number {
    return Store.size({ ref, part: 0, json: "" });
  }

  static #header(this: void, head: Doc<"heads">): Partial<Usage> {
    const { table, rowId, name } = head;
    const row = { ref: head.field, part: 0, json: "", table, rowId, name, bytes: 0, clock: 0 };
    return { documentsWritten: 1, bytesWritten: Store.size({ ...row, tried: "" }) };
  }

  static #admission(this: void, writer: string): Partial<Usage> {
    const bytes = Store.size({ writer, readyThrough: 0, clock: 0, acked: 0, released: 0 });
    return {
      databaseQueries: 1,
      documentsRead: 1,
      bytesRead: bytes,
      documentsWritten: 1,
      bytesWritten: bytes,
    };
  }

  static #ancestry(this: void, writer: string): number {
    const id = new ArrayBuffer(writer.length / 2);
    return Store.size({ root: writer, writer: id, hex: writer, prior: id });
  }

  /** One per `Tree` in sequence/v2/store.ts. */
  static readonly #TREES = 5;

  /** The fields Convex adds to every row, which a read counts. */
  static readonly #system = { _id: "x".repeat(LIMITS.longestId), _creationTime: 0 };

  static #opened(this: void, ref: string): number {
    const key = "x".repeat(LIMITS.longestId);
    return Store.size({ ...Kept.#system, field: ref, key, data: new ArrayBuffer(0), seq: 0 });
  }

  static #head(this: void, head: Head, entries: number): Partial<Usage> {
    const bytes = Store.size(head) + entries;
    return Meter.plus(Slice.again(Store.size(head)), {
      documentsWritten: 2,
      bytesWritten: 2 * bytes,
    });
  }

  /** The secret row a start reads, or none once this slice's first start made sure of it. */
  async shared(): Promise<Shared | undefined> {
    if (this.#writes.shared) return undefined;
    const db = this.ctx.db;
    return { secret: await db.query("keys").first() };
  }

  static starting(
    this: void,
    header: Header,
    shared: Shared | undefined,
    manifest: Partial<Usage>,
  ): Partial<Usage> {
    const own = 3 * (Store.size(header) + BUDGET);
    const pages = Kept.#TREES + Segments.LEVELS;
    const started = { documentsWritten: 5 + pages, bytesWritten: own + pages * BUDGET };
    return Meter.plus(Meter.plus(started, manifest), Kept.#secret(shared));
  }

  static #secret(this: void, shared: Shared | undefined): Partial<Usage> {
    if (shared === undefined) return {};
    const { secret } = shared;
    return {
      databaseQueries: 1,
      documentsRead: 1,
      bytesRead: secret === null ? 0 : Store.size(secret),
      documentsWritten: secret === null ? 1 : 0,
      bytesWritten: secret === null ? Store.size({ secret: new ArrayBuffer(Secret.BYTES) }) : 0,
    };
  }

  static #read(this: void, shown: Count, text: "text" | "rich" | undefined): Partial<Usage> {
    return {
      databaseQueries:
        text === undefined ? 1 : text === "rich" ? Segments.LEVELS * shown.rows + 4 : shown.rows,
      documentsRead: shown.rows,
      bytesRead: shown.bytes,
    };
  }

  /** The header keeping `ref`'s value, if any. */
  async header(ref: string): Promise<Header | null> {
    return await this.ctx.db
      .query("kept")
      .withIndex("by_ref_and_part", (q) => q.eq("ref", ref).eq("part", 0))
      .unique();
  }

  /**
   * The value `head` renders, a text's from its roots, any other kind's from its rendered copy, and
   * the rows read for it.
   */
  async render(head: Doc<"heads">): Promise<Rendering | undefined> {
    const rich = Texts.of(head.kind);
    if (rich === undefined) {
      const read = await new Rendered(this.ctx.db).read(head);
      return read === undefined ? undefined : { value: read.shown.value, rows: read.rows };
    }
    if (head.roots === undefined) return undefined;
    const roots = decodeRoots(Bytes.of(head.roots));
    const store = new Store(this.ctx.db, head.field, "", head.seq, undefined, Store.carried(head));
    const value = await Texts.value(
      this.ctx.db,
      head.field,
      head.seq,
      roots,
      rich === "rich",
      store,
    );
    return { value, rows: store.owned() };
  }

  /** What keeping `json` writes: its header and parts, and its UTF-8 bytes. */
  static need(this: void, json: string): Partial<Usage> {
    return {
      documentsWritten: Math.ceil(json.length / PART) + 1,
      bytesWritten: Values.utf8(json).length,
    };
  }

  /**
   * Keep `json`, the Convex JSON of the value `head` renders, in place of the value an earlier
   * reset kept unplaced for its field when one is `held`: what its field holds now is newer. Its
   * restore mints past the clock its hosted writer reached, so no id it mints is one that writer
   * minted before. The rows `read` rendering it go with it ({@link Cost}).
   */
  async keep(
    head: Doc<"heads">,
    json: string,
    held: boolean,
    read: Rendering["rows"],
  ): Promise<void> {
    const { table, rowId, name, lineage } = head;
    const db = this.ctx.db;
    for (const row of read) await db.delete(row);
    if (held) await this.drop(head.field);
    const admission = await db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", new Hosted(head.field, undefined).writer.hex))
      .unique();
    await db.insert("kept", {
      ref: head.field,
      part: 0,
      json: "",
      table,
      rowId,
      name,
      ...(lineage === undefined ? {} : { lineage }),
      bytes: Values.utf8(json).length,
      clock: admission?.clock ?? 0,
      tried: "",
    });
    for (let at = 0, part = 1; at < json.length; part += 1) {
      let end = Math.min(json.length, at + PART);
      // A part never ends between a surrogate pair's halves.
      if (end < json.length && /[\uD800-\uDBFF]/.test(json.charAt(end - 1))) end -= 1;
      await db.insert("kept", { ref: head.field, part, json: json.slice(at, end) });
      at = end;
    }
  }

  /** Each header `attempt`, the restore under way, has not refused. */
  async *open(attempt: string): AsyncIterable<Header> {
    const db = this.ctx.db;
    yield* db
      .query("kept")
      .withIndex("by_part_and_tried", (q) => q.eq("part", 0).lt("tried", attempt));
    yield* db
      .query("kept")
      .withIndex("by_part_and_tried", (q) => q.eq("part", 0).gt("tried", attempt));
  }

  /** The value `header` keeps, and the rows holding it: its header and parts. */
  async read(header: Header): Promise<{ readonly value: Value; readonly rows: Id<"kept">[] }> {
    const parts = await this.ctx.db
      .query("kept")
      .withIndex("by_ref_and_part", (q) => q.eq("ref", header.ref).gt("part", 0))
      .collect();
    const parsed: JSONValue = JSON.parse(parts.map((part) => part.json).join(""));
    return { value: jsonToConvex(parsed), rows: [header._id, ...parts.map((part) => part._id)] };
  }

  /** Delete the value kept for `ref`, if any: its `rows` when this slice read them. */
  async drop(ref: string, rows?: readonly Id<"kept">[]): Promise<void> {
    if (rows !== undefined) {
      for (const row of rows) await this.ctx.db.delete("kept", row);
      return;
    }
    for await (const part of this.ctx.db
      .query("kept")
      .withIndex("by_ref_and_part", (q) => q.eq("ref", ref)))
      await this.ctx.db.delete("kept", part._id);
  }

  /** Keep the value `header` keeps, refused `code`: no slice of `attempt` places it again. */
  async refuse(header: Header, attempt: string, code: string, message: string): Promise<void> {
    await this.ctx.db.patch("kept", header._id, {
      tried: attempt,
      refused: code,
      message,
    });
  }

  /** The writes of `ref`'s plan not yet placed, in order. */
  planned(ref: string): AsyncIterable<Plans> {
    return this.ctx.db.query("plans").withIndex("by_ref_and_write", (q) => q.eq("ref", ref));
  }

  async holding(): Promise<boolean> {
    return (await this.ctx.db.query("plans").first()) !== null;
  }

  /** Whether `ref`'s value has a plan whose writes are not all placed. */
  async planning(ref: string): Promise<boolean> {
    const first = await this.ctx.db
      .query("plans")
      .withIndex("by_ref_and_write", (q) => q.eq("ref", ref))
      .first();
    return first !== null;
  }

  /** Hold `writes`, the plan placing `ref`'s value. */
  async plan(ref: string, writes: readonly Planned[]): Promise<void> {
    for (const [write, planned] of writes.entries())
      await this.ctx.db.insert("plans", {
        ...planned,
        ref,
        write,
        changes: Bytes.buffer(planned.changes),
      });
  }

  /**
   * Start the field `header` names, of `kind`, which has no head, at its row as `sequencer.write`
   * starts one with no head: a value its kind's empty one holds whole needs no write.
   */
  async start(
    header: Header,
    kind: Kind,
    search: Searched | undefined,
    shared: Shared | undefined,
  ): Promise<void> {
    if (shared !== undefined) await this.#writes.share(shared.secret);
    await this.#writes.start(header.ref, kind, Kept.#at(header), search, header.lineage);
  }

  static #at(this: void, header: Header): Place {
    const { table, rowId, name } = header;
    if (table === undefined || rowId === undefined || name === undefined)
      throw new EmbeddedInvariantError("reset: a kept value's header names no row");
    return { table, rowId, field: name };
  }

  /** The head of the field `header` names, if it has one. */
  async head(header: Header): Promise<Head | null> {
    return await this.#writes.row(header.ref);
  }

  /**
   * Place `write` on the field `header` names, of `kind`, at `head`, its head as read before the
   * write was admitted, or, where it has none, start it in its place, searched as `search` says
   * and with `shared`, the secret as read for the slice's first start; and let the write go: the
   * loads a signal ran its placement again for.
   */
  async place(
    header: Header,
    kind: Kind,
    write: Write,
    handles: Handles | undefined,
    head: Head | null,
    search: Searched | undefined,
    shared: Shared | undefined,
  ): Promise<number> {
    if (shared !== undefined) await this.#writes.share(shared.secret);
    const runs = await new Hosted(header.ref, kind).place(
      this.ctx,
      head ?? Writes.empty(header.ref, kind, Kept.#at(header), search, header.lineage),
      Bytes.of(write.changes),
      write.clock,
      write.minted,
      handles,
    );
    if (write._id !== undefined) await this.ctx.db.delete("plans", write._id);
    return runs;
  }

  /** The Convex JSON of `value`, as a header's parts hold it. */
  static json(this: void, value: Value): string {
    return JSON.stringify(convexToJson(value));
  }
}
