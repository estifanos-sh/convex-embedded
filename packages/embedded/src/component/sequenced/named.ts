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
    if (due.length === 0) return [];
    // What the queued records name, read once: one range, its rows a few a queued record.
    const named = new Map<string, number[]>();
    for await (const row of this.db
      .query("named")
      .withIndex("by_field_and_writer_and_clock", (q) => q.eq("field", field))) {
      const clocks = named.get(row.writer) ?? [];
      clocks.push(row.clock);
      named.set(row.writer, clocks);
    }
    const names = ([first, len]: readonly [Ident, number]): boolean => {
      const clocks = named.get(first.writer.hex);
      if (clocks === undefined) return false;
      let low = 0;
      let high = clocks.length;
      while (low < high) {
        const mid = (low + high) >> 1;
        if ((clocks[mid] as number) < first.clock) low = mid + 1;
        else high = mid;
      }
      return low < clocks.length && (clocks[low] as number) < first.clock + len;
    };
    const out: [Ident, number][] = [];
    /** Whether a queued record names an item of the gap so far: every run after it there stays. */
    let held = false;
    for (const { run, gap, fresh } of due) {
      if (fresh) held = false;
      held ||= gap.some(names);
      // The run itself, named, is a left origin the runs after it in the gap stand behind too.
      held ||= names(run);
      if (!held) out.push(run);
    }
    return out;
  }
}
