import type { PropertyValidators } from "convex/values";

import { EmbeddedError, hostedError } from "../lib/error";
import { Reader } from "../lib/reader";
import { readHeader, readNamed } from "../lib/sealed";
import { sealedArguments } from "../schema/meta";
import type { Redacted } from "../../../../docs/spec/fields/sealed.yaml";

/** The one envelope layout every reader reads (docs/spec/fields/sealed.yaml, Frozen). */
const VERSION = 1;
const TAG = 16;

/**
 * A replicated mutation's sealed arguments ({@link Redacted}): Convex registers each as `v.any()`
 * (`redactedFields`), so its own argument validation never prints a value a plain caller passed,
 * and each is decoded as an envelope before the handler runs, refused without quoting what it
 * held.
 */
export class SealedArgs {
  readonly #names: readonly string[];

  constructor(private readonly fields: PropertyValidators) {
    this.#names = Object.entries(sealedArguments(fields))
      .filter(([, sealing]) => !sealing.file)
      .map(([name]) => name);
  }

  /** {@link Redacted}: refuses an argument at a sealed path that is not an envelope. */
  ensure(authored: Record<string, unknown>): void {
    for (const name of this.#names) {
      const value = authored[name];
      if (value === undefined && this.fields[name]?.isOptional === "optional") continue;
      if (SealedArgs.#envelope(value)) continue;
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Argument ${name} is a sealed field: an Embedded client seals it at the call, and any other value is refused unread.`,
      );
    }
  }

  static #envelope(this: void, value: unknown): boolean {
    if (!(value instanceof ArrayBuffer)) return false;
    try {
      const input = new Reader(new Uint8Array(value));
      if (readHeader(input).version !== VERSION) return false;
      readNamed(input);
      input.take(TAG);
      return true;
    } catch (error) {
      if (error instanceof EmbeddedError) return false;
      throw error;
    }
  }
}
