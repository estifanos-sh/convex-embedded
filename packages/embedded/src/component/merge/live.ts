import type { Id } from "../_generated/dataModel";
import { Ordered } from "../../lib/ordered";
import type { ArenaTree } from "./arena";

/** A live page as one component call holds it: its bytes and the row they are kept in. */
export interface LivePage {
  readonly bytes: ArrayBuffer;
  readonly id: Id<"arenaPages">;
}

type Span = readonly [string, string];

const byPosition = (left: string, right: string): number =>
  left < right ? -1 : left > right ? 1 : 0;

/**
 * The live arena pages one component call has read or written, by field and tree. A range read
 * once answers again from here, and the call's own writes keep it current, so a write that reads
 * a field's order to diff against and reads it again to render what it wrote reads each page once:
 * nothing else writes the arena inside one transaction. The ranges read are kept joined where they
 * overlap and the pages in position order, so a lookup seeks once and visits only what it returns.
 */
export class Live {
  readonly #spans = new Map<string, Ordered<Span>>();
  readonly #positions = new Map<string, Ordered<string>>();
  readonly #pages = new Map<string, Map<string, LivePage>>();

  /** The pages `span` holds when a range this call read covers it, else `undefined`. */
  held(field: Id<"fields">, tree: ArenaTree, span: Span): [string, LivePage][] | undefined {
    const key = Live.#key(field, tree);
    const spans = this.#spans.get(key);
    if (spans === undefined) return undefined;
    const [from, to] = span;
    const [covering] = spans.walk(([start]) => start <= from, true);
    if (covering === undefined || covering[1] < to) return undefined;
    const pages = this.#pages.get(key);
    const out: [string, LivePage][] = [];
    for (const position of this.#positions.get(key)?.walk((at) => at >= from, false) ?? []) {
      if (position > to) break;
      const page = pages?.get(position);
      if (page !== undefined) out.push([position, page]);
    }
    return out;
  }

  /** Records what a read of `span` found: every live page in it. */
  read(
    field: Id<"fields">,
    tree: ArenaTree,
    span: Span,
    pages: Iterable<[string, LivePage]>,
  ): void {
    const key = Live.#key(field, tree);
    let spans =
      this.#spans.get(key) ?? new Ordered<Span>((left, right) => byPosition(left[0], right[0]));
    let [from, to] = span;
    for (const held of spans.walk(([start]) => start <= span[1], true)) {
      if (held[1] < span[0]) break;
      if (held[0] < from) from = held[0];
      if (held[1] > to) to = held[1];
      spans = spans.delete(held);
    }
    this.#spans.set(key, spans.insert([from, to]));
    for (const [position, page] of pages) this.write(field, tree, position, page);
  }

  /** Records a page this call wrote at `position`, or removed when `page` is `undefined`. */
  write(field: Id<"fields">, tree: ArenaTree, position: string, page: LivePage | undefined): void {
    const key = Live.#key(field, tree);
    const held = this.#pages.get(key) ?? new Map<string, LivePage>();
    const positions = this.#positions.get(key) ?? new Ordered<string>(byPosition);
    if (page === undefined) {
      held.delete(position);
      this.#positions.set(key, positions.delete(position));
    } else {
      if (!held.has(position)) this.#positions.set(key, positions.insert(position));
      held.set(position, page);
    }
    this.#pages.set(key, held);
  }

  static #key(this: void, field: Id<"fields">, tree: ArenaTree): string {
    return `${field}\u0000${tree}`;
  }
}
