import type { Id } from "../_generated/dataModel";
import type { ArenaTree } from "./arena";

/** A live page as one component call holds it: its bytes and the row they are kept in. */
export interface LivePage {
  readonly bytes: ArrayBuffer;
  readonly id: Id<"arenaPages">;
}

/**
 * The live arena pages one component call has read or written, by field and tree. A range read
 * once answers again from here, and the call's own writes keep it current, so a write that reads
 * a field's order to diff against and reads it again to render what it wrote reads each page once:
 * nothing else writes the arena inside one transaction.
 */
export class Live {
  readonly #spans = new Map<string, (readonly [string, string])[]>();
  readonly #pages = new Map<string, Map<string, LivePage>>();

  /** The pages `span` holds when a range this call read covers it, else `undefined`. */
  held(
    field: Id<"fields">,
    tree: ArenaTree,
    span: readonly [string, string],
  ): [string, LivePage][] | undefined {
    const key = Live.#key(field, tree);
    const covered = (this.#spans.get(key) ?? []).some(
      ([from, to]) => from <= span[0] && span[1] <= to,
    );
    if (!covered) return undefined;
    return [...(this.#pages.get(key) ?? [])].filter(
      ([position]) => position >= span[0] && position <= span[1],
    );
  }

  /** Records what a read of `span` found: every live page in it. */
  read(
    field: Id<"fields">,
    tree: ArenaTree,
    span: readonly [string, string],
    pages: Iterable<[string, LivePage]>,
  ): void {
    const key = Live.#key(field, tree);
    this.#spans.set(key, [...(this.#spans.get(key) ?? []), span]);
    const held = this.#pages.get(key) ?? new Map<string, LivePage>();
    for (const [position, page] of pages) held.set(position, page);
    this.#pages.set(key, held);
  }

  /** Records a page this call wrote at `position`, or removed when `page` is `undefined`. */
  write(field: Id<"fields">, tree: ArenaTree, position: string, page: LivePage | undefined): void {
    const key = Live.#key(field, tree);
    const held = this.#pages.get(key) ?? new Map<string, LivePage>();
    if (page === undefined) held.delete(position);
    else held.set(position, page);
    this.#pages.set(key, held);
  }

  static #key(this: void, field: Id<"fields">, tree: ArenaTree): string {
    return `${field}\u0000${tree}`;
  }
}
