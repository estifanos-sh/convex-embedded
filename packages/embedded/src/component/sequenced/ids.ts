import { EmbeddedUnloadedError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import type { Id } from "../../sequence/id";
import { type Locator, Position } from "../../sequence/v2/store";
import type { QueryCtx } from "../server";
import { Bytes } from "./bytes";

/** An id the head's index has not been asked for yet: `Ids.fetch` reads it. */
export class Lookup {
  constructor(readonly id: Id) {}

  /** The lookup an `EmbeddedUnloadedError` from `Ids.leaf` carries, or `undefined`. */
  static decode(this: void, error: unknown): Lookup | undefined {
    return error instanceof EmbeddedUnloadedError && error.need instanceof Lookup
      ? error.need
      : undefined;
  }
}

/** One `ids` row, as the locator holds it. */
interface Filed {
  readonly clock: number;
  readonly len: number;
  readonly position: Position;
}

/**
 * The head's id index as a placement's `Locator` (D13, `ids`): the leaf position of the run holding
 * an id the loaded tree does not reach. The engine reads synchronously, so an id not read yet
 * signals a `Lookup`, which the caller fetches (one range read) before it runs the placement
 * again; an id the head does not hold is remembered as such.
 */
export class Ids implements Locator {
  readonly #rows = new Map<string, Filed[]>();
  readonly #absent = new Set<string>();

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
  ) {}

  leaf(_container: number, id: Id): Position | undefined {
    const row = this.#rows
      .get(id.writer.hex)
      ?.find((held) => held.clock <= id.clock && id.clock < held.clock + held.len);
    if (row !== undefined) return row.position;
    if (this.#absent.has(`${id.writer.hex}:${id.clock}`)) return undefined;
    throw new EmbeddedUnloadedError(new Lookup(id));
  }

  /** Read the row of the run holding `id`, or learn the head holds none. */
  async fetch(id: Id): Promise<void> {
    const writer = id.writer.hex;
    const row = await this.db
      .query("ids")
      .withIndex("by_field_and_writer_and_clock", (q) =>
        q.eq("field", this.field).eq("writer", writer).lte("clock", id.clock),
      )
      .order("desc")
      .first();
    if (row === null || id.clock >= row.clock + row.len) {
      this.#absent.add(`${writer}:${id.clock}`);
      return;
    }
    const reader = new Reader(Bytes.of(row.position));
    const position = Position.read(reader);
    reader.finish();
    const held = this.#rows.get(writer) ?? [];
    held.push({ clock: row.clock, len: row.len, position });
    this.#rows.set(writer, held);
  }
}
