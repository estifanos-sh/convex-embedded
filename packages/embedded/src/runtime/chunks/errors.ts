import { ConvexError, type Value } from "convex/values";

import { decodeValue } from "../context/values";
import type { Rethrown } from "../../../../../docs/spec/errors/codes.yaml";

export { hostedFailure } from "../../lib/error";

/** {@link Rethrown} */
export function rethrown(error: unknown): unknown {
  if (!(error instanceof Error) || error instanceof ConvexError || !("data" in error)) return error;
  const data = decodeValue(error.data);
  if (data === undefined) return error;
  if (error.message === "ConvexError") return new ConvexError(data);
  const thrown = new ConvexError<Value>(error.message);
  thrown.data = data;
  return thrown;
}
