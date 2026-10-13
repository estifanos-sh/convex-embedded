import type { Value } from "convex/values";

import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Diff } from "../../sequence/diff";
import { Writer } from "../../sequence/id";
import { editBytes, minted } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Record } from "../../sequence/text/push";
import type { MutationCtx, QueryCtx } from "../server";
import type { Based } from "./answers";
import { Base } from "./base";
import { Bytes } from "./bytes";
import { Compile } from "./compile";
import { Fields } from "./fields";

/**
 * The writes of mutations no device ran (internal, scheduled, cron): each field's hosted writer
 * authors the run's compile against `B` (the head, with the writer's own records still queued on
 * top, so a mutation reads every hosted write committed before it) as a record of its own, merged
 * as authored and queued like any device's. The writer is the deployment's (namespace `0x02`), one
 * a field, apart from the writer Head outcomes mint under, so its records keep the bases they were
 * authored on when the sequencer places them on its branch; its counter and clock are its
 * admission row's, which serializes two hosted writes of one field under OCC.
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

  /** The writer's records still queued: the newest of its counters while each is. */
  async #pending(db: QueryCtx["db"], through: number): Promise<number[]> {
    const pending: number[] = [];
    for await (const record of db
      .query("records")
      .withIndex("by_hex_and_counter_and_field", (q) =>
        q.eq("hex", this.writer.hex).lte("counter", through),
      )
      .order("desc")) {
      const queued = await db
        .query("queue")
        .withIndex("by_record", (q) => q.eq("record", record._id))
        .first();
      if (queued === null) break;
      pending.unshift(record.counter);
    }
    return pending;
  }

  /** `B`: the head with the writer's queued records on top; empty at seq 0 before a head. */
  async read(db: QueryCtx["db"], base: Base): Promise<Based> {
    const doc = await new Fields(db).row(this.field);
    if (doc === null) return Base.empty(this.kind);
    const admission = await this.#admission(db);
    const pending = await this.#pending(db, admission?.readyThrough ?? -1);
    return await base.read(this.field, this.kind, this.writer.bytes, doc.seq, pending, new Map());
  }

  /**
   * Queue the run's write `written`, compiled against `read`: nothing when it changes nothing. A
   * `fresh` field, one this transaction started, has no admission row to read. The caller wakes
   * the sequencer once for every write that merged.
   */
  async write(
    ctx: MutationCtx,
    base: Base,
    read: Based,
    written: Value,
    fresh: boolean,
  ): Promise<"merge" | "none"> {
    base.verify(this.writer.bytes, this.field, read);
    const admission = fresh ? null : await this.#admission(ctx.db);
    const counter = (admission?.readyThrough ?? -1) + 1;
    const clock = admission?.clock ?? 0;
    const edits = Compile.edits(
      { field: this.field, kind: this.kind, base: read, written },
      this.writer,
      clock,
    );
    if (edits.length === 0) return "none";
    const changes = editBytes(edits);
    const record = await ctx.db.insert("records", {
      field: this.field,
      writer: Bytes.buffer(this.writer.bytes),
      hex: this.writer.hex,
      counter,
      base: read.base,
      clock,
      merged: true,
      changes: Bytes.buffer(changes),
      removed: read.text === undefined ? "" : Diff.removed(read.text, Record.parse(changes)),
      ...(read.fixes === undefined ? {} : { fixes: read.fixes }),
    });
    await ctx.db.insert("queue", { field: this.field, record, needs: read.needs });
    const fields = {
      readyThrough: counter,
      clock: clock + edits.reduce((sum, edit) => sum + minted(edit), 0),
      receipts: [],
    };
    if (admission === null)
      await ctx.db.insert("admissions", { writer: this.writer.hex, ...fields });
    else await ctx.db.patch(admission._id, fields);
    return "merge";
  }
}
