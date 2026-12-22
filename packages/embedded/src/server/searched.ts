import type { JSONValue } from "convex/values";

import { Value } from "../client/value";
import { record } from "../lib/record";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";

/** {@link Grown} */
export class Searched {
  /** {@link Grown} */
  static decode(this: void, built: unknown): JSONValue | undefined {
    const filters = record(built)?.filters;
    return Array.isArray(filters) ? Value.decodeJson(filters) : undefined;
  }
}
