import { ByteReader } from "../../merge/bytes";
import { IdentityError, unhex } from "../../merge/identity";
import { type AuthoredOperation, decodeAuthored } from "../../merge/operation";
import { Refusal } from "../../merge/refusal";
import { Finding } from "./tree";

const DIGITS = /^(0|[1-9][0-9]*)$/;

/**
 * One operation a values entry holds: the height its group was placed at, its identity, its wire
 * bytes, for a mark its author's clock, which is what its run is resolved against, and for an
 * operation that places an item in a sequence or text its place in the order's leaves.
 */
export class Held {
  constructor(
    readonly height: bigint,
    readonly id: string,
    readonly bytes: string,
    /** A mark's; a mark places no item, so an entry holds a clock or a place, never both. */
    readonly clock?: readonly (readonly [string, string])[],
    readonly place?: string,
  ) {}

  static encode(this: void, held: readonly Held[]): string {
    return JSON.stringify(
      held
        .toSorted((left, right) => (left.id < right.id ? -1 : 1))
        .map(({ height, id, bytes, clock, place }) =>
          clock !== undefined
            ? [`${height}`, id, bytes, clock]
            : place === undefined
              ? [`${height}`, id, bytes]
              : [`${height}`, id, bytes, place],
        ),
    );
  }

  static decode(this: void, payload: string): Held[] {
    const parsed: unknown = JSON.parse(payload);
    if (!Array.isArray(parsed) || parsed.length === 0) {
      throw new Finding("arena value entry is malformed");
    }
    return parsed.map((entry: unknown): Held => {
      const [height, id, bytes, fourth, ...rest]: unknown[] = Array.isArray(entry) ? entry : [];
      // A mark keeps its author's clock there, an operation that places an item its place.
      const clock = typeof fourth === "string" ? undefined : fourth;
      const place = typeof fourth === "string" ? fourth : undefined;
      const leaves = Array.isArray(clock)
        ? clock.map((leaf: unknown) => {
            const [actor, counter, ...more]: unknown[] = Array.isArray(leaf) ? leaf : [];
            return typeof actor === "string" && typeof counter === "string" && more.length === 0
              ? ([actor, counter] as const)
              : undefined;
          })
        : [];
      if (
        typeof height !== "string" ||
        !DIGITS.test(height) ||
        typeof id !== "string" ||
        typeof bytes !== "string" ||
        (clock !== undefined && !Array.isArray(clock)) ||
        rest.length > 0
      ) {
        throw new Finding("arena value entry is malformed");
      }
      const held = leaves.flatMap((leaf) => (leaf === undefined ? [] : [leaf]));
      if (held.length !== leaves.length) throw new Finding("arena value entry is malformed");
      return new Held(BigInt(height), id, bytes, clock === undefined ? undefined : held, place);
    });
  }

  /** The place the entry `payload` holds for the operation `id`, if it holds one. */
  static place(this: void, payload: string, id: string): string | undefined {
    return Held.decode(payload).find((held) => held.id === id)?.place;
  }

  /** This operation at `place`. */
  at(place: string): Held {
    return new Held(this.height, this.id, this.bytes, this.clock, place);
  }

  /** The operation it holds, decoded by the wire codec that encoded it. */
  get operation(): AuthoredOperation {
    try {
      const reader = new ByteReader(unhex(this.bytes));
      const authored = decodeAuthored(reader);
      if (reader.rest.length === 0) return authored;
    } catch (error) {
      if (!(error instanceof Refusal || error instanceof IdentityError)) throw error;
    }
    throw new Finding(`arena operation ${this.id} is malformed`);
  }
}
