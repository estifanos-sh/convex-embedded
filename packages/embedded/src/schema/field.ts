import { CommitTsPlaceholder, type Value } from "convex/values";

/**
 * The value at the dotted `field` path of `document`, or `undefined` where the path leaves an
 * object, as convex-backend reads a field path: an array, bytes or a scalar holds no field.
 */
export function fieldValue(document: Value | undefined, field: string): Value | undefined {
  let cursor = document;
  for (const segment of field.split(".")) {
    cursor =
      typeof cursor === "object" &&
      cursor !== null &&
      !Array.isArray(cursor) &&
      !(cursor instanceof ArrayBuffer) &&
      !(cursor instanceof CommitTsPlaceholder)
        ? cursor[segment]
        : undefined;
  }
  return cursor;
}
