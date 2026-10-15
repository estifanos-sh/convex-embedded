import { resolvedBytes } from "../../sequence/op";
import type { Value } from "convex/values";

import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Writer } from "../../sequence/id";
import { editBytes, minted } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Mint } from "../../sequence/v2/mint";
import type { MutationCtx, QueryCtx } from "../server";
import type { Based } from "./answers";
import { Base } from "./base";
import { Batch } from "./batch";
import { Bytes } from "./bytes";
import { Compile } from "./compile";
import { Fields } from "./fields";

/**
 * The writes of mutations no device ran (internal, scheduled, cron): each field's hosted writer
 * authors the run's compile against `B`, the head, as a record of its own, merged as authored and
 * placed by the field's sequencer in the mutation's own transaction, so a query run after it reads
 * it, as Convex's do. The writer is the deployment's (namespace `0x02`), one a field, apart from
 * the writer Head outcomes mint under; its counter and clock are its admission row's, which
 * serializes two hosted writes of one field under OCC, and its placement (`Batch.hosted`) meets a
 * sequencer batch only on what both move: the field's head row, tree and rendered value.
 */
export class Hosted {
  readonly writer: Writer;

  constructor(
    private readonly field: string,
    private readonly kind: Kind | undefined,
  ) {
    const author = new Hasher(Domain.AUTHOR).text("hosted").text(field).finish();
    const bytes = new Uint8Array(17);
    bytes[0] = 0x02;
    bytes.set(author.subarray(0, 16), 1);
    this.writer = new Writer(bytes);
  }

  async #admission(db: QueryCtx["db"]) {
    return await db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", this.writer.hex))
      .unique();
  }

  /** `B`: the head, which holds every hosted write committed before; empty at seq 0 before a head. */
  async read(db: QueryCtx["db"], base: Base): Promise<Based> {
    const doc = await new Fields(db).row(this.field);
    if (doc === null) return Base.empty(this.kind);
    return await base.read(this.field, this.kind, this.writer.bytes, doc.seq, [], new Map());
  }

  /**
   * Place the run's write `written`, compiled against `read`, at the head: nothing when it changes
   * nothing. A `fresh` field, one this transaction started, has no admission row to read.
   */
  async write(
    ctx: MutationCtx,
    base: Base,
    read: Based,
    written: Value,
    fresh: boolean,
  ): Promise<void> {
    base.verify(this.writer.bytes, this.field, read);
    const admission = fresh ? null : await this.#admission(ctx.db);
    const counter = (admission?.readyThrough ?? -1) + 1;
    const clock = admission?.clock ?? 0;
    const write = { field: this.field, kind: this.kind, base: read, written };
    let changes: Uint8Array;
    let count: number;
    let mints: number;
    if (read.text !== undefined) {
      const edits = Compile.text(write, this.writer, new Mint(this.writer, clock));
      changes = resolvedBytes(edits);
      count = edits.length;
      mints = edits.reduce((sum, edit) => sum + edit.minted, 0);
    } else {
      const edits = Compile.edits(write, this.writer, clock);
      changes = editBytes(edits);
      count = edits.length;
      mints = edits.reduce((sum, edit) => sum + minted(edit), 0);
    }
    if (count === 0) return;
    const fields = {
      readyThrough: counter,
      clock: clock + mints,
      receipts: [],
    };
    if (admission === null)
      await ctx.db.insert("admissions", { writer: this.writer.hex, ...fields });
    else await ctx.db.patch(admission._id, fields);
    await new Batch(ctx).hosted(this.field, {
      field: this.field,
      writer: Bytes.buffer(this.writer.bytes),
      hex: this.writer.hex,
      counter,
      base: read.base,
      clock,
      merged: true,
      changes: Bytes.buffer(changes),
      ...(read.fixes === undefined ? {} : { fixes: read.fixes }),
    });
  }
}
