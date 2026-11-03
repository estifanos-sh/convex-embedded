import type { Infer } from "convex/values";

import { decodeRoots } from "../../sequence/v2/roots";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Kind } from "../../sequence/schema";
import type { Roots as Tops2 } from "../../sequence/v2/text";
import type { Doc } from "../_generated/dataModel";
import type { MutationCtx, QueryCtx } from "../server";
import type { stoodValidator } from "./answers";
import { Bytes } from "./bytes";
import { Floors } from "./floors";
import { Segments } from "./segments";
import type { Floored } from "../../../../../docs/spec/fields/pins.yaml";
import type { Settle } from "../../../../../docs/spec/fields/floor.yaml";
import type { First, Immutable } from "../../../../../docs/spec/storage/component/versions.md";

/** A query's reader, which no mutation's writer is: nothing written moves what it read. */
export type Snapshot = QueryCtx["db"] & { readonly insert?: never };

/**
 * A field's versions ({@link Immutable}): one a batch, by seq. A version is
 * immutable, so each row is read once a `Tops`, found again by the seq asked for or its own; an
 * absence is read again, since the caller's transaction may write the version.
 */
export class Tops<Db extends QueryCtx["db"] = QueryCtx["db"]> {
  readonly #newest = new Map<number, Promise<Doc<"versions"> | null>>();
  #oldest: Promise<Doc<"versions"> | null> | undefined;
  readonly #floors: Floors;

  constructor(
    private readonly db: Db,
    private readonly field: string,
  ) {
    this.#floors = new Floors(db);
  }

  /**
   * The reads a `B` at `seq` for a record of `commands` costs, by law: the stored view pages of the
   * version it reads ({@link First}), which it reads whole, and for a text, for each position the
   * record's compile resolves (at most one a command, and its last), the order path to it (its
   * height, the leaf included) and its `ids` lookup (one range a level). Any other kind's version
   * is read whole: its pages.
   */
  async reserve(seq: number, commands: number): Promise<number> {
    const row = await this.version(seq);
    if (row === null) return 0;
    if (row.roots === undefined) return row.pages;
    const top = decodeRoots(Bytes.of(row.roots)).order;
    const height = top === undefined ? 0 : top.key.position.level + 1;
    return row.pages + (commands + 1) * (height + Segments.LEVELS);
  }

  /**
   * Read, in the caller's transaction, the version each `B` of `stood` stands on at its oldest: the
   * newest at or below its `needs`, or the floor's. Every version such a `B` reads is at or
   * past it, and a floor deletes versions oldest first, so only a floor passing it changes the `B`
   * ({@link Settle}); a batch adds versions past its head only. A read-ahead read on a
   * snapshot, which conflicts with nothing, so still retries its push then, and on nothing else.
   */
  static async stood(this: void, db: QueryCtx["db"], stood: Infer<typeof stoodValidator>) {
    await Promise.all(stood.map(({ field, needs }) => new Tops(db, field).seq(needs)));
  }

  /**
   * The seq of the newest version at or below `seq`, or the floor's for a seq below it, of a field
   * of any kind: its tops are not read.
   */
  async seq(seq: number): Promise<number> {
    return (await this.row(seq)).seq;
  }

  /**
   * Whether any version of the field is held: none once a reset cleared it, or before any batch
   * placed it. Read by the oldest, which a batch's newer versions never move.
   */
  async held(this: Tops<Snapshot>): Promise<boolean> {
    return (await this.#first()) !== null;
  }

  /** The kind of a field of any kind but text, which its version 0 holds ({@link First}). */
  async kind(): Promise<Kind | undefined> {
    const first = await this.#first();
    return first?.seq === 0 ? first.kind : undefined;
  }

  /** The newest version at or below `seq`, or the floor's for a seq below it. */
  async row(seq: number): Promise<Doc<"versions">> {
    const row = await this.version(seq);
    if (row === null)
      throw new EmbeddedInvariantError(`sequencer: no version of ${this.field} at or below ${seq}`);
    return row;
  }

  /**
   * `row`, or `null` when the field holds no version: one a reset cleared, or one its deleted row's
   * pass collected while a record of it stands unreleased ({@link Floored}).
   */
  async version(seq: number): Promise<Doc<"versions"> | null> {
    const below = await this.#below(seq);
    if (below?.seq === 0 && seq > 0 && (await this.#floors.above(this.field, seq)))
      return await this.#below(await this.#floors.of(this.field));
    if (below !== null) return below;
    return await this.#first();
  }

  /** The oldest version, which is also the newest at or below its own seq. */
  #first(): Promise<Doc<"versions"> | null> {
    if (this.#oldest !== undefined) return this.#oldest;
    const read = this.db
      .query("versions")
      .withIndex("by_field_and_seq", (q) => q.eq("field", this.field))
      .first()
      .then((row) => {
        if (row === null) this.#oldest = undefined;
        else if (!this.#newest.has(row.seq)) this.#newest.set(row.seq, read);
        return row;
      });
    this.#oldest = read;
    return read;
  }

  #below(seq: number): Promise<Doc<"versions"> | null> {
    const held = this.#newest.get(seq);
    if (held !== undefined) return held;
    const read = this.db
      .query("versions")
      .withIndex("by_field_and_seq", (q) => q.eq("field", this.field).lte("seq", seq))
      .order("desc")
      .first()
      .then((row) => {
        if (row === null) this.#newest.delete(seq);
        else if (!this.#newest.has(row.seq)) this.#newest.set(row.seq, read);
        return row;
      });
    this.#newest.set(seq, read);
    return read;
  }

  /** A text's newest version at or below `seq`: its seq and tops ({@link Floored}). */
  async at(seq: number): Promise<{
    readonly seq: number;
    readonly roots: Tops2;
    readonly rich: boolean;
  }> {
    const row = await this.row(seq);
    if (row.roots === undefined)
      throw new EmbeddedInvariantError(`sequencer: ${this.field}'s version is no text's`);
    return {
      seq: row.seq,
      roots: decodeRoots(Bytes.of(row.roots)),
      rich: row.rich === true,
    };
  }

  /** Write the version at `seq`: its tops as the head row takes them too. */
  static async write(
    this: void,
    db: MutationCtx["db"],
    field: string,
    seq: number,
    roots: ArrayBuffer,
    pages: number,
    rich: boolean,
  ): Promise<void> {
    await db.insert("versions", { field, seq, roots, pages, ...(rich ? { rich } : {}) });
  }
}
