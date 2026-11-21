export type Cover = readonly [number, number];

interface Segment {
  readonly first: number;
  length: number;
  readonly covers: Cover[];
}

const compareCover = (a: Cover, b: Cover): number => (a[0] !== b[0] ? a[0] - b[0] : a[1] - b[1]);

/** Where `dot` stands in `covers`, ascending, and whether it is there. */
export const seat = (covers: readonly Cover[], dot: Cover): readonly [number, boolean] => {
  let [low, high] = [0, covers.length];
  while (low < high) {
    const middle = (low + high) >>> 1;
    const held = covers[middle];
    if (held !== undefined && compareCover(held, dot) < 0) low = middle + 1;
    else high = middle;
  }
  const held = covers[low];
  return [low, held !== undefined && compareCover(held, dot) === 0];
};

const same = (a: readonly Cover[], b: readonly Cover[]): boolean =>
  a.length === b.length && a.every((cover, at) => compareCover(cover, b[at] ?? [-1, -1]) === 0);

/**
 * The held ranges over each node, as segments of handles sharing one ascending list: a range over
 * one insert's text costs a segment, not a list a node.
 */
export class Covers {
  readonly #segments: Segment[] = [];

  /** The index of the first segment ending past `node`. */
  #past(node: number): number {
    let [low, high] = [0, this.#segments.length];
    while (low < high) {
      const middle = (low + high) >>> 1;
      const segment = this.#segments[middle];
      if (segment !== undefined && segment.first + segment.length <= node) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  get(node: number): readonly Cover[] {
    const segment = this.#segments[this.#past(node)];
    return segment !== undefined && segment.first <= node ? segment.covers : [];
  }

  get empty(): boolean {
    return this.#segments.length === 0;
  }

  #split(at: number): void {
    const index = this.#past(at);
    const segment = this.#segments[index];
    if (segment === undefined || segment.first >= at) return;
    const tail = {
      first: at,
      length: segment.first + segment.length - at,
      covers: [...segment.covers],
    };
    segment.length = at - segment.first;
    this.#segments.splice(index + 1, 0, tail);
  }

  /** The indices of the segments starting in `first..end`, its ends split. */
  #within(first: number, end: number): readonly [number, number] {
    this.#split(first);
    this.#split(end);
    const low = this.#past(first);
    let high = low;
    while ((this.#segments[high]?.first ?? end) < end) high++;
    return [low, high];
  }

  #join(at: number): void {
    const index = this.#past(at - 1);
    const [before, after] = [this.#segments[index], this.#segments[index + 1]];
    if (
      before === undefined ||
      after === undefined ||
      before.first + before.length !== at ||
      after.first !== at ||
      !same(before.covers, after.covers)
    )
      return;
    before.length += after.length;
    this.#segments.splice(index + 1, 1);
  }

  #mend(first: number, end: number): void {
    const seams: number[] = [];
    for (let at = this.#past(first); ; at++) {
      const segment = this.#segments[at];
      if (segment === undefined || segment.first >= end) break;
      seams.push(segment.first);
    }
    seams.push(end);
    for (const at of seams) this.#join(at);
  }

  /** The covers over `first..first + length` replaced by `covers`. */
  set([first, length]: readonly [number, number], covers: Cover[]): void {
    const [low, high] = this.#within(first, first + length);
    if (covers.length === 0) this.#segments.splice(low, high - low);
    else this.#segments.splice(low, high - low, { first, length, covers });
    this.#join(first);
    this.#join(first + length);
  }

  take(node: number): Cover[] {
    const [low, high] = this.#within(node, node + 1);
    return high > low ? (this.#segments.splice(low, 1)[0]?.covers ?? []) : [];
  }

  /** `cover` added over `first..first + length`. */
  add([first, length]: readonly [number, number], cover: Cover): void {
    const end = first + length;
    let [index] = this.#within(first, end);
    let at = first;
    while (at < end) {
      const segment = this.#segments[index];
      const start = segment === undefined || segment.first >= end ? end : segment.first;
      if (start > at) {
        this.#segments.splice(index, 0, { first: at, length: start - at, covers: [cover] });
        index++;
      }
      if (segment === undefined || start === end) break;
      const [slot, found] = seat(segment.covers, cover);
      if (!found) segment.covers.splice(slot, 0, cover);
      at = segment.first + segment.length;
      index++;
    }
    this.#mend(first, end);
  }

  /** `cover` taken off `first..first + length`. */
  remove([first, length]: readonly [number, number], cover: Cover): void {
    const end = first + length;
    const [low, high] = this.#within(first, end);
    for (let index = high - 1; index >= low; index--) {
      const segment = this.#segments[index];
      if (segment === undefined) continue;
      const [slot, found] = seat(segment.covers, cover);
      if (found) segment.covers.splice(slot, 1);
      if (segment.covers.length === 0) this.#segments.splice(index, 1);
    }
    this.#mend(first, end);
  }
}
