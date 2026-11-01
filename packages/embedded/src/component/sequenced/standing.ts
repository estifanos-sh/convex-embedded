import { EmbeddedUnloadedError } from "../../lib/error";
import { Hex } from "../../lib/digest";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Id as Ident, WRITER, Writer } from "../../sequence/id";
import type { Override } from "../../sequence/v2/frame";
import type { Outside } from "../../sequence/v2/held";
import { Tag } from "../../sequence/v2/tag";
import type { Mark, Text } from "../../sequence/v2/text";
import type { Usage } from "../../lib/limit";
import type { Meter } from "../meter";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { Bytes as Buffers } from "./bytes";
import { type Count, Store } from "./store";
import { Tracks } from "./tracks";
import type {
  Expires as ExpiresLaw,
  Least as LeastLaw,
  Outside as OutsideLaw,
  Placed as PlacedLaw,
  Tracks as TracksLaw,
} from "../../../../../docs/spec/storage/component/heads.md";
import type { Cut } from "../../../../../docs/spec/fields/drops.yaml";

/** Whether an entry of a writer not loaded names any of `first..first + len`, not asked yet. */
export class Named {
  constructor(
    readonly first: Ident,
    readonly len: number,
  ) {}

  /** The question an `EmbeddedUnloadedError` from `Standing.names` carries, or `undefined`. */
  static decode(this: void, error: unknown): Named | undefined {
    return error instanceof EmbeddedUnloadedError && error.need instanceof Named
      ? error.need
      : undefined;
  }
}

/** The least floor among the overrides of writers not loaded, not asked yet. */
export class Least {
  /** The question an `EmbeddedUnloadedError` from `Standing.least` carries, or `undefined`. */
  static decode(this: void, error: unknown): Least | undefined {
    return error instanceof EmbeddedUnloadedError && error.need instanceof Least
      ? error.need
      : undefined;
  }
}

/** An id an entry names, the writer whose entry it is and the seq it was placed at. */
interface Naming {
  readonly clock: number;
  readonly writer: string;
  readonly seq: number;
}

interface Side {
  clock: number;
  time: number | undefined;
  done: boolean;
}

interface Cover {
  readonly from: number;
  readonly to: number;
  readonly named: Naming[];
  readonly first: Side;
  readonly under: Side;
}

/** A loaded writer's row, and its size. */
interface Track {
  readonly id: Id<"tracks">;
  readonly size: number;
}

/** A writer's entries placed past `from` and at or below the version, by the entry each row holds. */
interface Loaded {
  readonly writer: Writer;
  readonly rows: Map<string, Track>;
  from: number;
}

/**
 * A text's standing overrides and own-authored-delete marks as rows of their own
 * ({@link TracksLaw}, {@link OutsideLaw}), a row an entry: a placement loads the entries of the
 * writers it places that their branches read, and whole the writers its floor expires, into its
 * text's index (`Held`), each entry it read once, and asks the rest only what reads across every
 * writer, through `Outside`: whether any names a run's ids, and their least floor. Its publish
 * writes the entries the batch added and deletes those it took, so a batch costs the entries it
 * changes and the writers it touches, never every writer's. Only entries placed at or below
 * `version` are read, which is what a `B` at that version stood among; an entry a floor has
 * expired no `B` at or past that floor reads.
 *
 * The rows are the entries themselves, and `#named` in `Held` counts the two ids each override
 * names: the indexes on `first` and `under` answer exactly what it would hold for the writers not
 * loaded, since a row is written and deleted in the transaction that pushes or takes its entry.
 */
export class Standing implements Outside {
  readonly #loaded = new Map<string, Loaded>();
  readonly #named = new Map<string, Cover[]>();
  #least: number | undefined;
  #row: Partial<Usage> | undefined;

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    private readonly version: number,
  ) {}

  /** Load every entry of each of `writers` placed at or below the version into `text`. */
  async load(text: Text, writers: Iterable<Writer>): Promise<void> {
    for (const writer of writers) await this.#fill(text, writer, 0);
  }

  /** Load what `writer`'s branch reads for its records on floors `pin` and above ({@link PlacedLaw}). */
  async place(text: Text, writer: Writer, pin: number): Promise<void> {
    for (let from = pin; ;) {
      await this.#fill(text, writer, from);
      const floor = text.overrides.floor(writer, pin);
      if (floor >= (this.#loaded.get(writer.hex)?.from ?? 0)) return;
      from = floor;
    }
  }

  async #fill(text: Text, writer: Writer, from: number): Promise<void> {
    let loaded = this.#loaded.get(writer.hex);
    const to = loaded?.from ?? this.version;
    if (loaded === undefined) {
      loaded = { writer, rows: new Map(), from: to };
      this.#loaded.set(writer.hex, loaded);
    }
    if (from >= to) return;
    loaded.from = from;
    this.#least = undefined;
    for await (const row of this.#rows(writer.hex, from, to)) {
      loaded.rows.set(Standing.#key(row.kind, Buffers.of(row.entry)), Standing.#track(row));
      if (row.kind === "override") text.overrides.push(Standing.#override(row));
      else text.marks.push(Standing.#mark(row));
    }
  }

  #rows(hex: string, from: number, to: number) {
    return this.db
      .query("tracks")
      .withIndex("by_field_and_writer_and_seq", (q) =>
        q.eq("field", this.field).eq("writer", hex).gt("seq", from).lte("seq", to),
      );
  }

  /** Load every writer whose expiry `floor` reaches ({@link ExpiresLaw}): those its expiry takes from. */
  async expiring(text: Text, floor: number): Promise<void> {
    const writers: Writer[] = [];
    const query = this.db
      .query("tracks")
      .withIndex("by_field_and_kind_and_pin", (q) =>
        q.eq("field", this.field).eq("kind", "expiry").lte("pin", Math.min(floor, this.version)),
      );
    for await (const row of query)
      if (this.#loaded.get(row.writer)?.from !== 0) writers.push(new Writer(Buffers.of(row.entry)));
    await this.load(text, writers);
  }

  #holds(writer: string, seq: number): boolean {
    const loaded = this.#loaded.get(writer);
    return loaded !== undefined && seq > loaded.from;
  }

  names(first: Ident, len: number): boolean {
    const { named } = this.#covered(first, len);
    let low = 0;
    let high = named.length;
    while (low < high) {
      const mid = (low + high) >>> 1;
      if ((named[mid]?.clock ?? Number.POSITIVE_INFINITY) < first.clock) low = mid + 1;
      else high = mid;
    }
    for (let at = low; at < named.length; at++) {
      const naming = named[at];
      if (naming === undefined || naming.clock >= first.clock + len) break;
      if (!this.#holds(naming.writer, naming.seq)) return true;
    }
    return false;
  }

  cover(first: Ident, len: number): boolean {
    return this.#answered(first, len) !== undefined;
  }

  #covered(first: Ident, len: number): Cover {
    const cover = this.#answered(first, len);
    if (cover === undefined) throw new EmbeddedUnloadedError(new Named(first, len));
    return cover;
  }

  #answered(first: Ident, len: number): Cover | undefined {
    return this.#named
      .get(first.writer.hex)
      ?.find((each) => each.from <= first.clock && first.clock + len <= Standing.#reached(each));
  }

  static #reached(this: void, cover: Cover): number {
    const reached = (side: Side) => (side.done ? cover.to : side.clock);
    return Math.min(reached(cover.first), reached(cover.under));
  }

  /** One page more of the entries naming `first..first + len` ({@link Cut}): whether it is answered. */
  async page(first: Ident, len: number, meter: Meter): Promise<boolean> {
    const hex = first.writer.hex;
    const to = first.clock + len;
    const covers = this.#named.get(hex) ?? [];
    this.#named.set(hex, covers);
    let cover = covers.find((each) => each.from <= first.clock && to <= each.to);
    if (cover === undefined) {
      const side = (): Side => ({ clock: first.clock, time: undefined, done: false });
      cover = { from: first.clock, to, named: [], first: side(), under: side() };
      covers.push(cover);
    }
    for (const kind of ["first", "under"] as const) {
      const side = cover[kind];
      if (side.done) continue;
      const take = Math.max(1, await meter.parts((this.#row ??= Standing.#usage(this.field))));
      const rows =
        side.time === undefined ? [] : await this.#tie(kind, hex, side.clock, side.time, take);
      if (rows.length < take) {
        const rest = await this.#after(kind, hex, side, cover.to, take - rows.length);
        side.done = rest.length < take - rows.length;
        rows.push(...rest);
      }
      for (const row of rows) {
        const clock = (kind === "first" ? row.firstClock : row.underClock) ?? side.clock;
        side.clock = clock;
        side.time = row._creationTime;
        if (row.seq <= this.version) cover.named.push({ clock, writer: row.writer, seq: row.seq });
      }
    }
    cover.named.sort((a, b) => a.clock - b.clock);
    return to <= Standing.#reached(cover);
  }

  async #tie(
    kind: "first" | "under",
    hex: string,
    clock: number,
    time: number,
    take: number,
  ): Promise<Doc<"tracks">[]> {
    const tracks = this.db.query("tracks");
    return kind === "first"
      ? await tracks
          .withIndex("by_field_and_first", (q) =>
            q
              .eq("field", this.field)
              .eq("first", hex)
              .eq("firstClock", clock)
              .gt("_creationTime", time),
          )
          .take(take)
      : await tracks
          .withIndex("by_field_and_under", (q) =>
            q
              .eq("field", this.field)
              .eq("under", hex)
              .eq("underClock", clock)
              .gt("_creationTime", time),
          )
          .take(take);
  }

  async #after(
    kind: "first" | "under",
    hex: string,
    side: Side,
    to: number,
    take: number,
  ): Promise<Doc<"tracks">[]> {
    const tracks = this.db.query("tracks");
    const open = side.time !== undefined;
    return kind === "first"
      ? await tracks
          .withIndex("by_field_and_first", (q) => {
            const at = q.eq("field", this.field).eq("first", hex);
            return (open ? at.gt("firstClock", side.clock) : at.gte("firstClock", side.clock)).lt(
              "firstClock",
              to,
            );
          })
          .take(take)
      : await tracks
          .withIndex("by_field_and_under", (q) => {
            const at = q.eq("field", this.field).eq("under", hex);
            return (open ? at.gt("underClock", side.clock) : at.gte("underClock", side.clock)).lt(
              "underClock",
              to,
            );
          })
          .take(take);
  }

  least(): number {
    if (this.#least === undefined) throw new EmbeddedUnloadedError(new Least());
    return this.#least;
  }

  /** Answer the least floor `error` asks ({@link LeastLaw}), when it asks it; whether it did. */
  async fetch(error: unknown): Promise<boolean> {
    if (Least.decode(error) === undefined) return false;
    this.#least = Number.POSITIVE_INFINITY;
    const query = this.db
      .query("tracks")
      .withIndex("by_field_and_least", (q) => q.eq("field", this.field).gte("least", 0));
    for await (const row of query)
      if (this.#loaded.get(row.writer)?.from !== 0) {
        this.#least = row.least ?? Number.POSITIVE_INFINITY;
        break;
      }
    return true;
  }

  /**
   * Write what the loaded writers' entries became in `text`: a row for each entry the batch
   * added, and none for each it took or renamed away, and each writer's expiry row.
   */
  async persist(db: MutationCtx["db"], text: Text): Promise<Count> {
    let count = 0;
    let bytes = 0;
    const insert = async (doc: Omit<Doc<"tracks">, "_id" | "_creationTime">) => {
      await db.insert("tracks", doc);
      count += 1;
      bytes += Store.size(doc);
    };
    const writers = new Map(Array.from(this.#loaded, ([hex, { writer }]) => [hex, writer]));
    for (const writer of [...text.overrides.writers(), ...text.marks.writers()])
      writers.set(writer.hex, writer);
    for (const [hex, writer] of writers) {
      // A writer whose entries the text holds without its rows loaded has them read, so none is
      // written twice.
      let loaded = this.#loaded.get(hex);
      if (loaded === undefined) {
        loaded = { writer, rows: new Map(), from: 0 };
        if (this.version > 0)
          for await (const row of this.#rows(hex, 0, this.version))
            loaded.rows.set(Standing.#key(row.kind, Buffers.of(row.entry)), Standing.#track(row));
      }
      const { rows, from } = loaded;
      const kept = new Set<string>();
      const overrides = text.overrides.of(writer);
      const marks = text.marks.of(writer);
      let least = Number.POSITIVE_INFINITY;
      for (const override of overrides) {
        least = Math.min(least, override.pin);
        const entry = Standing.#encode((out) => Tracks.writeOverride(out, override));
        const key = Standing.#key("override", entry);
        kept.add(key);
        if (rows.has(key)) continue;
        await insert({
          field: this.field,
          writer: hex,
          kind: "override",
          seq: override.placed.seq,
          pin: override.pin,
          entry: Buffers.buffer(entry),
          first: override.first.writer.hex,
          firstClock: override.first.clock,
          ...(override.under.kind === "after"
            ? { under: override.under.id.writer.hex, underClock: override.under.id.clock }
            : {}),
        });
      }
      for (const mark of marks) {
        const entry = Standing.#encode((out) => Tracks.writeMark(out, mark));
        const key = Standing.#key("mark", entry);
        kept.add(key);
        if (rows.has(key)) continue;
        await insert({
          field: this.field,
          writer: hex,
          kind: "mark",
          seq: mark.seq,
          pin: mark.seq,
          entry: Buffers.buffer(entry),
        });
      }
      for (const [key, { id, size }] of rows)
        if (!kept.has(key)) {
          await db.delete(id);
          count -= 1;
          bytes -= size;
        }
      const expiry = this.version === 0 ? undefined : await this.#expiry(hex);
      if (from > 0) least = Math.min(least, expiry?.least ?? Number.POSITIVE_INFINITY);
      const expires =
        expiry !== undefined && expiry.pin <= from
          ? expiry.pin
          : Standing.#expires(overrides, marks);
      const shown = Number.isFinite(least) ? least : undefined;
      if (expiry !== undefined && !Number.isFinite(expires)) {
        await db.delete(expiry._id);
        count -= 1;
        bytes -= Store.size(expiry);
      } else if (expiry === undefined && Number.isFinite(expires))
        await insert({
          field: this.field,
          writer: hex,
          kind: "expiry",
          seq: 0,
          pin: expires,
          entry: Buffers.buffer(writer.bytes),
          ...(shown === undefined ? {} : { least: shown }),
        });
      else if (expiry !== undefined && (expiry.pin !== expires || expiry.least !== shown))
        await db.patch(expiry._id, { pin: expires, least: shown });
    }
    return { rows: count, bytes };
  }

  /** `hex`'s expiry row ({@link ExpiresLaw}), held at seq 0 so no range of its entries reads it. */
  async #expiry(hex: string): Promise<Doc<"tracks"> | undefined> {
    return (
      (await this.db
        .query("tracks")
        .withIndex("by_field_and_writer_and_seq", (q) =>
          q.eq("field", this.field).eq("writer", hex).eq("seq", 0),
        )
        .first()) ?? undefined
    );
  }

  /** The least floor expiring any of a writer's `overrides` or `marks` ({@link ExpiresLaw}). */
  static #expires(this: void, overrides: readonly Override[], marks: readonly Mark[]): number {
    let expires = marks[0]?.seq ?? Number.POSITIVE_INFINITY;
    let later = Number.POSITIVE_INFINITY;
    let same = Number.POSITIVE_INFINITY;
    let seq: number | undefined;
    for (const override of [...overrides].reverse()) {
      if (override.placed.seq !== seq) {
        seq = override.placed.seq;
        later = Math.min(later, same);
        same = Number.POSITIVE_INFINITY;
        if (later >= seq) expires = Math.min(expires, seq);
      }
      same = Math.min(same, override.pin);
    }
    return expires;
  }

  static #track(this: void, row: Doc<"tracks">): Track {
    return { id: row._id, size: Store.size(row) };
  }

  static #usage(this: void, field: string): Partial<Usage> {
    const writer = new Writer(new Uint8Array(WRITER).fill(0xff));
    const id = new Ident(writer, Number.MAX_SAFE_INTEGER);
    const entry = Standing.#encode((out) =>
      Tracks.writeOverride(out, {
        writer,
        first: id,
        under: { kind: "after", id },
        placed: new Tag(Number.MAX_SAFE_INTEGER, 0xffff_ffff),
        pin: Number.MAX_SAFE_INTEGER,
      }),
    );
    return {
      documentsRead: 1,
      bytesRead: Store.size({
        field,
        writer: writer.hex,
        kind: "override",
        seq: Number.MAX_SAFE_INTEGER,
        pin: Number.MAX_SAFE_INTEGER,
        entry: Buffers.buffer(entry),
        first: writer.hex,
        firstClock: Number.MAX_SAFE_INTEGER,
        under: writer.hex,
        underClock: Number.MAX_SAFE_INTEGER,
      }),
    };
  }

  static #encode(this: void, write: (out: Bytes) => void): Uint8Array {
    return Bytes.encode(write, 16);
  }

  static #key(this: void, kind: Doc<"tracks">["kind"], entry: Uint8Array): string {
    return `${kind}:${Hex.encode(entry)}`;
  }

  static #override(this: void, row: Doc<"tracks">): Override {
    const reader = new Reader(Buffers.of(row.entry));
    const override = Tracks.readOverride(reader);
    reader.finish();
    return override;
  }

  static #mark(this: void, row: Doc<"tracks">): Mark {
    const reader = new Reader(Buffers.of(row.entry));
    const mark = Tracks.readMark(reader);
    reader.finish();
    return mark;
  }
}
