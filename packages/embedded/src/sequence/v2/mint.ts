/**
 * The one mint walk ({@link Resolved}): a record mints from its clock in one walk, its fields in
 * record order, each field's edits in order, and in each edit its inserted scalars, placed items
 * and move placements in order. The `k`-th minted id is `writer ‖ (clock + k)`.
 * `crates/sequence/src/v2/mint.rs` is the same.
 */
import { Id, type Writer } from "../id";
import type { Edit } from "../op";
import type { Resolved } from "../../../../../docs/spec/fields/merge.yaml";

export class Mint {
  constructor(
    readonly writer: Writer,
    public clock: number,
  ) {}

  /** The first of `count` ids, the walk moved past them. */
  take(count: number): Id {
    const first = new Id(this.writer, this.clock);
    this.clock += count;
    return first;
  }

  /**
   * The write law's changes (`Diff`) name the items their own places mint in a walk that skips
   * moves; a record mints in this one walk, a key for every move too. Each id the changes mint is
   * renumbered to it, wherever they name it.
   */
  static renumber(this: void, changes: readonly Edit[], writer: Writer, clock: number): Edit[] {
    const ids = new Map<string, Id>();
    let old = clock;
    let fresh = clock;
    for (const edit of changes) {
      const change = edit.change;
      let count: number;
      if (change.kind === "insert") count = Array.from(change.text).length;
      else if (change.kind === "place") count = change.values.length;
      else {
        if (change.kind === "move") fresh += 1;
        continue;
      }
      if (old !== fresh)
        for (let offset = 0; offset < count; offset++)
          ids.set(new Id(writer, old + offset).key, new Id(writer, fresh + offset));
      old += count;
      fresh += count;
    }
    if (ids.size === 0) return [...changes];
    const rename = (id: Id): Id => ids.get(id.key) ?? id;
    const renamed = (id: Id | undefined): Id | undefined =>
      id === undefined ? undefined : rename(id);
    return changes.map((edit) => {
      const path = edit.path.map((step) => ("item" in step ? { item: rename(step.item) } : step));
      const change = edit.change;
      switch (change.kind) {
        case "place":
          return { path, change: { ...change, parent: renamed(change.parent) } };
        case "retract":
          return {
            path,
            change: { ...change, parent: renamed(change.parent), id: rename(change.id) },
          };
        case "move":
          return {
            path,
            change: {
              ...change,
              from: renamed(change.from),
              to: renamed(change.to),
              id: rename(change.id),
            },
          };
        default:
          return { path, change };
      }
    });
  }
}
