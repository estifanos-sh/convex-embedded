import type { Id } from "../../sequence/id";
import type { Side } from "../../sequence/fold/row";
import { hostedError } from "../../lib/error";
import type { Absorbed } from "./absorbed";
import type { Field } from "./field";
import { Fragment, type Known, type Run, Scalars } from "./fragment";
import { Keys } from "./keys";
import { Placing, type Interval, type Unit } from "./placing";
import type { Hit, Tree } from "./tree";
import type { View } from "./view";
import type { Dead, Located } from "../../../../../docs/spec/fields/log.yaml";
import type { Origins } from "../../../../../docs/spec/fields/conflicts.yaml";

const broken = (what: string) => hostedError("EMBEDDED_INVARIANT", what);

interface Page {
  readonly lo: string;
  readonly hi: string | undefined;
  readonly fragment: Fragment;
}

interface Leaf {
  readonly hit: Hit;
  buried: boolean;
  last: Id | undefined;
}

interface Span {
  lo: string;
  hi: string | undefined;
  readonly offset: number;
  shown: number;
  count: number;
  readonly fragment: Fragment;
  readonly leaves: Leaf[];
}

/** {@link Located} */
export class Ranks {
  readonly #held = new Set<string>();
  readonly #parsed = new Map<string, Fragment>();
  readonly #knows: Known;

  private constructor(
    private readonly field: Field,
    private readonly tree: Tree,
    view: View,
    private readonly spans: Span[],
  ) {
    this.#knows = view.knows;
  }

  static async open(
    this: void,
    field: Field,
    tree: Tree,
    units: readonly Unit[],
    view: View,
    since: bigint | undefined,
    absorbed: Absorbed | undefined,
  ): Promise<Ranks> {
    const placing = await field.place(tree, units, since, absorbed);
    const spans = placing.placed.map(({ lo, hi, offset, shown, fragment, hits }) => {
      const lasts = new Map<number, Id>();
      for (const run of fragment.runs) if (!run.placed) lasts.set(run.page, Ranks.#last(run));
      const leaves = hits.map((hit, at) => ({
        hit,
        buried: hit.stub === true,
        last: lasts.get(at),
      }));
      return { lo, hi, offset, shown, count: fragment.count(view.knows), fragment, leaves };
    });
    const ranks = new Ranks(field, tree, view, spans);
    for (const { hits } of placing.placed) for (const { k } of hits) ranks.#held.add(k);
    return ranks;
  }

  async #load(interval: Interval): Promise<void> {
    const hits = (await this.tree.descend([interval], [interval])).filter(
      ({ k }) => !this.#held.has(k),
    );
    if (hits.length === 0) throw broken("a text's position names a page its tree does not hold");
    await this.tree.load(hits);
    for (const hit of hits) {
      this.#held.add(hit.k);
      const fragment = this.#parsed.get(hit.k) ?? Fragment.load([hit.body ?? ""]);
      this.#parsed.delete(hit.k);
      const end = fragment.runs.at(-1);
      const leaf = { hit, buried: false, last: end === undefined ? undefined : Ranks.#last(end) };
      const at = this.spans.findIndex(({ lo }) => lo > hit.lo);
      const place = at < 0 ? this.spans.length : at;
      const before = this.spans[place - 1];
      const after = this.spans[place];
      let span: Span;
      if (before !== undefined && before.hi === hit.lo) {
        span = before;
        span.fragment.join(fragment, span.leaves.length);
        span.hi = hit.hi;
        span.leaves.push(leaf);
      } else {
        span = {
          lo: hit.lo,
          hi: hit.hi,
          offset: hit.offset,
          shown: 0,
          count: 0,
          fragment,
          leaves: [leaf],
        };
        this.spans.splice(place, 0, span);
      }
      span.shown += hit.vis;
      span.count += fragment.count(this.#knows);
      if (after !== undefined && after.lo === hit.hi) {
        span.fragment.join(after.fragment, span.leaves.length);
        span.hi = after.hi;
        span.shown += after.shown;
        span.count += after.count;
        span.leaves.push(...after.leaves);
        this.spans.splice(this.spans.indexOf(after), 1);
      }
    }
  }

  async at(rank: number): Promise<Id | undefined> {
    for (;;) {
      let shift = 0;
      let page: number | undefined;
      for (const span of this.spans) {
        const start = span.offset + shift;
        if (rank < start) {
          page = rank - shift;
          break;
        }
        if (rank < start + span.count) return span.fragment.at(rank - start, this.#knows);
        shift += span.count - span.shown;
      }
      page ??= rank - shift;
      if (page >= this.tree.shown) return undefined;
      const key = await this.tree.key(page);
      await this.#load([key, key]);
    }
  }

  /** {@link Origins} */
  async origin(left: Id | undefined): Promise<readonly [Id | undefined, Id | undefined, Side]> {
    const [right, page] = await this.#next(left);
    if (left === undefined) return [undefined, right, right === undefined ? "right" : "left"];
    if (right === undefined || page === undefined) return [left, undefined, "right"];
    return [left, right, (await this.#beneath(left, right, page)) ? "left" : "right"];
  }

  async #next(left: Id | undefined): Promise<readonly [Id | undefined, Page | undefined]> {
    for (;;) {
      const span =
        left === undefined ? this.spans.find(({ lo }) => lo === Keys.MIN) : this.#holding([left]);
      if (span === undefined) {
        const key = left === undefined ? Keys.MIN : await this.#key(left);
        await this.#load([key, key]);
        continue;
      }
      const right = await this.#uncover(span, left);
      if (right !== undefined || span.hi === undefined) return [right, span];
      await this.#load([span.hi, span.hi]);
    }
  }

  /** {@link Located} */
  async #beneath(left: Id, right: Id, downPage: Page): Promise<boolean> {
    let up: Id | undefined = left;
    let down = right;
    let upPage = this.#start(left);
    let [upChild, downChild]: (Id | undefined)[] = [];
    for (;;) {
      if (up !== undefined) {
        const [above, side, page] = await this.#under(up, upChild, upPage, false);
        if (side === "left" && above?.equals(right) === true) return false;
        upChild = up;
        up = side === "right" ? above : undefined;
        upPage = page;
      }
      const [over, side, page] = await this.#under(down, downChild, downPage, true);
      downPage = page;
      if (side === "right") return over?.equals(left) === true;
      if (over === undefined) return false;
      downChild = down;
      down = over;
    }
  }

  #start(id: Id): Page {
    const span = this.#holding([id]);
    if (span === undefined) throw broken("an origin the pages read do not hold");
    return span;
  }

  /** {@link Located}, {@link Dead} */
  async #under(
    id: Id,
    child: Id | undefined,
    from: Page,
    ahead: boolean,
  ): Promise<readonly [Id | undefined, Side, Page]> {
    const step = ahead ? 1 : -1;
    for (let page = from; ; page = await this.#beside(page, ahead)) {
      const span = this.spans.find((held) => held === page);
      const leaves = span?.leaves ?? [];
      let at: number | undefined;
      for (;;) {
        const held = page.fragment.under(id);
        if (held !== undefined) return [...held, page];
        if (span === undefined) break;
        at ??=
          child !== undefined && span.fragment.holds(child)
            ? span.fragment.page(child)
            : ahead
              ? -1
              : leaves.length;
        do at += step;
        while (at >= 0 && at < leaves.length && leaves[at]?.buried !== true);
        if (at < 0 || at >= leaves.length) break;
        await this.#unbury(span, at);
      }
    }
  }

  /** {@link Dead}: the first item past `left`, with the buried pages before it read. */
  async #uncover(span: Span, left: Id | undefined): Promise<Id | undefined> {
    const { fragment, leaves } = span;
    for (;;) {
      const right = fragment.next(left, this.#knows);
      let at = left === undefined ? 0 : fragment.page(left) + 1;
      const end = right === undefined ? leaves.length : fragment.page(right);
      while (at < end && leaves[at]?.buried !== true) at++;
      if (at >= end) return right;
      await this.#unbury(span, at);
    }
  }

  static #after(this: void, { leaves }: Span, at: number): Id | undefined {
    for (let back = at - 1; back >= 0; back--) {
      const leaf = leaves[back];
      if (leaf !== undefined && !leaf.buried && leaf.last !== undefined) return leaf.last;
    }
    return undefined;
  }

  async #unbury(span: Span, at: number): Promise<void> {
    const leaf = span.leaves[at];
    if (leaf === undefined) return;
    const { k, lo, hi, id, n, vis, u, offset, units } = leaf.hit;
    const hit: Hit = { k, lo, hi, id, n, vis, u, offset, units };
    await this.tree.load([hit]);
    const page = Fragment.load([hit.body ?? ""]);
    const end = page.runs.at(-1);
    span.fragment.splice(Ranks.#after(span, at), page, at);
    span.count += page.count(this.#knows);
    leaf.buried = false;
    leaf.last = end === undefined ? undefined : Ranks.#last(end);
  }

  static #last(this: void, { first, len, down }: Run): Id {
    return first.add(down ? 0 : len - 1);
  }

  async #beside({ lo, hi }: Page, ahead: boolean): Promise<Page> {
    const key = ahead ? hi : lo;
    const hit = key === undefined ? undefined : await this.tree.page(key, !ahead);
    if (hit === undefined) throw broken("an origin past its text's pages");
    const span = this.spans.find(
      (span) => span.lo <= hit.lo && (span.hi === undefined || hit.lo < span.hi),
    );
    return span ?? (await this.#real(hit));
  }

  async #real({ k, lo, hi, id, n, vis, u, offset, units }: Hit): Promise<Page> {
    let fragment = this.#parsed.get(k);
    if (fragment === undefined) {
      const hit: Hit = { k, lo, hi, id, n, vis, u, offset, units };
      await this.tree.load([hit]);
      fragment = Fragment.load([hit.body ?? ""]);
      this.#parsed.set(k, fragment);
    }
    return { lo, hi, fragment };
  }

  async #key(id: Id): Promise<string> {
    const key = await this.field.key(id);
    if (key === undefined) throw broken("an origin no page files");
    return key;
  }

  /** {@link Located} */
  async put(unit: Omit<Unit, "at">): Promise<void> {
    const ends = Ranks.#ends(unit);
    for (;;) {
      const span = this.#holding(ends);
      if (span !== undefined) {
        const { form } = unit.op;
        if (form.kind === "insert") span.count += Scalars.count(form.text);
        else if (form.kind === "delete")
          span.count -= span.fragment.shown(form.first, form.last, this.#knows);
        Placing.put(span.fragment, unit);
        return;
      }
      const [low, high] = ends.map((id) => this.#holding([id])?.lo);
      if (low === undefined || high === undefined)
        throw broken("a compiled op names a scalar its pages do not hold");
      await this.#load([low, high]);
    }
  }

  #holding(ends: readonly Id[]): Span | undefined {
    return ends.length === 0
      ? this.spans[0]
      : this.spans.find(({ fragment }) => ends.every((id) => fragment.holds(id)));
  }

  static #ends(this: void, { op: { form } }: Omit<Unit, "at">): Id[] {
    switch (form.kind) {
      case "insert":
        return [form.left, form.right].filter((id): id is Id => id !== undefined);
      case "delete":
      case "mark":
        return [form.first, form.last];
      default:
        return [];
    }
  }
}
