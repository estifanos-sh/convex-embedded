/**
 * A text's view as a record was authored on it (protocol §4.4): canonical(S) with the records its
 * writer showed on top, as the pieces of canonical(S) it keeps, by position, and the runs of ids
 * those records minted. Its root names the view's identity-bearing state as the visible digest
 * does, given canonical(S)'s: equal roots mean the same scalars, by id, in the same order. A view
 * that is canonical(S) itself has canonical(S)'s root. Neither side holds canonical(S)'s ids past
 * its head, so a canonical scalar is named by its position there, which its root fixes.
 * `crates/sequence/src/text/pieces.rs` is the same, byte for byte.
 */
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Grammar } from "../digest";
import type { Id } from "../id";
import { Values } from "../values";
import { Run } from "./visible";

/** Scalars `from..from + len` of canonical(S), or scalars a record minted. */
type Piece =
  | { readonly kind: "kept"; from: number; len: number }
  | { readonly kind: "fresh"; run: Run };

const length = (piece: Piece): number => (piece.kind === "kept" ? piece.len : piece.run.len);

/** The view's pieces in visible order, maximal: no two neighbours continue each other. */
export class Pieces {
  readonly #pieces: Piece[];

  /** canonical(S) itself, `canonical` scalars long. */
  constructor(readonly canonical: number) {
    this.#pieces = canonical === 0 ? [] : [{ kind: "kept", from: 0, len: canonical }];
  }

  clone(): Pieces {
    const copy = new Pieces(this.canonical);
    copy.#pieces.splice(
      0,
      copy.#pieces.length,
      ...this.#pieces.map((piece): Piece =>
        piece.kind === "kept"
          ? { kind: "kept", from: piece.from, len: piece.len }
          : { kind: "fresh", run: new Run(piece.run.first, piece.run.text) },
      ),
    );
    return copy;
  }

  get len(): number {
    return this.#pieces.reduce((sum, piece) => sum + length(piece), 0);
  }

  /** Split so a piece starts at `rank`; answers that piece's index. */
  #cut(rank: number): number {
    let left = rank;
    for (let index = 0; index < this.#pieces.length; index++) {
      const piece = this.#pieces[index] as Piece;
      const len = length(piece);
      if (left < len) {
        if (left === 0) return index;
        const tail: Piece =
          piece.kind === "kept"
            ? { kind: "kept", from: piece.from + left, len: piece.len - left }
            : { kind: "fresh", run: piece.run.split(left) };
        if (piece.kind === "kept") piece.len = left;
        this.#pieces.splice(index + 1, 0, tail);
        return index + 1;
      }
      left -= len;
    }
    return this.#pieces.length;
  }

  /** Takes `next` into `piece` where it continues it. */
  static #absorb(this: void, piece: Piece, next: Piece): boolean {
    if (piece.kind === "kept" && next.kind === "kept" && piece.from + piece.len === next.from) {
      piece.len += next.len;
      return true;
    }
    if (piece.kind === "fresh" && next.kind === "fresh" && piece.run.joins(next.run)) {
      piece.run.text += next.run.text;
      return true;
    }
    return false;
  }

  /** Join piece `index` with its neighbours where they continue each other. */
  #join(at: number): void {
    let index = at;
    const before = this.#pieces[index - 1];
    const piece = this.#pieces[index];
    if (before !== undefined && piece !== undefined && Pieces.#absorb(before, piece)) {
      this.#pieces.splice(index, 1);
      index -= 1;
    }
    const held = this.#pieces[index];
    const next = this.#pieces[index + 1];
    if (held !== undefined && next !== undefined && Pieces.#absorb(held, next))
      this.#pieces.splice(index + 1, 1);
  }

  /** `text`, its scalars minted from `first`, before scalar `rank`. */
  insert(rank: number, first: Id, text: string): void {
    if (text.length === 0) return;
    const index = this.#cut(rank);
    this.#pieces.splice(index, 0, { kind: "fresh", run: new Run(first, text) });
    this.#join(index);
  }

  /** Remove `len` scalars from `rank`. */
  delete(rank: number, len: number): void {
    if (len === 0) return;
    const start = this.#cut(rank);
    const end = this.#cut(rank + len);
    this.#pieces.splice(start, end - start);
    if (start > 0) this.#join(start - 1);
  }

  /**
   * The view's root, given canonical(S)'s: canonical(S)'s own when the view keeps it whole and
   * adds nothing, else `H(visible/view, root(S) ‖ u32be(n) ‖ piece*)`, a piece
   * `0x00 ‖ u32be(from) ‖ u32be(len)` of canonical(S) or `0x01 ‖ scalar(first) ‖ lp(utf8)`.
   */
  root(canonical: Uint8Array): Uint8Array {
    const [only] = this.#pieces;
    const whole =
      this.canonical === 0
        ? this.#pieces.length === 0
        : this.#pieces.length === 1 &&
          only?.kind === "kept" &&
          only.from === 0 &&
          only.len === this.canonical;
    if (whole) return canonical;
    const out = new Grammar().raw(canonical).u32(this.#pieces.length);
    for (const piece of this.#pieces)
      if (piece.kind === "kept") out.byte(0).u32(piece.from).u32(piece.len);
      else out.byte(1).id(piece.run.first).lp(Values.utf8(piece.run.text));
    return new Hasher(Domain.VISIBLE_VIEW).fixed(out.bytes).finish();
  }
}
