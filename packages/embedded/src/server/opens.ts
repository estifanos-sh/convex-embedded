import { Value } from "../client/value";
import { reach } from "../contract/reach";
import { hostedError } from "../lib/error";
import { Hasher } from "../lib/digest";
import { Domain } from "../lib/domain";
import { Hex } from "../lib/hex";
import type { Call, Opened } from "../../../../docs/spec/fields/sealed.yaml";

const MARK = [0, 0x6f] as const;

/** {@link Opened} */
export class Opens {
  readonly #reads: Uint8Array[][] = [];
  /** {@link Call} */
  readonly #argued = new Set<string>();

  get count(): number {
    return this.#reads.length;
  }

  /** {@link Call} */
  argue(envelopes: readonly ArrayBuffer[]): void {
    const hasher = new Hasher(Domain.VALUE);
    for (const envelope of envelopes)
      this.#argued.add(
        Hex.encode(hasher.reset(Domain.VALUE).fixed(new Uint8Array(envelope)).finish()),
      );
  }

  /** {@link Call} */
  argued(envelope: ArrayBuffer): boolean {
    const hasher = new Hasher(Domain.VALUE);
    return this.#argued.has(Hex.encode(hasher.fixed(new Uint8Array(envelope)).finish()));
  }

  /** {@link Opened} */
  open(authored: unknown, compute: unknown): Promise<unknown> {
    const inputs = Value.clone(authored);
    if (!Array.isArray(inputs) || typeof compute !== "function")
      return Promise.reject(hostedError("EMBEDDED_INVALID_ARGUMENT", reach("open", "")));
    if (!inputs.some((input) => input instanceof ArrayBuffer)) {
      const value: unknown = Reflect.apply(compute, undefined, [inputs]);
      return Promise.resolve(value === undefined ? null : value);
    }
    const hasher = new Hasher(Domain.VALUE);
    this.#reads.push(
      inputs.flatMap((input) => {
        if (!(input instanceof ArrayBuffer)) return [];
        const opened = this.reads(input);
        if (opened !== undefined) return opened;
        const digest = hasher.reset(Domain.VALUE).fixed(new Uint8Array(input)).finish();
        return this.#argued.has(Hex.encode(digest)) ? [] : [digest];
      }),
    );
    const bytes = new Uint8Array(6);
    bytes.set(MARK);
    new DataView(bytes.buffer).setUint32(2, this.#reads.length - 1, true);
    return Promise.resolve(bytes.buffer);
  }

  /** {@link Opened} */
  unsealed(): void {
    if (this.count > 0) throw Opens.#unheld();
  }

  /** {@link Opened} */
  filled(value: unknown): void {
    const stack = [value];
    while (stack.length > 0) {
      const next = stack.pop();
      if (this.reads(next) !== undefined) throw Opens.#unheld();
      if (Array.isArray(next)) {
        const items: readonly unknown[] = next;
        stack.push(...items);
      } else if (typeof next === "object" && next !== null && !(next instanceof ArrayBuffer))
        stack.push(...Object.values(next));
    }
  }

  static #unheld(this: void): Error {
    return hostedError(
      "EMBEDDED_UNHELD",
      "ctx.open computes over sealed values on a member's device, which seals its result",
    );
  }

  /** {@link Opened} */
  reads(value: unknown): Uint8Array[] | undefined {
    if (!(value instanceof ArrayBuffer) || value.byteLength !== 6) return undefined;
    const bytes = new Uint8Array(value);
    if (bytes[0] !== MARK[0] || bytes[1] !== MARK[1]) return undefined;
    return this.#reads[new DataView(value).getUint32(2, true)];
  }
}
