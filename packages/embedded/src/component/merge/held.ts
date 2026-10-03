import { ByteReader } from "../../merge/bytes";
import { IdentityError, unhex } from "../../merge/identity";
import { type AuthoredOperation, decodeAuthored } from "../../merge/operation";
import { Refusal } from "../../merge/refusal";
import { Finding } from "./tree";

const DIGITS = /^(0|[1-9][0-9]*)$/;
/** Hex characters of an operation an entry keeps inline; a longer one is kept in pieces beside. */
const INLINE = 2048;
/** Hex characters of one piece of an operation kept beside its entry. */
const PIECE = 200_000;

/**
 * One operation a values entry holds: the height its group was placed at, its identity, its wire
 * bytes, for a mark the root of its author's context, which is what its run is resolved against,
 * and for an operation that places an item in a sequence or text its place in the order's leaves.
 */
export class Held {
  constructor(
    readonly height: bigint,
    readonly id: string,
    readonly bytes: string,
    /** A mark's; a mark places no item, so an entry holds a context or a place, never both. */
    readonly context?: string,
    readonly place?: string,
    /** A mark's window, frozen as its author held the text (`Window`), beside its context. */
    readonly window?: string,
  ) {}

  static encode(this: void, held: readonly Held[]): string {
    return JSON.stringify(
      held
        .toSorted((left, right) => (left.id < right.id ? -1 : 1))
        .map(({ height, id, bytes, context, place, window }) =>
          context !== undefined
            ? [`${height}`, id, bytes, window === undefined ? [context] : [context, window]]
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
      // A mark keeps its author's context root there, alone in an array; an operation that
      // places an item its place.
      const context = Array.isArray(fourth) ? fourth : undefined;
      const place = typeof fourth === "string" ? fourth : undefined;
      const [root, window, ...more]: unknown[] = context ?? [];
      if (
        typeof height !== "string" ||
        !DIGITS.test(height) ||
        typeof id !== "string" ||
        typeof bytes !== "string" ||
        (fourth !== undefined && context === undefined && place === undefined) ||
        (context !== undefined &&
          (typeof root !== "string" ||
            (window !== undefined && typeof window !== "string") ||
            more.length > 0)) ||
        rest.length > 0
      ) {
        throw new Finding("arena value entry is malformed");
      }
      return new Held(
        BigInt(height),
        id,
        bytes,
        typeof root === "string" ? root : undefined,
        place,
        typeof window === "string" ? window : undefined,
      );
    });
  }

  /**
   * The values entries an operation's `bytes` are kept in: inline, the bytes themselves, and past
   * `INLINE` hex characters, `@` and a count of pieces, each a `["bytes", id, index]` entry, so an
   * entry stays small however many contributions a slot holds or however large one is.
   */
  static pieces(
    this: void,
    id: string,
    bytes: string,
  ): { inline: string; pieces: [string, string][] } {
    if (bytes.length <= INLINE) return { inline: bytes, pieces: [] };
    const pieces: [string, string][] = [];
    for (let at = 0; at < bytes.length; at += PIECE) {
      pieces.push([JSON.stringify(["bytes", id, pieces.length]), bytes.slice(at, at + PIECE)]);
    }
    return { inline: `@${pieces.length}`, pieces };
  }

  /** The keys of the pieces this operation's bytes are kept in, none when they are inline. */
  get kept(): string[] {
    if (!this.bytes.startsWith("@")) return [];
    const count = Number(this.bytes.slice(1));
    if (!Number.isSafeInteger(count) || count <= 0)
      throw new Finding(`arena operation ${this.id} is malformed`);
    return Array.from({ length: count }, (_, index) => JSON.stringify(["bytes", this.id, index]));
  }

  /** This operation with its bytes whole, reading the pieces kept beside its entry with `read`. */
  async whole(read: (key: string) => Promise<string | undefined>): Promise<Held> {
    const kept = this.kept;
    if (kept.length === 0) return this;
    const pieces = await Promise.all(kept.map(read));
    if (pieces.some((piece) => piece === undefined))
      throw new Finding(`arena operation ${this.id} is missing a piece`);
    return new Held(this.height, this.id, pieces.join(""), this.context, this.place, this.window);
  }

  /** The place the entry `payload` holds for the operation `id`, if it holds one. */
  static place(this: void, payload: string, id: string): string | undefined {
    return Held.decode(payload).find((held) => held.id === id)?.place;
  }

  /** This operation at `place`. */
  at(place: string): Held {
    return new Held(this.height, this.id, this.bytes, this.context, place, this.window);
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
