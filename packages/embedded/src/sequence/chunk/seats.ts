/**
 * The chunks a fold's finish split off a directory's, seated in it once at the finish's end
 * (`Directory.seat`). `Seats` in `crates/sequence/src/chunk/directory.rs` is the same.
 */
import type { Directory, Shelf } from "./directory";
import type { Inc } from "./key";

export class Seats<F> {
  readonly made = new Map<Inc, Shelf<F>>();
  readonly after = new Map<Inc, Inc[]>();

  /** A chunk split after `number`, the new one holding names from `made`'s first. */
  split(number: Inc, made: Shelf<F>): void {
    const after = this.after.get(number);
    if (after === undefined) this.after.set(number, [made.number]);
    else after.push(made.number);
    this.made.set(made.number, made);
  }

  /** The chunk `number` names, one split off in this finish or one `directory` holds. */
  shelf<N>(directory: Directory<F, N>, number: Inc): Shelf<F> {
    return this.made.get(number) ?? directory.shelf(number);
  }
}
