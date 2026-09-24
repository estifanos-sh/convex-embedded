import { ConvexError, jsonToConvex, type JSONValue } from "convex/values";
import { Value } from "./value";

/** A handler's failure as the store records it, and back. */
export class Failure {
  static encode(error: unknown): string {
    if (error instanceof ConvexError) {
      try {
        return JSON.stringify({ data: Value.json(error.data), kind: "convex" });
      } catch {}
    }
    if (error instanceof Error) {
      return JSON.stringify({ kind: "error", message: error.message, name: error.name });
    }
    return JSON.stringify({ kind: "error", message: String(error), name: "Error" });
  }

  static decode(encoded: string): Error {
    let value: JSONValue;
    try {
      value = Value.parse(encoded);
    } catch {
      return new Error(encoded);
    }
    const parsed =
      typeof value === "object" && value !== null && !Array.isArray(value) ? value : {};
    if (parsed.kind === "convex") return new ConvexError(jsonToConvex(parsed.data ?? null));
    const error = new Error(typeof parsed.message === "string" ? parsed.message : encoded);
    if (typeof parsed.name === "string" && parsed.name) error.name = parsed.name;
    return error;
  }
}
