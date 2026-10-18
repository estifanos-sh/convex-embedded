import { ConvexError, type JSONValue } from "convex/values";
import { EMBEDDED_ERROR_CODES, EmbeddedError, type EmbeddedErrorCode } from "../lib/error";
import { ADMISSION_CODES, CAPABILITY_CODES } from "../lib/refusal";
import { Value } from "./value";

/** A handler's failure as the store records it, and back. */
export class Failure {
  static encode(error: unknown): string {
    if (error instanceof ConvexError) {
      try {
        return JSON.stringify({ data: Value.json(error.data), kind: "convex" });
      } catch {}
    }
    if (error instanceof EmbeddedError) {
      return JSON.stringify({
        code: error.code,
        kind: "error",
        message: error.message,
        name: error.name,
        ...(error.refusal === undefined ? {} : { refusal: error.refusal }),
        ...("data" in error ? { data: Value.json(error.data) } : {}),
      });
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
      return new EmbeddedError("EMBEDDED_RUNTIME", encoded);
    }
    const parsed =
      typeof value === "object" && value !== null && !Array.isArray(value) ? value : {};
    if (parsed.kind === "convex") return new ConvexError(Value.convex(parsed.data ?? null));
    const message = typeof parsed.message === "string" ? parsed.message : encoded;
    const code = Object.keys(EMBEDDED_ERROR_CODES).find(
      (known): known is EmbeddedErrorCode => known === parsed.code,
    );
    const refusal = [...ADMISSION_CODES, ...CAPABILITY_CODES].find(
      (known) => known === parsed.refusal,
    );
    const typed =
      code === undefined
        ? undefined
        : new EmbeddedError(code, message, {
            refusal,
            ...("data" in parsed ? { data: Value.convex(parsed.data ?? null) } : {}),
          });
    // An application's own error is the application's to type; it answers a retry as it was thrown.
    // oxlint-disable-next-line shape/no-untyped-error
    const error = typed ?? new Error(message);
    if (typeof parsed.name === "string" && parsed.name) error.name = parsed.name;
    return error;
  }
}
