import { EmbeddedInvariantError } from "../../lib/error";
import type { Minter, Who } from "./key";

export const namedPlace = (who: Who): number | undefined =>
  typeof who === "number" ? undefined : who.named;

export class Author {
  constructor(
    readonly who: Who,
    readonly minter: Minter,
  ) {}

  static device(who: Who): Author {
    return new Author(who, "device");
  }

  static deployment(who: Who): Author {
    return new Author(who, "deployment");
  }

  order(other: Author): number {
    const a = this.who;
    const b = other.who;
    if (typeof a === "number" && typeof b === "number") {
      if (a !== b) return a < b ? -1 : 1;
    } else if (typeof a === "number") return -1;
    else if (typeof b === "number") return 1;
    else if (a.named !== b.named) return a.named < b.named ? -1 : 1;
    return this.minter === other.minter ? 0 : this.minter === "device" ? -1 : 1;
  }

  get own(): boolean {
    return namedPlace(this.who) === 0;
  }

  resolved(names: readonly number[]): Author {
    const place = namedPlace(this.who);
    if (place === undefined) return this;
    const index = names[place];
    if (index === undefined)
      throw new EmbeddedInvariantError(`sequence: a name at place ${place}, past its call's table`);
    return new Author(index, this.minter);
  }
}
