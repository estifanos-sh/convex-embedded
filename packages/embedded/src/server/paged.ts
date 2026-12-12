import { type Validator, v } from "convex/values";

import { LIMITS } from "../lib/limits";
import type { Sent } from "../../../../docs/spec/sync/push.yaml";

export const pagedValidator = <T, Field extends string>(item: Validator<T, "required", Field>) =>
  v.array(v.array(item));

/** {@link Sent} */
export class Paged {
  static encode<T>(this: void, items: readonly T[]): T[][] {
    const pages: T[][] = [];
    for (let at = 0; at < items.length; at += LIMITS.arrayItems)
      pages.push(items.slice(at, at + LIMITS.arrayItems));
    return pages;
  }

  static decode<T>(this: void, pages: readonly (readonly T[])[]): T[] {
    return pages.flat();
  }
}
