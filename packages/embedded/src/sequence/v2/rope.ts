/**
 * The visible text a text keeps beside its order: its scalars in chunks, in the run tree
 * (`../tree`), positions counted in scalars. Typing appends to the chunk it continues, and a
 * version shares every chunk it does not change, as the order tree does.
 * `crates/sequence/src/v2/rope.rs` is the same; a chunk's room is counted in UTF-16 code units
 * here and UTF-8 bytes there, which places chunks apart and changes no text.
 */
import { type At, type Kind, Tree } from "../tree";

/** Code units a chunk grows to before a run of text starts another. */
const UNITS = 512;

/** A chunk of text and its scalars. */
class Chunk {
  constructor(
    public text: string,
    public len: number,
  ) {}

  /** The UTF-16 offset of scalar `at`: the scalar itself in a chunk of one unit a scalar. */
  unit(at: number): number {
    const text = this.text;
    if (text.length === this.len) return Math.min(at, text.length);
    let seen = 0;
    let offset = 0;
    while (seen < at && offset < text.length) {
      const code = text.charCodeAt(offset);
      offset += code >= 0xd800 && code <= 0xdbff && offset + 1 < text.length ? 2 : 1;
      seen += 1;
    }
    return offset;
  }
}

/** Scalars counted. */
class Count {
  constructor(public n = 0) {}
}

const CHUNKS: Kind<Chunk, Count, undefined, number> = {
  // A version that writes a chunk copies its leaf's chunks: few, so a fold over a shared version
  // copies little.
  cap: 16,
  tagged: false,
  indexed: false,
  key: () => 0,
  last: () => 0,
  len: (chunk) => chunk.len,
  offset: () => undefined,
  split(chunk, at) {
    const cut = chunk.unit(at);
    const tail = new Chunk(chunk.text.slice(cut), chunk.len - at);
    chunk.text = chunk.text.slice(0, cut);
    chunk.len = at;
    return tail;
  },
  continues: (chunk, next) => chunk.text.length + next.text.length <= UNITS,
  absorb(chunk, next) {
    chunk.text += next.text;
    chunk.len += next.len;
  },
  copy: (chunk) => new Chunk(chunk.text, chunk.len),
  sum: (chunk) => new Count(chunk.len),
  load(into, chunk) {
    into.n = chunk.len;
  },
  assign(into, from) {
    into.n = from.n;
  },
  zero: () => new Count(),
  add(into, other) {
    into.n += other.n;
  },
  items: (sum) => sum.n,
  none: () => undefined,
  copyTag: () => undefined,
  empty: () => true,
  absorbTag() {},
  apply() {},
  under: (_tag, sum) => sum,
  cover() {},
  index: () => ({
    floor: () => undefined,
    set() {},
    refile() {},
    unfile() {},
    clone() {
      return this;
    },
  }),
};

const counted = (sum: Count): number => sum.n;

export class Rope {
  #tree = new Tree(CHUNKS);

  /** The same text, its chunks shared until either changes them. */
  clone(): Rope {
    const out = new Rope();
    out.#tree = this.#tree.clone();
    return out;
  }

  /** Scalars held. */
  get length(): number {
    return this.#tree.total().n;
  }

  /**
   * Put `text`, of `len` scalars, before scalar `at`: into the chunk that holds the place while it
   * has room, as a chunk of its own otherwise.
   */
  insert(at: number, text: string, len: number): void {
    if (text === "") return;
    const tree = this.#tree;
    // The chunk holding the item before the place, and the place within it.
    let held: At | undefined;
    if (at > 0) {
      const found = tree.seek(counted, at - 1);
      if (found === undefined) return;
      held = { leaf: found.at.leaf, span: found.at.span, item: found.at.item + 1 };
    }
    if (held !== undefined && tree.span(held).text.length + text.length <= UNITS) {
      const item = held.item;
      tree.widen(
        held,
        (chunk) => {
          const cut = chunk.unit(item);
          chunk.text = chunk.text.slice(0, cut) + text + chunk.text.slice(cut);
          chunk.len += len;
        },
        new Count(len),
      );
      return;
    }
    let place: At;
    if (held === undefined) place = tree.start();
    else place = held.item < tree.span(held).len ? held : tree.past(held);
    tree.insert(place, new Chunk(text, len));
  }

  /**
   * Take scalars `from..to` out: from the one chunk that holds them, in place, when one does and
   * keeps others.
   */
  remove(from: number, to: number): void {
    if (to <= from) return;
    const tree = this.#tree;
    const found = tree.seek(counted, from);
    if (found !== undefined) {
      const count = to - from;
      const held = tree.span(found.at).len;
      if (found.at.item + count <= held && count < held) {
        const item = found.at.item;
        tree.reshape(found.at, (chunk) => {
          const low = chunk.unit(item);
          const high = chunk.unit(item + count);
          chunk.text = chunk.text.slice(0, low) + chunk.text.slice(high);
          chunk.len -= count;
        });
        return;
      }
    }
    tree.write(from, to, { kind: "remove" });
  }

  /** Scalars `from..to`. */
  slice(from: number, to: number): string {
    let out = "";
    this.#tree.each(counted, from, to, (chunk, _tag, offset, count) => {
      out += chunk.text.slice(chunk.unit(offset), chunk.unit(offset + count));
    });
    return out;
  }

  toString(): string {
    let out = "";
    for (const chunk of this.#tree.spans()) out += chunk.text;
    return out;
  }
}
