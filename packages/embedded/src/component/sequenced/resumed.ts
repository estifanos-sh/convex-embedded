import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { valueObject } from "../../sequence/values";

export class Resumed {
  private constructor(private readonly key: NonNullable<ReturnType<typeof valueObject>>) {}

  static decode(this: void, value: Value | undefined): Resumed | undefined {
    const key = valueObject(value);
    return key === undefined ? undefined : new Resumed(key);
  }

  number(name: string): number {
    const held = this.key[name];
    if (typeof held !== "number") throw new EmbeddedInvariantError(`collect: no number ${name}`);
    return held;
  }

  value(name: string): Value {
    const held = this.key[name];
    if (held === undefined) throw new EmbeddedInvariantError(`collect: no ${name}`);
    return held;
  }
}
