import { convexToJson, type JSONValue, jsonToConvex, type Value } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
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
import type { Doc, MutationCtx, QueryCtx } from "./server";
import { Bytes } from "./sequenced/bytes";
import type { Head } from "./sequenced/fields";
import { Hosted } from "./sequenced/hosted";
import { Rendered } from "./sequenced/rendered";
import type { Handles, Searched } from "./sequenced/search";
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
} from "../../../../docs/spec/sync/reset.md";

/**
 * UTF-16 units a part holds: at most three UTF-8 bytes each, so a part and its row's place stay
 * inside a document.
 */
const PART = Math.floor(LIMITS.documentBytes / 4);

/** A kept value's first row, which names its field and row, and its refusal once unplaced. */
export type Header = Doc<"kept">;

/** The rows every field's start reads beside its own, as a start reads them. */
export interface Shared {
  readonly secret: Doc<"keys"> | null;
  readonly driver: Doc<"sequencers"> | null;
}

/** A write of a kept value's plan, as its row holds it. */
export type Plans = Doc<"plans">;

/**
 * The collaborative values a reset carries across the state it clears ({@link KeptLaw},
 * {@link Frozen}): each started field's value as its head renders it, Convex JSON in parts after a
 * header naming its row, written before its head goes, and placed again once nothing the older
 * contract wrote is left ({@link Restored}) by the writes its plan holds, or kept, refused, when
 * none places it ({@link Unplaced}).
 */
export class Kept {
  constructor(private readonly ctx: MutationCtx) {}

  /**
   * What reading a kept value's parts spends ({@link Cost}): one range, and each part, its JSON
   * at most `bytes` together, a part at least `PART` less one UTF-16 unit but the last.
   */
  static reading(this: void, header: Header): Partial<Usage> {
    const parts = Kept.#parts(header.bytes ?? LIMITS.documentBytes);
    return {
      databaseQueries: 1,
      documentsRead: parts,
      bytesRead: (header.bytes ?? LIMITS.documentBytes) + parts * Kept.#part(header.ref),
    };
  }

  /**
   * What deleting the value `header` keeps spends: its header and parts read, read again as each is
   * deleted ({@link Slice.again}), and deleted.
   */
  static dropping(this: void, header: Header | null): Partial<Usage> {
    if (header === null) return {};
    const parts = Kept.#parts(header.bytes ?? LIMITS.documentBytes);
    const bytes =
      Store.size(header) + (header.bytes ?? LIMITS.documentBytes) + parts * Kept.#part(header.ref);
    return {
      databaseQueries: parts + 2,
      documentsRead: 2 * (parts + 1),
      bytesRead: 2 * bytes,
      documentsWritten: parts + 1,
      bytesWritten: bytes,
    };
  }

  /**
   * What keeping `head`'s value spends, in place of what `header` keeps: its rendered copy read
   * whole (a rich text's every row, its marks resolved through its order), its admission row, and
   * the header and parts its Convex JSON writes, which spells each byte the copy holds in at most
   * six (a text's escapes) and is the copy itself for any other kind; and the head deleted. None for
   * a head written before its rows were counted.
   */
  static keeping(
    this: void,
    head: Doc<"heads">,
    header: Header | null,
  ): Partial<Usage> | undefined {
    const gone = Meter.plus(Slice.again(Store.size(head)), {
      documentsWritten: 1,
      bytesWritten: Store.size(head),
    });
    if (head.table === undefined || header?.tried === "") return gone;
    const text = Texts.of(head.kind);
    const shown = text === "rich" ? head.stored : head.shown;
    if (shown === undefined) return undefined;
    const json = text === undefined ? shown.bytes : 6 * shown.bytes + 2;
    const parts = Kept.#parts(json);
    const writer = new Hosted(head.field, undefined).writer.hex;
    const written = Meter.plus(Meter.plus(Kept.#header(head), Kept.#admission(writer)), {
      documentsWritten: parts,
      bytesWritten: json + parts * Kept.#part(head.field),
    });
    return Meter.plus(
      Meter.plus(Kept.#read(shown, text), written),
      Meter.plus(Kept.dropping(header), gone),
    );
  }

  /** What holding `writes`, a value's plan, writes: a `plans` row each. */
  static writing(this: void, ref: string, writes: readonly Planned[]): Partial<Usage> {
    const row = Store.size({ ref, write: 0, changes: new ArrayBuffer(0), clock: 0, minted: 0 });
    return {
      documentsWritten: writes.length,
      bytesWritten: writes.reduce((sum, { changes }) => sum + row + changes.length, 0),
    };
  }

  /**
   * What placing `write` spends on the field `head` heads ({@link Cost}): every row its version reaches read, each id lookup probing every level of its
   * bucket, and written again, the rendered copy it writes read back (its changes once), as a write may replace each; what its changes add (the log row, the
   * pages and the rendered copy each carry them once, pages close about every {@link BUDGET}
   * bytes, and each tree and each level of its ids opens a row more); the rows beside the field it
   * reads and writes (its admission, floor and ancestry, its version and head each at most the head
   * and what the write adds, its log row, rendered start and plan's row, the retirement entries); for a searched
   * text the nested call, the version it replaces and the one it writes, each at most the value,
   * and its marks. None for a head whose rows were never counted.
   */
  static placing(
    this: void,
    header: Header,
    head: Head,
    write: Plans,
    searched: boolean,
  ): Partial<Usage> | undefined {
    const stored = head.stored;
    if (stored === undefined) return undefined;
    const changes = write.changes.byteLength;
    const writer = new Hosted(header.ref, undefined).writer.hex;
    const added = 3 * changes;
    const read = {
      databaseQueries: Segments.LEVELS * stored.rows + 4,
      documentsRead: stored.rows + Math.ceil(changes / BUDGET),
      bytesRead:
        stored.bytes +
        changes +
        Store.size({ field: header.ref, floor: 0 }) +
        Kept.#ancestry(writer),
    };
    const written = {
      documentsWritten:
        stored.rows +
        Math.ceil(added / BUDGET) +
        Kept.#TREES +
        Segments.LEVELS +
        Math.ceil(stored.rows / Store.CHUNK) +
        3,
      bytesWritten:
        stored.bytes +
        added +
        (Math.ceil(added / BUDGET) + Kept.#TREES + Segments.LEVELS) * Kept.#opened(header.ref) +
        Store.size(write) +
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
    return Meter.plus(
      Meter.plus(
        Meter.plus(read, written),
        Meter.plus(Kept.#head(head, changes), Kept.#admission(writer)),
      ),
      search,
    );
  }

  /** The parts a value's Convex JSON of `bytes` UTF-8 bytes is kept in, at most. */
  static #parts(this: void, bytes: number): number {
    return Math.ceil(bytes / (PART - 1));
  }

  /** A part's size but its JSON. */
  static #part(this: void, ref: string): number {
    return Store.size({ ref, part: 0, json: "" });
  }

  /** A header keeping `head`'s value written, its row and name as the head holds them. */
  static #header(this: void, head: Doc<"heads">): Partial<Usage> {
    const { table, rowId, name } = head;
    const row = { ref: head.field, part: 0, json: "", table, rowId, name, bytes: 0, clock: 0 };
    return { documentsWritten: 1, bytesWritten: Store.size({ ...row, tried: "" }) };
  }

  /** A writer's admission row read and written. */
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

  /** A writer's ancestry row, were it a replica's. */
  static #ancestry(this: void, writer: string): number {
    const id = new ArrayBuffer(writer.length / 2);
    return Store.size({ root: writer, writer: id, hex: writer, prior: id });
  }

  /**
   * The trees a field's store pages (`Tree` in sequence/v2/store.ts): a write may open a page in
   * each beside those its bytes fill.
   */
  static readonly #TREES = 5;

  /** The fields Convex adds to every row, which a read counts. */
  static readonly #system = { _id: "x".repeat(LIMITS.longestId), _creationTime: 0 };

  /** A page or ids row a write opens, but what it holds. */
  static #opened(this: void, ref: string): number {
    const key = "x".repeat(LIMITS.longestId);
    return Store.size({ ...Kept.#system, field: ref, key, data: new ArrayBuffer(0), seq: 0 });
  }

  /**
   * What placing on the field `head` heads writes of its own: its head and its version, each at most
   * the head as read and the write's changes.
   */
  static #head(this: void, head: Head, changes: number): Partial<Usage> {
    const bytes = Store.size(head) + changes;
    return Meter.plus(Slice.again(Store.size(head)), {
      documentsWritten: 2,
      bytesWritten: 2 * bytes,
    });
  }

  /** The secret and driver rows every field's start reads, as they stand: `null` for one not yet written. */
  async shared(): Promise<Shared> {
    const db = this.ctx.db;
    return { secret: await db.query("keys").first(), driver: await db.query("sequencers").first() };
  }

  /**
   * What starting the field `header` keeps reads and writes (`Writes.start`): its head looked for,
   * the secret and driver rows every field shares, `shared` as read before it, each written when
   * none is yet, and its head, version and rendered root, each naming the row the header names,
   * and the empty value's pages and ids, none past a page's {@link BUDGET}.
   */
  static starting(this: void, header: Header, shared: Shared): Partial<Usage> {
    const { secret, driver } = shared;
    const read =
      (secret === null ? 0 : Store.size(secret)) + (driver === null ? 0 : Store.size(driver));
    const written =
      (secret === null ? Store.size({ secret: new ArrayBuffer(Secret.BYTES) }) : 0) +
      (driver === null ? Store.size({ running: false, term: 0 }) : 0);
    const own = 3 * (Store.size(header) + BUDGET);
    const pages = Kept.#TREES + Segments.LEVELS;
    return {
      databaseQueries: 3,
      documentsRead: 2,
      bytesRead: read,
      documentsWritten: 5 + pages,
      bytesWritten: written + own + pages * BUDGET,
    };
  }

  /** What reading a rendered copy of `shown` rows spends: a range each for a text's pages. */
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

  /** The value `head` renders: a text's from its roots, any other kind's from its rendered copy. */
  async render(head: Doc<"heads">): Promise<Value | undefined> {
    const { table, rowId, name } = head;
    const rich = Texts.of(head.kind);
    if (rich === undefined)
      return table === undefined || rowId === undefined || name === undefined
        ? undefined
        : (await new Rendered(this.ctx.db).shown(table, rowId, name))?.value;
    if (head.roots === undefined) return undefined;
    const roots = decodeRoots(Bytes.of(head.roots));
    return await Texts.value(this.ctx.db, head.field, head.seq, roots, rich === "rich");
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
   * minted before.
   */
  async keep(head: Doc<"heads">, json: string, held: boolean): Promise<void> {
    const { table, rowId, name } = head;
    const db = this.ctx.db;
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

  /**
   * The restore under way: this contract's, of the latest reset begun. A value one refused is
   * planned again by a later reset, or by a release rotating the contract.
   */
  static async attempt(this: void, db: QueryCtx["db"]): Promise<string> {
    const epoch = await db.query("epochs").order("desc").first();
    return `${CURRENT_WIRE_CONTRACT_ID}/${epoch?._id ?? ""}`;
  }

  /** A header the restore under way has not refused, if any. */
  static async untried(this: void, db: QueryCtx["db"]): Promise<Header | null> {
    const attempt = await Kept.attempt(db);
    return (
      (await db
        .query("kept")
        .withIndex("by_part_and_tried", (q) => q.eq("part", 0).lt("tried", attempt))
        .first()) ??
      (await db
        .query("kept")
        .withIndex("by_part_and_tried", (q) => q.eq("part", 0).gt("tried", attempt))
        .first())
    );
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

  /** The value `header` keeps. */
  async read(header: Header): Promise<Value> {
    const parts = await this.ctx.db
      .query("kept")
      .withIndex("by_ref_and_part", (q) => q.eq("ref", header.ref).gt("part", 0))
      .collect();
    const parsed: JSONValue = JSON.parse(parts.map((part) => part.json).join(""));
    return jsonToConvex(parsed);
  }

  /** Delete the value kept for `ref`, if any. */
  async drop(ref: string): Promise<void> {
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
    for (const [write, { changes, clock, minted }] of writes.entries())
      await this.ctx.db.insert("plans", {
        ref,
        write,
        changes: Bytes.buffer(changes),
        clock,
        minted,
      });
  }

  /**
   * Start the field `header` names, of `kind`, at its row as `sequencer.write` starts one with no
   * head: a value its kind's empty one holds whole needs no write.
   */
  async start(header: Header, kind: Kind, search: Searched | undefined): Promise<Writes> {
    const { table, rowId, name } = header;
    if (table === undefined || rowId === undefined || name === undefined)
      throw new EmbeddedInvariantError("reset: a kept value's header names no row");
    const writes = new Writes(this.ctx.db);
    await writes.create(header.ref, kind, { table, rowId, field: name }, search);
    return writes;
  }

  /** The head of the field `header` names, if it has one. */
  async head(header: Header): Promise<Head | null> {
    return await new Writes(this.ctx.db).row(header.ref);
  }

  /**
   * Place `write` on the field `header` names, of `kind`, at `head`, its head as read before the
   * write was admitted, and let the write go: the loads a signal ran its placement again for.
   */
  async place(
    header: Header,
    kind: Kind,
    write: Plans,
    handles: Handles | undefined,
    head: Head,
  ): Promise<number> {
    const runs = await new Hosted(header.ref, kind).place(
      this.ctx,
      head,
      Bytes.of(write.changes),
      write.clock,
      write.minted,
      handles,
    );
    await this.ctx.db.delete("plans", write._id);
    return runs;
  }

  /** The Convex JSON of `value`, as a header's parts hold it. */
  static json(this: void, value: Value): string {
    return JSON.stringify(convexToJson(value));
  }
}
