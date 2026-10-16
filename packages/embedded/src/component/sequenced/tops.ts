import { decodeRoots, encodeRoots } from "../../sequence/v2/roots";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Roots as Tops2 } from "../../sequence/v2/text";
import type { MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import { Segments } from "./segments";
import { type Held, Tracks } from "./tracks";

/** A text's version roots (architecture v2 §3.3, `versions`): one a batch, by seq. */
export class Tops {
  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
  ) {}

  /**
   * The reads a `B` at `seq` for a record of `commands` costs, by law: its version's stored view
   * pages, which it reads whole, and for each position the record's compile resolves (at most
   * one a command, and its last), the order path to it (its height, the leaf included) and its
   * `ids` lookup (one range a level). None for a field with no version, a kind other than text.
   */
  async reserve(seq: number, commands: number): Promise<number> {
    const row = await this.db
      .query("versions")
      .withIndex("by_field_and_seq", (q) => q.eq("field", this.field).lte("seq", seq))
      .order("desc")
      .first();
    if (row === null) return 0;
    const top = decodeRoots(Bytes.of(row.roots)).order;
    const height = top === undefined ? 0 : top.key.position.level + 1;
    return row.pages + (commands + 1) * (height + Segments.LEVELS);
  }

  /**
   * The seq of the newest version at or below `seq`, or of the oldest held when none is (the
   * floor's, for a seq below it), of a field of any kind: its tops are not read.
   */
  async seq(seq: number): Promise<number> {
    const row =
      (await this.db
        .query("versions")
        .withIndex("by_field_and_seq", (q) => q.eq("field", this.field).lte("seq", seq))
        .order("desc")
        .first()) ??
      (await this.db
        .query("versions")
        .withIndex("by_field_and_seq", (q) => q.eq("field", this.field))
        .first());
    if (row === null)
      throw new EmbeddedInvariantError(`sequencer: no version of ${this.field} at or below ${seq}`);
    return row.seq;
  }

  /** The newest version at or below `seq`: its seq and tops. */
  async at(seq: number): Promise<{
    readonly seq: number;
    readonly roots: Tops2;
    readonly held: Held;
    readonly rich: boolean;
  }> {
    // A seq below the floor (a record whose device's pin never landed) is read at the oldest
    // version kept, where it resolves to what the field still holds (§8.3).
    const row =
      (await this.db
        .query("versions")
        .withIndex("by_field_and_seq", (q) => q.eq("field", this.field).lte("seq", seq))
        .order("desc")
        .first()) ??
      (await this.db
        .query("versions")
        .withIndex("by_field_and_seq", (q) => q.eq("field", this.field))
        .first());
    if (row === null)
      throw new EmbeddedInvariantError(`sequencer: no version of ${this.field} at or below ${seq}`);
    return {
      seq: row.seq,
      roots: decodeRoots(Bytes.of(row.roots)),
      held: Tracks.decode(row.tracks),
      rich: row.rich === true,
    };
  }

  /** Write the version at `seq`. */
  static async write(
    this: void,
    db: MutationCtx["db"],
    field: string,
    seq: number,
    roots: Tops2,
    held: Held,
    pages: number,
    rich: boolean,
  ): Promise<void> {
    await db.insert("versions", {
      field,
      seq,
      roots: Bytes.buffer(encodeRoots(roots)),
      tracks: Tracks.encode(held),
      pages,
      ...(rich ? { rich } : {}),
    });
  }
}
