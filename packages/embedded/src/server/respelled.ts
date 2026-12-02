import type { Value } from "convex/values";

import { Values } from "../sequence/values";
import type { Respelled as Law } from "../../../../docs/spec/fields/lineage.yaml";

/**
 * {@link Law}: a held value as a handler handed hosted ids writes it, each id a replica minted
 * that `hosted` names the row of spelled by that row's hosted id.
 */
export class Respelled {
  constructor(private readonly hosted: (id: string) => string | undefined) {}

  /** `value` with each such id hosted. */
  written(value: Value): Value {
    return this.#walk(value, false);
  }

  /** `value` with each list item such an id is preceded by its hosted spelling: the state a
   * correction to {@link written} passes through, so the item it puts takes a key just before the
   * one it replaces and what a record placed after that one stays after it. */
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
    const fields = Values.object(held);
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
