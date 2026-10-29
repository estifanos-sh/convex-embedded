import { convexToJson, type JSONValue, jsonToConvex, type Value } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { EmbeddedInvariantError } from "../lib/error";
import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { decodeRoots } from "../sequence/v2/roots";
import type { Kind } from "../sequence/schema";
import { Values } from "../sequence/values";
import type { Planned } from "./plan";
import type { Doc, MutationCtx, QueryCtx } from "./server";
import { Bytes } from "./sequenced/bytes";
import { Hosted } from "./sequenced/hosted";
import { Rendered } from "./sequenced/rendered";
import type { Handles, Searched } from "./sequenced/search";
import { Texts } from "./sequenced/texts";
import { Writes } from "./sequenced/writes";
import type {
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
    const reset = await db.query("resets").order("desc").first();
    return `${CURRENT_WIRE_CONTRACT_ID}/${reset?._id ?? ""}`;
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

  /** Place `write` on the field `header` names, of `kind`, started as {@link start}, and let it go. */
  async place(
    header: Header,
    kind: Kind,
    search: Searched | undefined,
    write: Plans,
    handles: Handles | undefined,
  ): Promise<void> {
    const writes = await this.start(header, kind, search);
    const doc = await writes.row(header.ref);
    if (doc === null) throw new EmbeddedInvariantError("reset: a restore's field with no head");
    await new Hosted(header.ref, kind).place(
      this.ctx,
      doc,
      Bytes.of(write.changes),
      write.clock,
      write.minted,
      handles,
    );
    await this.ctx.db.delete("plans", write._id);
  }

  /** The Convex JSON of `value`, as a header's parts hold it. */
  static json(this: void, value: Value): string {
    return JSON.stringify(convexToJson(value));
  }
}
