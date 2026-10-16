import { type Infer, v } from "convex/values";

import { decodeRoots, encodeRoots } from "../../sequence/v2/roots";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Roots as Tops2 } from "../../sequence/v2/text";
import type { Doc } from "../_generated/dataModel";
import type { MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import { Segments } from "./segments";
import { type Held, Tracks } from "./tracks";

/**
 * Each field a record's read-ahead read on the push's snapshot (`sequencer.prepare`), with the
 * oldest seq its `B` reads (`needs`), which its settle reads again.
 */
export const stoodValidator = v.array(v.object({ field: v.string(), needs: v.number() }));

/** A text's version roots (architecture v2 §3.3, `versions`): one a batch, by seq. */
export class Tops {
  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
  ) {}

  /**
   * The reads a `B` at `seq` for a record of `commands` costs, by law: its version's stored view
   * pages, which it reads whole, and for a text, for each position the record's compile resolves
   * (at most one a command, and its last), the order path to it (its height, the leaf included)
   * and its `ids` lookup (one range a level). Any other kind's version is read whole: its pages.
   */
  async reserve(seq: number, commands: number): Promise<number> {
    const row = await this.db
      .query("versions")
      .withIndex("by_field_and_seq", (q) => q.eq("field", this.field).lte("seq", seq))
      .order("desc")
      .first();
    if (row === null) return 0;
    if (row.roots === undefined) return row.pages;
    const top = decodeRoots(Bytes.of(row.roots)).order;
    const height = top === undefined ? 0 : top.key.position.level + 1;
    return row.pages + (commands + 1) * (height + Segments.LEVELS);
  }

  /**
   * Read, in the caller's transaction, the version each `B` of `stood` stands on at its oldest:
   * the newest at or below its `needs`, or the oldest held. Every version such a `B` reads is at
   * or past it, and a floor deletes versions oldest first, so only a floor passing it changes the
   * `B` (§8.3); a batch adds versions past its head only. A read-ahead read on a snapshot, which
   * conflicts with nothing, so still retries its push then, and on nothing else.
   */
  static async stood(this: void, db: QueryCtx["db"], stood: Infer<typeof stoodValidator>) {
    await Promise.all(stood.map(({ field, needs }) => new Tops(db, field).seq(needs)));
  }

  /**
   * The seq of the newest version at or below `seq`, or of the oldest held when none is (the
   * floor's, for a seq below it), of a field of any kind: its tops are not read.
   */
  async seq(seq: number): Promise<number> {
    return (await this.#row(seq)).seq;
  }

  async #row(seq: number): Promise<Doc<"versions">> {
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
    return row;
  }

  /** A text's newest version at or below `seq`: its seq and tops. */
  async at(seq: number): Promise<{
    readonly seq: number;
    readonly roots: Tops2;
    readonly held: Held;
    readonly rich: boolean;
  }> {
    // A seq below the floor (a record whose device's pin never landed) is read at the oldest
    // version kept, where it resolves to what the field still holds (§8.3).
    const row = await this.#row(seq);
    if (row.roots === undefined)
      throw new EmbeddedInvariantError(`sequencer: ${this.field}'s version is no text's`);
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
