import { hostedError } from "../lib/error";
import { Hasher } from "../lib/digest";
import { Domain } from "../lib/domain";
import type { Opened } from "../../../../docs/spec/fields/sealed.yaml";

const MARK = [0, 0x6f] as const;

/** {@link Opened} */
export class Opens {
  readonly #reads: Uint8Array[][] = [];

  get count(): number {
    return this.#reads.length;
  }

  /** {@link Opened} */
  open(inputs: unknown): Promise<ArrayBuffer> {
    if (!Array.isArray(inputs))
      return Promise.reject(
        hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "ctx.open takes an array of values and a function.",
        ),
      );
    const hasher = new Hasher(Domain.VALUE);
    this.#reads.push(
      inputs.flatMap((input) =>
        input instanceof ArrayBuffer
          ? [hasher.reset(Domain.VALUE).fixed(new Uint8Array(input)).finish()]
          : [],
      ),
    );
    const bytes = new Uint8Array(6);
    bytes.set(MARK);
    new DataView(bytes.buffer).setUint32(2, this.#reads.length - 1, true);
    return Promise.resolve(bytes.buffer);
  }

  /** {@link Opened} */
  unsealed(): void {
    if (this.count > 0)
      throw hostedError(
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
