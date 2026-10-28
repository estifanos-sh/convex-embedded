import type { Id as Ident } from "../../sequence/id";
import type { Edit } from "../../sequence/v2/ops";
import type { Id, MutationCtx } from "../server";
import type { Named as NamedLaw } from "../../../../../docs/spec/fields/drops.yaml";

/** An id a queued text record names: its writer, in hex, and clock. */
export interface Name {
  readonly writer: string;
  readonly clock: number;
}

/**
 * The ids queued text records name ({@link NamedLaw}): a tombstone an unresolved record names
 * as its left origin or a range's end is never dropped. Each is a `queueNames` row beside its queue
 * row, so they leave with it when it is placed, and a batch reads them only for the runs it would
 * drop.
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

  /** The names of a queue row, which leave with it. */
  static async release(this: void, db: MutationCtx["db"], entry: Id<"queue">): Promise<void> {
    for await (const name of db
      .query("queueNames")
      .withIndex("by_entry", (q) => q.eq("entry", entry)))
      await db.delete(name._id);
  }

  /** The runs of `due` no queued record names an id of. */
  static async free(
    this: void,
    db: MutationCtx["db"],
    field: string,
    due: readonly [Ident, number][],
  ): Promise<[Ident, number][]> {
    const free: [Ident, number][] = [];
    for (const run of due) {
      const [first, len] = run;
      const named = await db
        .query("queueNames")
        .withIndex("by_field_and_writer_and_clock", (q) =>
          q
            .eq("field", field)
            .eq("writer", first.writer.hex)
            .gte("clock", first.clock)
            .lt("clock", first.clock + len),
        )
        .first();
      if (named === null) free.push(run);
    }
    return free;
  }
}
