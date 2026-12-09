/** docs/spec/sync/peers.yaml, Ranked */
import type { Reader } from "../../lib/reader";
import type { Writer } from "../../lib/writer";
import { type Author, Rank } from "./rank";
import { compareScope, decodeScope, encodeScope, type Scope } from "./scope";

interface Mark {
  readonly author: Author;
  readonly mark: number;
}

interface Scoped {
  readonly scope: Scope;
  readonly marks: Mark[];
}

export class Marks {
  readonly #scopes: Scoped[] = [];

  /** The marks `encode` wrote. */
  static decode(this: void, input: Reader): Marks {
    const word = (): number => new DataView(input.take(4).slice().buffer).getUint32(0, true);
    const marks = new Marks();
    for (let scopes = input.count(); scopes > 0; scopes--) {
      const scope = decodeScope(input);
      for (let left = input.count(); left > 0; left--) {
        const author = { account: word(), device: word() };
        const mark = word();
        if (mark > 0) marks.take(scope, author, mark - 1);
      }
    }
    return marks;
  }

  /** {@link Ranked} */
  decides(scope: Scope, author: Author, turn: number): boolean {
    const held = this.#scoped(scope);
    if (held === undefined) return false;
    const mark = held.marks[Marks.#find(held.marks, author)];
    return mark !== undefined && Rank.authors(mark.author, author) === 0 && turn < mark.mark;
  }

  /** {@link Ranked} */
  take(scope: Scope, author: Author, turn: number): void {
    const next = Math.min(turn + 1, 0xffffffff);
    let held = this.#scoped(scope);
    if (held === undefined) {
      held = { scope, marks: [] };
      this.#scopes.splice(this.#place(scope), 0, held);
    }
    const at = Marks.#find(held.marks, author);
    const mark = held.marks[at];
    if (mark !== undefined && Rank.authors(mark.author, author) === 0)
      held.marks[at] = { author, mark: Math.max(mark.mark, next) };
    else held.marks.splice(at, 0, { author, mark: next });
  }

  encode(out: Writer): void {
    out.count(this.#scopes.length);
    for (const { scope, marks } of this.#scopes) {
      encodeScope(out, scope);
      out.count(marks.length);
      for (const { author, mark } of marks) {
        const bytes = new Uint8Array(12);
        const view = new DataView(bytes.buffer);
        view.setUint32(0, author.account, true);
        view.setUint32(4, author.device, true);
        view.setUint32(8, mark, true);
        out.raw(bytes);
      }
    }
  }

  #scoped(scope: Scope): Scoped | undefined {
    const held = this.#scopes[this.#place(scope)];
    return held !== undefined && compareScope(held.scope, scope) === 0 ? held : undefined;
  }

  #place(scope: Scope): number {
    let [low, high] = [0, this.#scopes.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const held = this.#scopes[middle];
      if (held !== undefined && compareScope(held.scope, scope) < 0) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  static #find(this: void, marks: readonly Mark[], author: Author): number {
    let [low, high] = [0, marks.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const held = marks[middle];
      if (held !== undefined && Rank.authors(held.author, author) < 0) low = middle + 1;
      else high = middle;
    }
    return low;
  }
}
