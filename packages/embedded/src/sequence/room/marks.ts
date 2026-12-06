/**
 * A fold unit's marks (docs/spec/sync/peers.yaml, Ranked): one a room author whose record its
 * render took in, one past the greatest room turn of that author's records it took in, so a frame
 * of that author is decided at the unit's cells exactly when its turn is below the mark.
 * `crates/sequence/src/room.rs` is the same rule in Rust.
 */
import type { Reader } from "../../lib/reader";
import type { Writer } from "../../lib/writer";
import { type Author, Rank } from "./rank";

interface Mark {
  readonly author: Author;
  readonly mark: number;
}

export class Marks {
  readonly #marks: Mark[] = [];

  /** The marks `encode` wrote. */
  static decode(this: void, input: Reader): Marks {
    const word = (): number => new DataView(input.take(4).slice().buffer).getUint32(0, true);
    const marks = new Marks();
    for (let left = input.count(); left > 0; left--) {
      const author = { account: word(), device: word() };
      const mark = word();
      if (mark > 0) marks.take(author, mark - 1);
    }
    return marks;
  }

  /** A frame of `author` at `turn` decided by this unit's render; none where it holds no mark of
   * `author`. */
  decides(author: Author, turn: number): boolean {
    const at = this.#find(author);
    const held = this.#marks[at];
    return held !== undefined && Rank.authors(held.author, author) === 0 && turn < held.mark;
  }

  /** The render that writes the unit took in `author`'s record at `turn`, applied or refused. */
  take(author: Author, turn: number): void {
    const next = Math.min(turn + 1, 0xffffffff);
    const at = this.#find(author);
    const held = this.#marks[at];
    if (held !== undefined && Rank.authors(held.author, author) === 0)
      this.#marks[at] = { author, mark: Math.max(held.mark, next) };
    else this.#marks.splice(at, 0, { author, mark: next });
  }

  /** Each mark as it travels with the unit's cells: author 8, mark 4. */
  encode(out: Writer): void {
    out.count(this.#marks.length);
    for (const { author, mark } of this.#marks) {
      const bytes = new Uint8Array(12);
      const view = new DataView(bytes.buffer);
      view.setUint32(0, author.account, true);
      view.setUint32(4, author.device, true);
      view.setUint32(8, mark, true);
      out.raw(bytes);
    }
  }

  /** The first place whose author is not below `author`. */
  #find(author: Author): number {
    let [low, high] = [0, this.#marks.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const held = this.#marks[middle];
      if (held !== undefined && Rank.authors(held.author, author) < 0) low = middle + 1;
      else high = middle;
    }
    return low;
  }
}
