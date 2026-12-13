import type { Value } from "convex/values";

import { valueObject } from "../sequence/values";
import type { Respelled as Law } from "../../../../docs/spec/fields/lineage.yaml";

/** {@link Law} */
export class Respelled {
  constructor(private readonly hosted: (id: string) => string | undefined) {}

  written(value: Value): Value {
    return this.#walk(value, false);
  }

  /** {@link Law} */
  beside(value: Value): Value {
    return this.#walk(value, true);
  }

  #walk(held: Value, beside: boolean): Value {
    if (typeof held === "string") return this.hosted(held) ?? held;
    if (Array.isArray(held)) {
      let changed = false;
      const items = held.flatMap((item): Value[] => {
        if (typeof item === "string") {
          const hosted = this.hosted(item);
          if (hosted === undefined) return [item];
          changed = true;
          return beside ? [hosted, item] : [hosted];
        }
        const next = this.#walk(item, beside);
        changed ||= next !== item;
        return [next];
      });
      return changed ? items : held;
    }
    const fields = valueObject(held);
    if (fields === undefined) return held;
    let changed = false;
    const out: Record<string, Value> = {};
    for (const [key, item] of Object.entries(fields)) {
      if (item === undefined) continue;
      const next = this.#walk(item, beside);
      const name = this.hosted(key) ?? key;
      changed ||= next !== item || name !== key;
      out[name] = next;
    }
    return changed ? out : held;
  }
}
