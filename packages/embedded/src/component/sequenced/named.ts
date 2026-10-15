import type { Id as Ident } from "../../sequence/id";
import { decodeResolved } from "../../sequence/op";
import type { Id, MutationCtx } from "../server";
import { Bytes } from "./bytes";

/**
 * The ids queued text records name (architecture v2 §8.2 rule 2): a tombstone an unresolved
 * record names as an origin or a range's end is never dropped, since a drop would move what the
 * record reads through it (FIX 2) and so where it lands. Filed when a record is queued and
 * unfiled when it is placed, so a batch asks only about the runs it would drop, one range a run.
 */
export class Named {
  constructor(private readonly db: MutationCtx["db"]) {}

  /** File the ids record `record`'s text edits (`changes`) name. */
  async file(field: string, record: Id<"records">, changes: ArrayBuffer): Promise<void> {
    const ids: Ident[] = [];
    for (const edit of decodeResolved(Bytes.of(changes))) {
      if (edit.form.kind !== "text") continue;
      const text = edit.form.edit;
      if (text.kind === "insert") {
        if (text.left !== undefined) ids.push(text.left);
        if (text.right !== undefined) ids.push(text.right);
      } else ids.push(text.range.first, text.range.last);
    }
    for (const id of ids)
      await this.db.insert("named", { field, writer: id.writer.hex, clock: id.clock, record });
  }

  /** Unfile the ids record `record` named, once placed. */
  async unfile(record: Id<"records">): Promise<void> {
    for await (const row of this.db
      .query("named")
      .withIndex("by_record", (q) => q.eq("record", record)))
      await this.db.delete(row._id);
  }

  /** The runs of `runs` (first id, length) no queued record names an id of. */
  async free(field: string, runs: readonly [Ident, number][]): Promise<[Ident, number][]> {
    const out: [Ident, number][] = [];
    for (const [first, len] of runs) {
      const named = await this.db
        .query("named")
        .withIndex("by_field_and_writer_and_clock", (q) =>
          q
            .eq("field", field)
            .eq("writer", first.writer.hex)
            .gte("clock", first.clock)
            .lt("clock", first.clock + len),
        )
        .first();
      if (named === null) out.push([first, len]);
    }
    return out;
  }
}
