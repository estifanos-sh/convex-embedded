import { EmbeddedUnloadedError } from "../../lib/error";
import { Hex } from "../../lib/digest";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Id as Ident, Writer } from "../../sequence/id";
import type { Override } from "../../sequence/v2/frame";
import type { Outside } from "../../sequence/v2/held";
import type { Mark, Text } from "../../sequence/v2/text";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { Bytes as Buffers } from "./bytes";
import { type Count, Store } from "./store";
import { Tracks } from "./tracks";
import type {
  Outside as OutsideLaw,
  Tracks as TracksLaw,
} from "../../../../../docs/spec/storage/component/heads.md";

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

/** An id an entry names, and the writer whose entry it is. */
interface Naming {
  readonly clock: number;
  readonly writer: string;
}

interface Cover {
  readonly from: number;
  readonly to: number;
  readonly named: readonly Naming[];
}

/** A loaded writer's row, and its size. */
interface Track {
  readonly id: Id<"tracks">;
  readonly size: number;
}

/**
 * A text's standing overrides and own-authored-delete marks as rows of their own
 * ({@link TracksLaw}, {@link OutsideLaw}), a row an entry: a placement loads the writers it places and
 * those its floor expires into its text's index (`Held`), each entry it read once, and asks the
 * rest only what reads across every writer, through `Outside`: whether any names a run's ids, and
 * their least floor. Its publish writes the entries the batch added and deletes those it took, so a
 * batch costs the entries it changes and the writers it touches, never every writer's. Only entries
 * placed at or below `version` are read, which is what a `B` at that version stood among; an entry
 * a floor has expired no `B` at or past that floor reads.
 *
 * The rows are the entries themselves, and `#named` in `Held` counts the two ids each override
 * names: the indexes on `first` and `under` answer exactly what it would hold for the writers not
 * loaded, since a row is written and deleted in the transaction that pushes or takes its entry.
 */
export class Standing implements Outside {
  /** Each loaded writer's rows, by the entry each holds. */
  readonly #loaded = new Map<string, Map<string, Track>>();
  readonly #writers = new Map<string, Writer>();
  readonly #named = new Map<string, Cover[]>();
  #least: number | undefined;

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    private readonly version: number,
  ) {}

  /** Load each of `writers` not loaded yet into `text`: its entries placed at or below the version. */
  async load(text: Text, writers: Iterable<Writer>): Promise<void> {
    for (const writer of writers) {
      if (this.#loaded.has(writer.hex)) continue;
      const rows = new Map<string, Track>();
      this.#loaded.set(writer.hex, rows);
      this.#writers.set(writer.hex, writer);
      this.#least = undefined;
      for await (const row of this.#rows(writer.hex)) {
        rows.set(Standing.#key(row.kind, Buffers.of(row.entry)), Standing.#track(row));
        if (row.kind === "override") text.overrides.push(Standing.#override(row));
        else text.marks.push(Standing.#mark(row));
      }
    }
  }

  #rows(hex: string) {
    return this.db
      .query("tracks")
      .withIndex("by_field_and_writer_and_seq", (q) =>
        q.eq("field", this.field).eq("writer", hex).lte("seq", this.version),
      );
  }

  /** Load every writer holding an entry placed at or below `floor`: those its expiry may take. */
  async expiring(text: Text, floor: number): Promise<void> {
    const writers = new Map<string, Writer>();
    const query = this.db
      .query("tracks")
      .withIndex("by_field_and_seq", (q) =>
        q.eq("field", this.field).lte("seq", Math.min(floor, this.version)),
      );
    for await (const row of query)
      if (!this.#loaded.has(row.writer) && !writers.has(row.writer))
        writers.set(
          row.writer,
          row.kind === "override" ? Standing.#override(row).writer : Standing.#mark(row).writer,
        );
    await this.load(text, writers.values());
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
      if (!this.#loaded.has(naming.writer)) return true;
    }
    return false;
  }

  cover(first: Ident, len: number): void {
    this.#covered(first, len);
  }

  #covered(first: Ident, len: number): Cover {
    const cover = this.#named
      .get(first.writer.hex)
      ?.find((each) => each.from <= first.clock && first.clock + len <= each.to);
    if (cover === undefined) throw new EmbeddedUnloadedError(new Named(first, len));
    return cover;
  }

  least(): number {
    if (this.#least === undefined) throw new EmbeddedUnloadedError(new Least());
    return this.#least;
  }

  /** Answer what `error` asks, when it asks this; whether it did. */
  async fetch(error: unknown): Promise<boolean> {
    const named = Named.decode(error);
    if (named !== undefined) {
      const { first, len } = named;
      const covers = this.#named.get(first.writer.hex) ?? [];
      covers.push({
        from: first.clock,
        to: first.clock + len,
        named: await this.#names(first.writer.hex, first.clock, first.clock + len),
      });
      this.#named.set(first.writer.hex, covers);
      return true;
    }
    if (Least.decode(error) === undefined) return false;
    this.#least = Number.POSITIVE_INFINITY;
    const query = this.db
      .query("tracks")
      .withIndex("by_field_and_kind_and_pin", (q) =>
        q.eq("field", this.field).eq("kind", "override"),
      );
    for await (const row of query)
      if (this.#outside(row)) {
        this.#least = row.pin;
        break;
      }
    return true;
  }

  /**
   * Write what the loaded writers' entries became in `text`: a row for each entry the batch
   * added, and none for each it took or renamed away.
   */
  async persist(db: MutationCtx["db"], text: Text): Promise<Count> {
    let count = 0;
    let bytes = 0;
    const insert = async (doc: Omit<Doc<"tracks">, "_id" | "_creationTime">) => {
      await db.insert("tracks", doc);
      count += 1;
      bytes += Store.size(doc);
    };
    const writers = new Map(this.#writers);
    for (const writer of [...text.overrides.writers(), ...text.marks.writers()])
      writers.set(writer.hex, writer);
    for (const [hex, writer] of writers) {
      // A writer whose entries the text holds without its rows loaded has them read, so none is
      // written twice.
      let rows = this.#loaded.get(hex);
      if (rows === undefined) {
        rows = new Map();
        for await (const row of this.#rows(hex))
          rows.set(Standing.#key(row.kind, Buffers.of(row.entry)), Standing.#track(row));
      }
      const kept = new Set<string>();
      const overrides = text.overrides.of(writer);
      const marks = text.marks.of(writer);
      for (const override of overrides) {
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
    }
    return { rows: count, bytes };
  }

  static #track(this: void, row: Doc<"tracks">): Track {
    return { id: row._id, size: Store.size(row) };
  }

  /** Whether an entry of a loaded writer is not one this answers for. */
  #outside(row: Doc<"tracks">): boolean {
    return row.seq <= this.version && !this.#loaded.has(row.writer);
  }

  async #names(hex: string, from: number, to: number): Promise<Naming[]> {
    const named: Naming[] = [];
    const first = this.db
      .query("tracks")
      .withIndex("by_field_and_first", (q) =>
        q.eq("field", this.field).eq("first", hex).gte("firstClock", from).lt("firstClock", to),
      );
    for await (const row of first)
      if (row.seq <= this.version && row.firstClock !== undefined)
        named.push({ clock: row.firstClock, writer: row.writer });
    const under = this.db
      .query("tracks")
      .withIndex("by_field_and_under", (q) =>
        q.eq("field", this.field).eq("under", hex).gte("underClock", from).lt("underClock", to),
      );
    for await (const row of under)
      if (row.seq <= this.version && row.underClock !== undefined)
        named.push({ clock: row.underClock, writer: row.writer });
    return named.sort((a, b) => a.clock - b.clock);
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
