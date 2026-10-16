import type { Id as Ident } from "../../sequence/id";
import { decodeResolved } from "../../sequence/op";
import type { Id, MutationCtx } from "../server";
import { Bytes } from "./bytes";
import type { Due } from "./drops";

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
      if (edit.form.kind === "mark")
        ids.push(edit.form.edit.range.first, edit.form.edit.range.last);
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

  /**
   * The runs of `due` no queued record names an id of, nor names as an origin an item of the gap
   * before it (§8.2 rule 2 and the gap rule): a queued insert's left origin there may place it
   * reading through the run, so it stays until that record is placed.
   */
  async free(field: string, due: readonly Due[]): Promise<[Ident, number][]> {
    const out: [Ident, number][] = [];
    for (const { run, gap } of due) {
      let named = false;
      for (const [first, len] of [run, ...gap]) {
        named = await this.#names(field, first, len);
        if (named) break;
      }
      if (!named) out.push(run);
    }
    return out;
  }

  /** Whether a queued record names an id of `first..first + len`. */
  async #names(field: string, first: Ident, len: number): Promise<boolean> {
    const row = await this.db
      .query("named")
      .withIndex("by_field_and_writer_and_clock", (q) =>
        q
          .eq("field", field)
          .eq("writer", first.writer.hex)
          .gte("clock", first.clock)
          .lt("clock", first.clock + len),
      )
      .first();
    return row !== null;
  }
}
