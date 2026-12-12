/** {@link Parted} */
import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Parted } from "../../../../../docs/spec/fields/log.yaml";

export interface Piece {
  readonly part?: number;
  readonly chunk: ArrayBuffer;
}

export class Parts {
  static readonly #HALF = LIMITS.documentBytes / 2;

  static encode(this: void, bytes: Uint8Array): Uint8Array[] {
    const out: Uint8Array[] = [bytes.subarray(0, Parts.#HALF)];
    for (let at = Parts.#HALF; at < bytes.length; at += Parts.#HALF)
      out.push(bytes.subarray(at, at + Parts.#HALF));
    return out;
  }

  static decode(this: void, pieces: readonly Piece[]): Uint8Array {
    const [first, ...rest] = pieces;
    if (first === undefined) throw new EmbeddedInvariantError("chunked: a document of no parts");
    if (rest.length === 0 && first.part === undefined) return new Uint8Array(first.chunk);
    let length = 0;
    for (const [at, piece] of pieces.entries()) {
      if ((piece.part ?? 0) !== at)
        throw new EmbeddedInvariantError(`chunked: a document's part ${at} is out of order`);
      length += piece.chunk.byteLength;
    }
    const out = new Uint8Array(length);
    let at = 0;
    for (const piece of pieces) {
      out.set(new Uint8Array(piece.chunk), at);
      at += piece.chunk.byteLength;
    }
    return out;
  }
}
