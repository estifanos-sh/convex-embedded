import { CommitTsPlaceholder, type Value } from "convex/values";
import type { Exported } from "../../../../docs/spec/runtime/schema.yaml";

/** {@link Exported} */
export function fieldValue(document: Value | undefined, field: string): Value | undefined {
  let cursor = document;
  for (const segment of field.split(".")) {
    cursor =
      typeof cursor === "object" &&
      cursor !== null &&
      !Array.isArray(cursor) &&
      !(cursor instanceof ArrayBuffer) &&
      !(cursor instanceof CommitTsPlaceholder) &&
      Object.hasOwn(cursor, segment)
        ? cursor[segment]
        : undefined;
  }
  return cursor;
}
