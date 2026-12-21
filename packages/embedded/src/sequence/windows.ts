/** {@link Diff} */
import type { Diff } from "../../../../docs/spec/fields/kinds.yaml";

/** {@link Diff} */
export interface Window {
  readonly from: number;
  readonly to: number;
  readonly at: number;
  readonly len: number;
}

/** {@link Diff} */
export type Piece<T> =
  | { readonly kind: "kept"; readonly from: number; readonly to: number }
  | { readonly kind: "inserted"; readonly cut: T; readonly off: number; readonly len: number };

/** {@link Diff} */
export class Windows<T> {
  constructor(
    readonly old: number,
    readonly fresh: number,
    readonly cuts: readonly (readonly [Window, T])[],
  ) {}

  /** {@link Diff} */
  kept(from: number, to: number): [number, number][] {
    const out: [number, number][] = [];
    let at = this.#first(from, (window) => window.to);
    let [base, shown] = this.#start(at);
    while (base < to) {
      const cut = this.cuts[at];
      const end = cut === undefined ? this.old : cut[0].from;
      const [lo, hi] = [Math.max(from, base), Math.min(to, end)];
      if (lo < hi) out.push([lo - base + shown, hi - base + shown]);
      if (cut === undefined) break;
      [base, shown] = [cut[0].to, cut[0].at + cut[0].len];
      at += 1;
    }
    return out;
  }

  /** {@link Diff} */
  shown(from: number, to: number): Piece<T>[] {
    const out: Piece<T>[] = [];
    let at = this.#first(from, (window) => window.at + window.len);
    let [base, shown] = this.#start(at);
    while (shown < to) {
      const cut = this.cuts[at];
      const end = cut === undefined ? this.fresh : cut[0].at;
      const [lo, hi] = [Math.max(from, shown), Math.min(to, end)];
      if (lo < hi) out.push({ kind: "kept", from: lo - shown + base, to: hi - shown + base });
      if (cut === undefined) break;
      const [window, payload] = cut;
      const [start, stop] = [Math.max(from, window.at), Math.min(to, window.at + window.len)];
      if (start < stop)
        out.push({ kind: "inserted", cut: payload, off: start - window.at, len: stop - start });
      [base, shown] = [window.to, window.at + window.len];
      at += 1;
    }
    return out;
  }

  #first(from: number, end: (window: Window) => number): number {
    let [lo, hi] = [0, this.cuts.length];
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      const cut = this.cuts[mid];
      if (cut !== undefined && end(cut[0]) <= from) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  #start(at: number): readonly [number, number] {
    const before = this.cuts[at - 1]?.[0];
    return before === undefined ? [0, 0] : [before.to, before.at + before.len];
  }
}

interface Phrase {
  readonly at: number;
  readonly base: number;
  readonly len: number;
}

/** {@link Diff} */
export function windows(base: readonly string[], written: readonly string[]): Window[] {
  const [n, m] = [base.length, written.length];
  const [prefix, suffix] = trim(base, written);
  const old = base.slice(prefix, n - suffix);
  const now = written.slice(prefix, m - suffix);
  if (old.length === 0 || now.length === 0) {
    if (old.length === 0 && now.length === 0) return [];
    return [{ from: prefix, to: n - suffix, at: prefix, len: now.length }];
  }
  const out: Window[] = [];
  let [was, is] = [0, 0];
  for (const phrase of [
    ...chain(new Automaton(old).phrases(now), old.length),
    { at: now.length, base: old.length, len: 0 },
  ]) {
    const gap = [old.slice(was, phrase.base), now.slice(is, phrase.at)] as const;
    const [head, tail] = trim(gap[0], gap[1]);
    if (head + tail < Math.max(gap[0].length, gap[1].length))
      out.push({
        from: prefix + was + head,
        to: prefix + phrase.base - tail,
        at: prefix + is + head,
        len: gap[1].length - head - tail,
      });
    was = phrase.base + phrase.len;
    is = phrase.at + phrase.len;
  }
  return out;
}

function trim(base: readonly string[], written: readonly string[]): readonly [number, number] {
  let prefix = 0;
  while (prefix < base.length && prefix < written.length && base[prefix] === written[prefix])
    prefix += 1;
  const most = Math.min(base.length, written.length) - prefix;
  let suffix = 0;
  while (suffix < most && base[base.length - 1 - suffix] === written[written.length - 1 - suffix])
    suffix += 1;
  return [prefix, suffix];
}

/** {@link Diff} */
class Automaton {
  readonly #len: number[] = [0];
  readonly #link: (number | undefined)[] = [undefined];
  readonly #first: number[] = [0];
  readonly #next: Map<string, number>[] = [new Map()];

  constructor(text: readonly string[]) {
    let last = 0;
    text.forEach((ch, at) => (last = this.#extend(last, ch, at)));
  }

  #state(len: number, link: number | undefined, first: number): number {
    this.#len.push(len);
    this.#link.push(link);
    this.#first.push(first);
    this.#next.push(new Map());
    return this.#len.length - 1;
  }

  #step(state: number, ch: string): number | undefined {
    return this.#next[state]?.get(ch);
  }

  #extend(last: number, ch: string, at: number): number {
    const cur = this.#state((this.#len[last] ?? 0) + 1, undefined, at);
    let walk: number | undefined = last;
    while (walk !== undefined && this.#step(walk, ch) === undefined) {
      this.#next[walk]?.set(ch, cur);
      walk = this.#link[walk];
    }
    let link = 0;
    const q = walk === undefined ? undefined : this.#step(walk, ch);
    if (walk !== undefined && q !== undefined) {
      const len = (this.#len[walk] ?? 0) + 1;
      if (this.#len[q] === len) link = q;
      else {
        const clone = this.#state(len, this.#link[q], this.#first[q] ?? 0);
        this.#next[clone] = new Map(this.#next[q]);
        for (let p: number | undefined = walk; p !== undefined && this.#step(p, ch) === q;) {
          this.#next[p]?.set(ch, clone);
          p = this.#link[p];
        }
        this.#link[q] = clone;
        link = clone;
      }
    }
    this.#link[cur] = link;
    return cur;
  }

  /** {@link Diff} */
  phrases(written: readonly string[]): Phrase[] {
    const out: Phrase[] = [];
    let at = 0;
    while (at < written.length) {
      let [state, len] = [0, 0];
      for (
        let next = this.#step(state, written[at] ?? "");
        next !== undefined && at + len < written.length;
        next = this.#step(state, written[at + len] ?? "")
      ) {
        state = next;
        len += 1;
      }
      if (len === 0) {
        at += 1;
        continue;
      }
      const end = (this.#first[state] ?? 0) + 1;
      out.push({ at, base: end - len, len });
      at += len;
    }
    return out;
  }
}

/** {@link Diff} */
function chain(phrases: readonly Phrase[], old: number): Phrase[] {
  const better = (a: readonly [number, number], b: readonly [number, number]): boolean =>
    a[0] > b[0] || (a[0] === b[0] && a[1] < b[1]);
  const tree: (readonly [number, number])[] = Array.from({ length: old + 1 }, () => [0, 0]);
  const best: number[] = [];
  let top: readonly [number, number] = [0, 0];
  phrases.forEach((phrase, index) => {
    let found: readonly [number, number] = [0, 0];
    for (let at = phrase.base; at > 0; at &= at - 1) {
      const held = tree[at];
      if (held !== undefined && better(held, found)) found = held;
    }
    const here = [found[0] + phrase.len, index + 1] as const;
    best.push(found[1]);
    if (better(here, top)) top = here;
    for (let at = phrase.base + phrase.len; at <= old; at += at & -at) {
      const held = tree[at];
      if (held !== undefined && better(here, held)) tree[at] = here;
    }
  });
  const out: Phrase[] = [];
  for (let at = top[1]; at > 0; at = best[at - 1] ?? 0) {
    const phrase = phrases[at - 1];
    if (phrase !== undefined) out.push(phrase);
  }
  return out.reverse();
}
