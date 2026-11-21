import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { Values } from "../../sequence/values";

/** The index key of the last document a collect step deleted, whose next step resumes at it. */
export class Resumed {
  private constructor(private readonly key: NonNullable<ReturnType<typeof Values.object>>) {}

  static decode(this: void, value: Value | undefined): Resumed | undefined {
    const key = Values.object(value);
    return key === undefined ? undefined : new Resumed(key);
  }

  number(name: string): number {
    const held = this.key[name];
    if (typeof held !== "number") throw new EmbeddedInvariantError(`collect: no number ${name}`);
    return held;
  }

  bigint(name: string): bigint {
    const held = this.key[name];
    if (typeof held !== "bigint") throw new EmbeddedInvariantError(`collect: no int64 ${name}`);
    return held;
  }

  string(name: string): string {
    const held = this.key[name];
    if (typeof held !== "string") throw new EmbeddedInvariantError(`collect: no text ${name}`);
    return held;
  }
}
