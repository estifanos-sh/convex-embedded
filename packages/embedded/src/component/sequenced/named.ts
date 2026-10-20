import type { Id as Ident } from "../../sequence/id";
import type { Edit } from "../../sequence/v2/ops";
import type { MutationCtx } from "../server";

/** An id a queued text record names: its writer, in hex, and clock. */
export interface Name {
  readonly writer: string;
  readonly clock: number;
}

/**
 * The ids queued text records name (docs/laws/retention.md): a tombstone an unresolved record names
 * as its left origin or a range's end is never dropped. Each record's ride on its queue row, so they
 * leave with it when it is placed, and a batch reads them only for the runs it would drop.
 */
export class Named {
  /** The ids a text record's `edits` name, each once. */
  static of(this: void, edits: readonly Edit[]): Name[] {
    const ids = new Map<string, Name>();
    const name = (id: Ident | undefined) => {
      if (id !== undefined) ids.set(id.key, { writer: id.writer.hex, clock: id.clock });
    };
    for (const { form } of edits) {
      if (form.kind === "mark") [form.edit.range.first, form.edit.range.last].forEach(name);
      if (form.kind !== "text") continue;
      if (form.edit.kind === "insert") name(form.edit.left);
      else [form.edit.range.first, form.edit.range.last].forEach(name);
    }
    return [...ids.values()];
  }

  /** The runs of `due` no queued record names an id of. */
  static async free(
    this: void,
    db: MutationCtx["db"],
    field: string,
    due: readonly [Ident, number][],
  ): Promise<[Ident, number][]> {
    if (due.length === 0) return [];
    // What the queued records name, read once: one range, a row a queued record.
    const named = new Map<string, number[]>();
    for await (const entry of db.query("queue").withIndex("by_field", (q) => q.eq("field", field)))
      for (const { writer, clock } of entry.named ?? []) {
        const clocks = named.get(writer) ?? [];
        clocks.push(clock);
        named.set(writer, clocks);
      }
    for (const clocks of named.values()) clocks.sort((a, b) => a - b);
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
    return due.filter((run) => !names(run));
  }
}
