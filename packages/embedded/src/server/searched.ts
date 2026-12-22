import type { JSONValue } from "convex/values";

import { Value } from "../client/value";
import { record } from "../lib/record";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";

/** {@link Grown} */
export class Searched {
  /** {@link Grown} */
  static decode(this: void, built: unknown): JSONValue | undefined {
    const filters = record(built)?.filters;
    if (!Array.isArray(filters)) return undefined;
    const [first, ...rest]: unknown[] = filters;
    const search = record(first);
    if (
      search?.type !== "Search" ||
      typeof search.fieldPath !== "string" ||
      typeof search.value !== "string"
    )
      return undefined;
    const spelled: JSONValue[] = [["Search", search.fieldPath, search.value]];
    for (const each of rest) {
      const eq = record(each);
      if (eq?.type !== "Eq" || typeof eq.fieldPath !== "string" || eq.value === undefined)
        return undefined;
      spelled.push(["Eq", eq.fieldPath, Value.decodeJson(eq.value)]);
    }
    return spelled;
  }
}
