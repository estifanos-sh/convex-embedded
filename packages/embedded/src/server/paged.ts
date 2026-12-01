import { type Validator, v } from "convex/values";

import { LIMITS } from "../lib/limits";
import type { Sent } from "../../../../docs/spec/sync/push.yaml";

/** `item`'s list as {@link Paged} sends it. */
export const pagedValidator = <T, Field extends string>(item: Validator<T, "required", Field>) =>
  v.array(v.array(item));

/**
 * {@link Sent}: a list as pages of at most Convex's 8,192 items an array, so no count of rows,
 * fields or items a record writes fails its call untyped where plain Convex applies the record.
 */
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
