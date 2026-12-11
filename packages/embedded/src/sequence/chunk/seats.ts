import type { Directory, Shelf } from "./directory";
import type { Inc } from "./key";

export class Seats<F> {
  readonly made = new Map<Inc, Shelf<F>>();
  readonly after = new Map<Inc, Inc[]>();

  split(number: Inc, made: Shelf<F>): void {
    const after = this.after.get(number);
    if (after === undefined) this.after.set(number, [made.number]);
    else after.push(made.number);
    this.made.set(made.number, made);
  }

  shelf<N>(directory: Directory<F, N>, number: Inc): Shelf<F> {
    return this.made.get(number) ?? directory.shelf(number);
  }
}
