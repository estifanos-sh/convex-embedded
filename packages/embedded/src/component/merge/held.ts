import { idText } from "../../merge/frame";
import { ByteReader } from "../../merge/bytes";
import { concat, IdentityError } from "../../merge/identity";
import { type AuthoredOperation, decodeAuthored } from "../../merge/operation";
import { Refusal } from "../../merge/refusal";
import { Key } from "./key";
import { Packer } from "./packer";
import { Finding, LEAF_BYTES } from "./tree";
import { Unpacker } from "./unpacker";

/** Bytes of an operation an entry keeps inline; a longer one is kept in pieces beside. */
const INLINE = 1024;
/**
 * Bytes of one piece of an operation kept beside its entry: half a leaf, so a piece shares its leaf
 * and a lookup that lands beside one reads a leaf's bytes, never a whole insertion's.
 */
const PIECE = LEAF_BYTES / 2;
/** What a held operation carries past its bytes, as its flags spell it. */
const PLACE = 1;
const WINDOW = 2;
const PIECES = 4;

/**
 * One operation a values entry holds: the height its group was placed at, its identity, its wire
 * bytes (or, past `INLINE`, how many pieces beside its entry keep them), for a mark the window its
 * author froze, and for an operation that places an item in a sequence or text its place in the
 * order's leaves.
 */
export class Held {
  constructor(
    readonly height: bigint,
    readonly id: string,
    readonly bytes: Uint8Array,
    /** Pieces beside the entry that keep the bytes; `0` when they are inline. */
    readonly pieces = 0,
    readonly place?: Uint8Array,
    /** A mark's window, frozen as its author held the text (`Window`); a mark places no item. */
    readonly window?: Uint8Array,
  ) {}

  /**
   * An entry as bytes: its operations by identity, each its height, id, flags, its bytes framed or
   * its count of pieces, and its place and window framed.
   */
  static encode(this: void, held: readonly Held[]): Uint8Array {
    const page = new Packer().count(held.length);
    for (const { height, id, bytes, pieces, place, window } of [...held].sort((left, right) =>
      left.id < right.id ? -1 : 1,
    )) {
      page
        .counter(height)
        .id(id)
        .byte(
          (place === undefined ? 0 : PLACE) |
            (window === undefined ? 0 : WINDOW) |
            (pieces === 0 ? 0 : PIECES),
        );
      if (pieces === 0) page.framed(bytes);
      else page.count(pieces);
      if (place !== undefined) page.framed(place);
      if (window !== undefined) page.framed(window);
    }
    return page.bytes;
  }

  static decode(this: void, payload: Uint8Array): Held[] {
    const malformed = () => new Finding("arena value entry is malformed");
    const page = new Unpacker(payload, malformed);
    const length = page.count();
    if (length === 0) throw malformed();
    const out = Array.from({ length }, (): Held => {
      const height = page.counter();
      const id = page.operation();
      const flags = page.byte();
      if (flags > (PLACE | WINDOW | PIECES)) throw malformed();
      const pieces = (flags & PIECES) === 0 ? 0 : page.count();
      if ((flags & PIECES) !== 0 && pieces === 0) throw malformed();
      const bytes = pieces === 0 ? page.framed() : new Uint8Array(0);
      const place = (flags & PLACE) === 0 ? undefined : page.framed();
      const window = (flags & WINDOW) === 0 ? undefined : page.framed();
      return new Held(height, id, bytes, pieces, place, window);
    });
    page.end();
    return out;
  }

  /**
   * How an operation's `bytes` are kept: inline, the bytes themselves, and past `INLINE` bytes, a
   * count of pieces, each a piece entry scoped under the operation, so an entry stays small
   * however many contributions a slot holds or however large one is.
   */
  static pieces(
    this: void,
    id: string,
    bytes: Uint8Array,
  ): { inline: Uint8Array; count: number; pieces: [string, Uint8Array][] } {
    if (bytes.length <= INLINE) return { inline: bytes, count: 0, pieces: [] };
    const pieces: [string, Uint8Array][] = [];
    for (let at = 0; at < bytes.length; at += PIECE) {
      pieces.push([Key.piece(id, pieces.length), bytes.subarray(at, at + PIECE)]);
    }
    return { inline: new Uint8Array(0), count: pieces.length, pieces };
  }

  /** The keys of the pieces this operation's bytes are kept in, none when they are inline. */
  get kept(): string[] {
    return Array.from({ length: this.pieces }, (_, index) => Key.piece(this.id, index));
  }

  /** This operation with its bytes whole, reading the pieces kept beside its entry with `read`. */
  async whole(read: (key: string) => Promise<Uint8Array | undefined>): Promise<Held> {
    if (this.pieces === 0) return this;
    const pieces = await Promise.all(this.kept.map(read));
    const found = pieces.flatMap((piece) => (piece === undefined ? [] : [piece]));
    if (found.length !== pieces.length)
      throw new Finding(`arena operation ${idText(this.id)} is missing a piece`);
    return new Held(this.height, this.id, concat(...found), 0, this.place, this.window);
  }

  /** The place the entry `payload` holds for the operation `id`, if it holds one. */
  static place(this: void, payload: Uint8Array, id: string): Uint8Array | undefined {
    return Held.decode(payload).find((held) => held.id === id)?.place;
  }

  /** This operation at `place`. */
  at(place: Uint8Array): Held {
    return new Held(this.height, this.id, this.bytes, this.pieces, place, this.window);
  }

  /** The operation it holds, decoded by the wire codec that encoded it. */
  get operation(): AuthoredOperation {
    try {
      const reader = new ByteReader(this.bytes);
      const authored = decodeAuthored(reader);
      if (reader.rest.length === 0) return authored;
    } catch (error) {
      if (!(error instanceof Refusal || error instanceof IdentityError)) throw error;
    }
    throw new Finding(`arena operation ${idText(this.id)} is malformed`);
  }
}
