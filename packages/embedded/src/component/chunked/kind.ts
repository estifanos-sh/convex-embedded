/**
 * A field's declared kind as an application's call carries it: plain JSON, decoded once at the
 * component's boundary.
 */
import { v } from "convex/values";

import { EmbeddedInvalidArgumentError } from "../../lib/error";
import type { Kind } from "../../sequence/schema";

export const kindValidator = () => v.any();

export function decodeKind(input: unknown): Kind | undefined {
  if (typeof input !== "object" || input === null || !("kind" in input)) return undefined;
  const kind = input.kind;
  switch (kind) {
    case "text":
    case "rich":
    case "set":
    case "count":
    case "cell":
    case "value":
      return { kind };
    case "list":
    case "tree": {
      const item = "item" in input ? decodeKind(input.item) : undefined;
      return item === undefined ? undefined : { kind, item };
    }
    case "map": {
      if (!("fields" in input) || !Array.isArray(input.fields)) return undefined;
      const fields: (readonly [string, Kind])[] = [];
      for (const each of input.fields) {
        if (!Array.isArray(each) || each.length !== 2) return undefined;
        const [key, nested] = each;
        const inner = decodeKind(nested);
        if (typeof key !== "string" || inner === undefined) return undefined;
        fields.push([key, inner]);
      }
      return { kind, fields };
    }
    default:
      return undefined;
  }
}

/** {@link decodeKind}, a call's kind it cannot read refused. */
export function ensureKind(input: unknown): Kind {
  const kind = decodeKind(input);
  if (kind === undefined) throw new EmbeddedInvalidArgumentError("chunked: an undeclared kind");
  return kind;
}
