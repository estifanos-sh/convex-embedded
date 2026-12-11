import { PENDING_COMMIT_TS, type ColValue } from "../storage/types";
import { commitTsPlaceholder } from "../lib/commit";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import type { Sorted } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Sorted} */
export function column(value: unknown, what = "indexed column value"): ColValue {
  if (value === undefined || value === null) return value;
  if (value === commitTsPlaceholder || value === PENDING_COMMIT_TS) return PENDING_COMMIT_TS;
  switch (typeof value) {
    case "string":
    case "number":
    case "bigint":
    case "boolean":
      return value;
    default:
      throw new EmbeddedInvalidArgumentError(
        `${what} is not supported: ${JSON.stringify(value) ?? typeof value}`,
      );
  }
}
