import { EmbeddedInvariantError } from "../../lib/error";
import type { Path } from "../../sequence/op";
import type { Field } from "../../sequence/v2/field";
import { Miss } from "../../sequence/v2/list";
import { type Key, Need, Pages, type Page, type Position } from "../../sequence/v2/store";
import type { QueryCtx } from "../server";
import { type Ids, Lookup } from "./ids";
import { Missing, Store } from "./store";
import type { Lazy } from "../../../../../docs/spec/storage/component/trees.md";

/**
 * A field of any kind but text as a batch, a `B` or a compile reads it ({@link Lazy}):
 * opened in part (`Field.lazy`), each piece of work run again once what it signalled for is read,
 * so it reads the directory entries, view and order pages its steps touch and the path above each,
 * never the whole field. A page an open in part lacks is a `Need`: the page at its key, or the
 * order leaf `ids` placed an id in and each parent above it up to one the field holds; an id no
 * loaded leaf holds is a `Lookup`, read from `ids`; a page a whole read reaches is `Missing`, read
 * with every page below it, a level at a time; a paged tree's sibling list or run of keys is a
 * `Miss`, read off the directory (`Field.page`).
 */
export class Reach<D extends QueryCtx["db"] = QueryCtx["db"]> {
  /** The last read signalled, so work asking for one twice breaks rather than spins. */
  #last: string | undefined;

  constructor(
    readonly store: Store<D>,
    readonly ids: Ids,
    public field: Field,
  ) {}

  /**
   * Run `work` on a clone of the field, reading what it signals for and running it again; the field
   * becomes the clone once `work` completes. A clone shares nothing it writes, so a run cut by a
   * signal leaves the field as it was, but for what it read.
   */
  async run<T>(work: (field: Field) => T): Promise<T> {
    for (;;) {
      const trial = this.field.clone();
      try {
        const out = work(trial);
        this.field = trial;
        this.#last = undefined;
        return out;
      } catch (error) {
        if (!(await this.#signalled(error))) throw error;
      }
    }
  }

  /** `run` that leaves the field as it was, for work a second mint runs again on the same pages. */
  async trial<T>(work: (field: Field) => T): Promise<T> {
    for (;;) {
      try {
        const out = work(this.field.clone());
        this.#last = undefined;
        return out;
      } catch (error) {
        if (!(await this.#signalled(error))) throw error;
      }
    }
  }

  /**
   * `run` for work whose every step is whole or none (a container restored, a page loaded): on the
   * field itself, which no step clones.
   */
  async read<T>(work: (field: Field) => T): Promise<T> {
    for (;;) {
      try {
        const out = work(this.field);
        this.#last = undefined;
        return out;
      } catch (error) {
        if (!(await this.#signalled(error))) throw error;
      }
    }
  }

  /** `run`, the field taking what `work` answers only when `keep` does: else `undefined`. */
  async fit<T>(work: (field: Field) => T, keep: (out: T) => boolean): Promise<T | undefined> {
    for (;;) {
      const trial = this.field.clone();
      try {
        const out = work(trial);
        this.#last = undefined;
        if (!keep(out)) return undefined;
        this.field = trial;
        return out;
      } catch (error) {
        if (!(await this.#signalled(error))) throw error;
      }
    }
  }

  /**
   * Read the directory pages a step to each container `paths` name reads unloaded, a level a round
   * (`Field.unloaded`), so work stepping to them is not run again once a page.
   */
  async fetch(paths: readonly Path[]): Promise<void> {
    const read = new Set<string>();
    for (let keys = this.field.unloaded(paths); keys.length > 0;) {
      const pages = await Promise.all(
        keys.map(async (key) => [key, await this.store.fetch(key)] as const),
      );
      for (const [key, page] of pages) {
        if (read.has(key.key)) throw new EmbeddedInvariantError(`sequencer: ${key.key} read again`);
        read.add(key.key);
        this.field.load(page, key);
      }
      keys = this.field.unloaded(paths);
    }
  }

  /** Read what `error` signals for, when it is a signal; one asked for twice breaks. */
  async #signalled(error: unknown): Promise<boolean> {
    const lookup = Lookup.decode(error);
    const need = Need.decode(error);
    const miss = Miss.decode(error);
    const missing = error instanceof Missing ? error.key : undefined;
    const named =
      lookup !== undefined
        ? `id ${lookup.id.writer.hex}:${lookup.id.clock}`
        : need !== undefined
          ? `${need.kind} ${need.key?.key ?? need.position.key}`
          : miss !== undefined
            ? miss.name
            : missing === undefined
              ? undefined
              : `whole ${missing.key}`;
    if (named === undefined) return false;
    if (named === this.#last) {
      throw new EmbeddedInvariantError(`sequencer: ${named} asked for again`);
    }
    this.#last = named;
    if (lookup !== undefined) await this.ids.fetch(lookup.id);
    else if (need !== undefined) await this.#load(need);
    else if (miss !== undefined) await this.#page(miss);
    else if (missing !== undefined) await this.#whole(missing);
    return true;
  }

  /**
   * Read what `miss` names off the directory, and what it reads too (`Miss.also`): the directory
   * pages they step into first, together a level a round, then each, any page one still lacks read
   * before it is read again.
   */
  async #page(miss: Miss): Promise<void> {
    const misses = [miss, ...miss.also];
    for (let keys = this.field.unread(misses); keys.length > 0;) {
      const pages = await Promise.all(
        keys.map(async (key) => [key, await this.store.fetch(key)] as const),
      );
      for (const [key, page] of pages) this.field.load(page, key);
      const next = this.field.unread(misses);
      if (next.some((key) => keys.some((held) => held.key === key.key)))
        throw new EmbeddedInvariantError("sequencer: a directory page read again");
      keys = next;
    }
    for (const each of misses) {
      let last: string | undefined;
      for (;;) {
        try {
          this.field.page(each);
          break;
        } catch (error) {
          const need = Need.decode(error);
          const missing = error instanceof Missing ? error.key : undefined;
          const named = need?.key?.key ?? need?.position.key ?? missing?.key;
          if (named === undefined) throw error;
          if (named === last)
            throw new EmbeddedInvariantError(`sequencer: ${named} asked for again`);
          last = named;
          if (need !== undefined) await this.#load(need);
          else if (missing !== undefined) await this.#whole(missing);
        }
      }
    }
  }

  /** Load the page `need` names, or the version's leaf at its position and its parents unloaded. */
  async #load(need: Need): Promise<void> {
    if (need.key !== undefined) {
      const pages = await Promise.all(
        [need.key, ...need.also].map(async (key) => [key, await this.store.fetch(key)] as const),
      );
      for (const [key, page] of pages) this.field.load(page, key);
      return;
    }
    const chain: (readonly [Page, Key])[] = [];
    let position: Position | undefined = need.position;
    while (position !== undefined && !this.field.knows(position)) {
      const { page, key } = await this.store.at(position, this.ids.version);
      chain.push([page, key]);
      position = Pages.order(page).parent;
    }
    for (const [page, key] of chain.reverse()) this.field.load(page, key);
  }

  /** Read the page at `key` and every page below it, a level at a time. */
  async #whole(key: Key): Promise<void> {
    let level = [key];
    while (level.length > 0) {
      const pages = await Promise.all(level.map((held) => this.store.fetch(held)));
      level = pages.flatMap(Store.children);
    }
  }
}
