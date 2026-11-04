import type { At } from "../tree";
import { Positions } from "./positions";
import type { Work } from "./work";

interface Nth {
  readonly node: number;
  readonly delta: number;
  readonly visible: boolean;
  readonly at: At;
}

const delta = (sum: { readonly items: number; readonly shown: number }): number =>
  2 * sum.shown - sum.items;

export class Shifts {
  readonly #order = Positions.runs();

  #nth(index: number): Nth | undefined {
    const found = this.#order.seek((sum) => sum.items, index);
    if (found === undefined) return undefined;
    const run = this.#order.span(found);
    return {
      node: run.first + found.item,
      delta: delta(found.before) + (run.shown ? found.item : -found.item),
      visible: run.shown,
      at: { leaf: found.leaf, span: found.span, item: found.item },
    };
  }

  #below(pos: Positions, node: number, work: Work): number {
    const [target] = pos.before(node, work);
    let [low, high] = [0, this.#order.total().items];
    while (low < high) {
      const middle = low + Math.floor((high - low) / 2);
      const held = this.#nth(middle);
      if (held === undefined) break;
      if (pos.before(held.node, work)[0] < target) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  set(
    pos: Positions,
    [node, len]: readonly [number, number],
    wanted: boolean | undefined,
    work: Work,
  ): void {
    const at = this.#order.find(node);
    const held = at === undefined ? undefined : this.#order.span(at).shown;
    if (held === wanted) return;
    if (held !== undefined) this.drop(node);
    if (wanted === undefined) return;
    const index = this.#below(pos, node, work);
    const before = index === 0 ? undefined : this.#nth(index - 1);
    const place =
      index === 0
        ? this.#order.start()
        : before === undefined
          ? undefined
          : this.#order.after(before.at);
    if (place !== undefined) this.#order.insert(place, { first: node, len, shown: wanted });
  }

  drop(node: number): void {
    const at = this.#order.find(node);
    if (at === undefined) return;
    const index = this.#order.prefix(at).before.items + at.item;
    this.#order.write(index, index + 1, { kind: "remove" });
  }

  rank(pos: Positions, node: number, work: Work): number {
    const index = this.#below(pos, node, work);
    const shift = this.#nth(index)?.delta ?? delta(this.#order.total());
    const [, shown] = pos.before(node, work);
    return Math.max(shown + shift, 0);
  }

  seek(pos: Positions, rank: number, work: Work): number | undefined {
    const lands = (index: number): readonly [number, number, boolean] | undefined => {
      const held = this.#nth(index);
      if (held === undefined) return undefined;
      const [, shown] = pos.before(held.node, work);
      return [held.node, shown + held.delta, held.visible];
    };
    let [low, high] = [0, this.#order.total().items];
    while (low < high) {
      const middle = low + Math.floor((high - low) / 2);
      const landed = lands(middle);
      if (landed === undefined) return undefined;
      if (landed[1] <= rank) low = middle + 1;
      else high = middle;
    }
    if (low > 0) {
      const landed = lands(low - 1);
      if (landed === undefined) return undefined;
      if (landed[2] && landed[1] === rank) return landed[0];
    }
    const offset = this.#nth(low)?.delta ?? delta(this.#order.total());
    return rank - offset < 0 ? undefined : pos.seek(rank - offset, work);
  }
}
