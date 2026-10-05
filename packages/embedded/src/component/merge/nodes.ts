import { u64be } from "../../merge/bytes.js";
import {
  type Clock,
  ClockTrie,
  type ContextLeaf,
  MAX_CHANGES,
  MissingNode,
  type Paths,
  Witness,
} from "../../merge/clock.js";
import { concat, hex } from "../../merge/identity.js";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Unanswerable } from "./history.js";

type Field = Doc<"fields">;

/** At most this many rounds of loading what a walk found unloaded before the reader gives up. */
const ROUNDS = 256;

/**
 * A field's stored clock nodes: every branch of every context a placed group stood on, filed
 * under its hash, so a context is read back by its root's summary and opened as far as a walk goes.
 * A walk costs the branches it opens, never the clock's width.
 */
export class Nodes<Ctx extends QueryCtx = QueryCtx> {
  readonly #ctx: Ctx;
  readonly #field: Field;
  readonly paths: Paths;
  /** The branch keys known to be stored: loaded from storage, or found there. */
  readonly #stored = new Set<string>();

  constructor(ctx: Ctx, field: Field, paths: Paths) {
    this.#ctx = ctx;
    this.#field = field;
    this.paths = paths;
  }

  async #row(key: string) {
    return await this.#ctx.db
      .query("clockNodes")
      .withIndex("by_fieldid_and_key", (q) => q.eq("fieldId", this.#field._id).eq("key", key))
      .first();
  }

  /** Load the bodies filed under `keys`; a key nothing is filed under cannot be answered here. */
  async load(keys: Iterable<string>): Promise<void> {
    const wanted = [...new Set(keys)].filter((key) => !this.paths.has(key));
    const rows = await Promise.all(wanted.map(async (key) => [key, await this.#row(key)] as const));
    for (const [key, row] of rows) {
      if (row === null) throw new Unanswerable();
      this.paths.loadPage(key, new Uint8Array(row.body));
      this.#stored.add(key);
    }
  }

  /** Load, a level at a time, the branches walks to each of `actors` through `trie` open. */
  async walks(trie: ClockTrie, actors: readonly Uint8Array[]): Promise<void> {
    for (let round = 0; round < ROUNDS; round += 1) {
      const keys = trie.unloaded(actors);
      if (keys.length === 0) return;
      await this.load(keys);
    }
    throw new Unanswerable();
  }

  /** Load every branch of `trie`, a level at a time: what shipping it whole reads. */
  async whole(trie: ClockTrie): Promise<void> {
    for (let round = 0; round < ROUNDS; round += 1) {
      const keys = trie.unloadedWhole();
      if (keys.length === 0) return;
      await this.load(keys);
    }
    throw new Unanswerable();
  }

  /** Load, a level at a time, the branches comparing `trie` with `other` opens. */
  async comparison(trie: ClockTrie, other: ClockTrie): Promise<void> {
    for (let round = 0; round < ROUNDS; round += 1) {
      const keys = trie.unloadedAgainst(other);
      if (keys.length === 0) return;
      await this.load(keys);
    }
    throw new Unanswerable();
  }

  /**
   * `read` run over the nodes loaded so far, each branch it finds unloaded loaded and the read run
   * again: a fallback for what the level walks did not foresee.
   */
  async run<T>(read: () => T): Promise<T> {
    for (let round = 0; round < ROUNDS; round += 1) {
      try {
        return read();
      } catch (error) {
        if (!(error instanceof MissingNode)) throw error;
        await this.load(error.keys);
      }
    }
    throw new Unanswerable();
  }

  /** {@link run} for a read that is itself asynchronous. */
  async settle<T>(read: () => Promise<T>): Promise<T> {
    for (let round = 0; round < ROUNDS; round += 1) {
      try {
        return await read();
      } catch (error) {
        if (!(error instanceof MissingNode)) throw error;
        await this.load(error.keys);
      }
    }
    throw new Unanswerable();
  }

  /**
   * The witness a group `actor` authors on `clock`, the field's whole clock, carries: against
   * whichever base leaves the fewest changes — the actor's own previous group or the group placed
   * highest, each read back from the context its row names — as `Clock.witness` chooses on a
   * device. `undefined` when neither leaves at most `MAX_CHANGES`.
   */
  async witness(clock: Clock, actor: Uint8Array): Promise<Witness | undefined> {
    const current = clock.context.trie();
    let best: Witness | undefined;
    let limit = MAX_CHANGES;
    const leaves = [current.get(actor), await this.run(() => current.highest())];
    for (const leaf of leaves) {
      if (leaf === undefined) continue;
      const base = await this.#base(leaf);
      if (base === undefined) continue;
      for (let round = 0; round < ROUNDS; round += 1) {
        const keys = current.unloadedChanges(base);
        if (keys.length === 0) break;
        await this.load(keys);
      }
      const changes = await this.run(() => current.changes(base, limit));
      if (changes === undefined || (best !== undefined && changes.length >= limit)) continue;
      limit = changes.length;
      best = new Witness(
        concat(leaf.actor, u64be(leaf.counter)),
        changes.map(({ actor: changed, counter }) => ({ actor: changed, counter })),
      );
    }
    return best;
  }

  /** The downset of the group `leaf` names: the context its row stands on, and the group itself. */
  async #base(leaf: ContextLeaf): Promise<ClockTrie | undefined> {
    const id = `${hex(leaf.actor)}:${leaf.counter}`;
    const group = await this.#ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_groupid", (q) =>
        q.eq("fieldId", this.#field._id).eq("groupId", id),
      )
      .unique();
    const root = group?.root;
    if (root === undefined) return undefined;
    const row = await this.#ctx.db
      .query("contexts")
      .withIndex("by_fieldid_and_root", (q) => q.eq("fieldId", this.#field._id).eq("root", root))
      .unique();
    if (row === null) return undefined;
    const cut = ClockTrie.stored(new Uint8Array(row.trie), this.paths);
    await this.walks(cut, [leaf.actor]);
    return await this.run(() => cut.with(leaf));
  }

  /** The branches `trie` holds that are not known stored, each with its key, unfiled. */
  async fresh(trie: ClockTrie): Promise<{ key: string; body: ArrayBuffer }[]> {
    // A page gathers the bodies of what it holds, which a trie built over stored summaries loads.
    const pages = await this.run(() => [...trie.fresh((each) => this.#stored.has(each))]);
    return pages.map(([key, body]) => ({ key, body: body.slice().buffer }));
  }

  /** File `bodies`, each under its key unless one is filed there already: they are the same. */
  async file(
    this: Nodes<MutationCtx>,
    bodies: readonly { key: string; body: ArrayBuffer }[],
  ): Promise<void> {
    for (const { key, body } of bodies) {
      this.#stored.add(key);
      if ((await this.#row(key)) !== null) continue;
      await this.#ctx.db.insert("clockNodes", { fieldId: this.#field._id, key, body });
    }
  }

  /**
   * File every branch `trie` holds that is not stored, so it reads back by its summary. Content
   * addressed: a body another writer filed under the same key is the same body, so it is kept.
   * Returns how many bodies were written.
   */
  async write(this: Nodes<MutationCtx>, trie: ClockTrie): Promise<number> {
    let written = 0;
    for (const { key, body } of await this.fresh(trie)) {
      this.#stored.add(key);
      if ((await this.#row(key)) !== null) continue;
      await this.#ctx.db.insert("clockNodes", { fieldId: this.#field._id, key, body });
      written += 1;
    }
    return written;
  }
}
