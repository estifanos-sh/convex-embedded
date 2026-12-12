import type { PropertyValidators } from "convex/values";

import { EmbeddedError, hostedError, unsuited } from "../lib/error";
import { Reader } from "../lib/reader";
import { readHeader, readNamed } from "../lib/sealed";
import { Suite } from "../lib/suite";
import { sealedArguments } from "../schema/meta";
import type { Redacted, Suited } from "../../../../docs/spec/fields/sealed.yaml";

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

  /** {@link Redacted}, {@link Suited}: refuses an argument at a sealed path that is not an envelope. */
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
      const bytes = new Uint8Array(value);
      if (Suite.decode(bytes) === undefined)
        throw unsuited("A sealed argument names a suite this version does not read.");
      const input = new Reader(bytes);
      readHeader(input);
      readNamed(input);
      input.take(TAG);
      return true;
    } catch (error) {
      if (error instanceof EmbeddedError) return false;
      throw error;
    }
  }
}
