import { PENDING_COMMIT_TS, type ColValue } from "../storage/types";
import { commitTsPlaceholder } from "../lib/commit";
import { EmbeddedInvalidArgumentError } from "../lib/error";

const ID_SEP = "|";
const LOCAL_ID_SHAPE = /^[^|]+\|[0-9a-f]{32}$/;

/** The table a local id was minted for, or `undefined` for anything that is not a local id. */
export function owner(id: string): string | undefined {
  return LOCAL_ID_SHAPE.test(id) ? id.slice(0, id.indexOf(ID_SEP)) : undefined;
}

/** A value as a column holds it; `what` names the value in the refusal. */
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
