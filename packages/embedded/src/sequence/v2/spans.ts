/**
 * Every stretch of a rich text's marks, every key at once, by where it starts: a treap ordered by
 * (first rank, key), each subtree holding the farthest rank a stretch in it reaches, so the
 * stretches meeting a range are found by descents that leave every subtree reaching short of it, a
 * logarithm for each stretch found however many keys overlap there. An insert or a removal moves
 * every stretch past it by one pending shift on the subtree split off at it. Nodes are never
 * changed in place: a change copies the path it walks, so a clone shares every node.
 * `crates/sequence/src/v2/spans.rs` keeps the same index.
 */

interface Node {
  readonly from: number;
  readonly len: number;
  readonly key: string;
  /** The farthest rank a stretch of the subtree reaches. */
  readonly reach: number;
  /** The shift the children have yet to take. */
  readonly shift: number;
  readonly priority: number;
  readonly left: Node | undefined;
  readonly right: Node | undefined;
}

/** (`from`, `key`) orders before (`at`, `held`). */
const below = (from: number, key: string, at: number, held: string): boolean =>
  from < at || (from === at && key < held);

export class Spans {
  #root: Node | undefined;
  #minted = 0;
  #steps = 0;

  private constructor(root: Node | undefined, minted: number, steps: number) {
    this.#root = root;
    this.#minted = minted;
    this.#steps = steps;
  }

  /** The stretches `stretches` (each `[from, to, key]`) name. */
  static of(this: void, stretches: readonly (readonly [number, number, string])[]): Spans {
    const spans = new Spans(undefined, 0, 0);
    for (const [from, to, key] of stretches) spans.add(from, to, key);
    return spans;
  }

  clone(): Spans {
    return new Spans(this.#root, this.#minted, this.#steps);
  }

  /** Nodes the index's splits, joins and searches have stepped onto so far. */
  get steps(): number {
    return this.#steps;
  }

  /** A pseudo-random priority for the `seed`th node, so the depth is a logarithm (splitmix32). */
  static #mix(this: void, seed: number): number {
    let z = (seed + 0x9e3779b9) | 0;
    z = Math.imul(z ^ (z >>> 16), 0x85ebca6b);
    z = Math.imul(z ^ (z >>> 13), 0xc2b2ae35);
    return (z ^ (z >>> 16)) >>> 0;
  }

  static #moved(this: void, node: Node | undefined, by: number): Node | undefined {
    if (node === undefined || by === 0) return node;
    return { ...node, from: node.from + by, reach: node.reach + by, shift: node.shift + by };
  }

  /** `node` holding `left` and `right`, its own shift already taken by them. */
  static #joined(this: void, node: Node, left: Node | undefined, right: Node | undefined): Node {
    const reach = Math.max(node.from + node.len, left?.reach ?? 0, right?.reach ?? 0);
    return { ...node, reach, shift: 0, left, right };
  }

  /** `node` cut in two: the stretches `before` accepts, then the rest. */
  #split(
    node: Node | undefined,
    before: (from: number, key: string) => boolean,
  ): [Node | undefined, Node | undefined] {
    if (node === undefined) return [undefined, undefined];
    this.#steps += 1;
    const left = Spans.#moved(node.left, node.shift);
    const right = Spans.#moved(node.right, node.shift);
    if (before(node.from, node.key)) {
      const [low, high] = this.#split(right, before);
      return [Spans.#joined(node, left, low), high];
    }
    const [low, high] = this.#split(left, before);
    return [low, Spans.#joined(node, high, right)];
  }

  /** `low` and then `high`, every stretch of `low` before every one of `high`. */
  #merge(low: Node | undefined, high: Node | undefined): Node | undefined {
    if (low === undefined) return high;
    if (high === undefined) return low;
    this.#steps += 1;
    if (low.priority >= high.priority)
      return Spans.#joined(
        low,
        Spans.#moved(low.left, low.shift),
        this.#merge(Spans.#moved(low.right, low.shift), high),
      );
    return Spans.#joined(
      high,
      this.#merge(low, Spans.#moved(high.left, high.shift)),
      Spans.#moved(high.right, high.shift),
    );
  }

  /** Visible ranks `from..to` hold a stretch under `key`. */
  add(from: number, to: number, key: string): void {
    this.#minted += 1;
    const node: Node = {
      from,
      len: to - from,
      key,
      reach: to,
      shift: 0,
      priority: Spans.#mix(this.#minted),
      left: undefined,
      right: undefined,
    };
    const [low, high] = this.#split(this.#root, (at, held) => below(at, held, from, key));
    this.#root = this.#merge(this.#merge(low, node), high);
  }

  /** The stretch under `key` starting at visible rank `from` is gone. */
  remove(from: number, key: string): void {
    const [low, rest] = this.#split(this.#root, (at, held) => below(at, held, from, key));
    const [, high] = this.#split(rest, (at, held) => !below(from, key, at, held));
    this.#root = this.#merge(low, high);
  }

  /**
   * Every stretch starting at visible rank `at` or past it moves `by` ranks along. No stretch may
   * hold both `at - 1` and `at`.
   */
  shift(at: number, by: number): void {
    const [low, high] = this.#split(this.#root, (from) => from < at);
    this.#root = this.#merge(low, Spans.#moved(high, by));
  }

  /**
   * The keys of the stretches meeting visible ranks `low..high`; with `low === high`, those holding
   * both `low - 1` and `low`.
   */
  meeting(low: number, high: number): Set<string> {
    const out = new Set<string>();
    const visit = (node: Node | undefined, carried: number): void => {
      if (node === undefined || node.reach + carried <= low) return;
      this.#steps += 1;
      const inner = carried + node.shift;
      visit(node.left, inner);
      const from = node.from + carried;
      if (from >= high) return;
      if (from + node.len > low) out.add(node.key);
      visit(node.right, inner);
    };
    visit(this.#root, 0);
    return out;
  }
}
