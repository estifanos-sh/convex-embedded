import { type Dot, NOBODY } from "./rows";
import type { Filter } from "../../../../../docs/spec/fields/merge.yaml";

/** {@link Filter} */
export class Seen {
  constructor(
    public through: readonly number[] | undefined,
    public own: Dot,
    readonly unknown: readonly number[],
  ) {}

  static all(): Seen {
    return new Seen(undefined, NOBODY, []);
  }

  get whole(): boolean {
    return this.through === undefined;
  }

  knows(dot: Dot): boolean {
    if (
      (dot.writer === this.own.writer && dot.counter === this.own.counter) ||
      this.through === undefined
    )
      return true;
    const known = this.through[dot.writer];
    return known !== undefined && dot.counter <= known;
  }
}
