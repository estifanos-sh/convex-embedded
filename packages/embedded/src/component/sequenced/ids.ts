import { EmbeddedUnloadedError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import type { Id } from "../../sequence/id";
import { type Locator, Position } from "../../sequence/v2/store";
import type { QueryCtx } from "../server";
import { Bytes } from "./bytes";
import { Segments } from "./segments";
import type { Ids as IdsLaw } from "../../../../../docs/spec/storage/component/versions.md";

/** An id the index has not been asked for yet: `Ids.fetch` reads it. */
export class Lookup {
  constructor(readonly id: Id) {}

  /** The lookup an `EmbeddedUnloadedError` from `Ids.leaf` carries, or `undefined`. */
  static decode(this: void, error: unknown): Lookup | undefined {
    return error instanceof EmbeddedUnloadedError && error.need instanceof Lookup
      ? error.need
      : undefined;
  }
}

/**
 * A version's id index as a placement's `Locator` ({@link IdsLaw}): the leaf page
 * holding an id at version `version`, which the loaded tree does not reach. The id's piece is in
 * one bucket at one level, so a lookup reads, a level at a time, the newest row of the id's bucket
 * at or below the version until one holds it: at most one document a level, and a batch writes rows
 * only past its head, and collection deletes only rows a newer one at or below the floor replaced,
 * so the read meets neither. The engine reads synchronously, so an id not read yet signals a
 * `Lookup`, which the caller fetches before it runs the placement again; an id no piece holds is
 * remembered as one the version does not hold.
 */
export class Ids implements Locator {
  readonly #found = new Map<string, Position | undefined>();
  /** Rows read. */
  rows = 0;

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    readonly version: number,
  ) {}

  leaf(_container: number, id: Id): Position | undefined {
    const named = `${id.writer.hex}:${id.clock}`;
    if (this.#found.has(named)) return this.#found.get(named);
    throw new EmbeddedUnloadedError(new Lookup(id));
  }

  /** Read the piece holding `id` at the version, or learn the version holds none. */
  async fetch(id: Id): Promise<void> {
    const writer = id.writer.hex;
    let position: Position | undefined;
    for (let level = 0; level < Segments.LEVELS && position === undefined; level++) {
      const row = await this.db
        .query("ids")
        .withIndex("by_field_and_writer_and_level_and_bucket_and_from", (q) =>
          q
            .eq("field", this.field)
            .eq("writer", writer)
            .eq("level", level)
            .eq("bucket", Segments.bucket(level, id.clock))
            .lte("from", this.version),
        )
        .order("desc")
        .first();
      if (row === null) continue;
      this.rows += 1;
      const piece = Segments.decode(Bytes.of(row.pieces)).find(
        (held) => held.clock <= id.clock && id.clock < held.clock + held.len,
      );
      if (piece === undefined) continue;
      const reader = new Reader(piece.position);
      position = Position.read(reader);
      reader.finish();
    }
    this.#found.set(`${writer}:${id.clock}`, position);
  }
}
