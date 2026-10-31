import { decodeRoots } from "../../sequence/v2/roots";
import { EmbeddedInvariantError } from "../../lib/error";
import { type Key, Need, Pages, type Page, type Position } from "../../sequence/v2/store";
import type { Writer } from "../../sequence/id";
import { type Roots, Text } from "../../sequence/v2/text";
import type { Meter } from "../meter";
import type { MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Fresh, Head } from "./fields";
import { Ids, Lookup } from "./ids";
import { Store } from "./store";
import { Standing } from "./standing";
import { Texts } from "./texts";
import type { Pages as PagesLaw } from "../../../../../docs/spec/storage/component/versions.md";

/**
 * A text's version as a placement or a read descends into it ({@link PagesLaw}): opened
 * from its tops with its order unloaded, each step run on a clone and run again once the page it
 * signalled for is loaded, so a batch or a `B` reads the order pages its steps touch and the path
 * above each, O(h) a position, never the whole order. An id no loaded leaf holds is found through
 * `ids` at the version; a leaf found that way is read at the version, with each parent above it up
 * to one the tree holds.
 */
export class Descent<D extends QueryCtx["db"] = MutationCtx["db"]> {
  /** The last load signalled, so a placement asking for one twice breaks rather than spins. */
  #last: string | undefined;
  /** The signals loaded: each runs the work it cut short again. */
  signals = 0;

  constructor(
    readonly store: Store<D>,
    readonly ids: Ids,
    public text: Text,
    /** Its standing overrides and marks, the writers it loaded and the rest as they are asked. */
    readonly standing: Standing,
  ) {}

  /**
   * The head of `doc`, its order unloaded, with what each of `placing`'s writers' branches read on
   * its floor loaded (`Standing.place`), and every other writer's read only as a step asks.
   */
  static async open(
    this: void,
    db: MutationCtx["db"],
    doc: Head | Fresh,
    placing: Iterable<readonly [Writer, number]>,
  ): Promise<Descent> {
    if (doc.roots === undefined)
      throw new EmbeddedInvariantError("sequencer: a text with no roots");
    const store = new Store(
      db,
      doc.field,
      "",
      doc.seq,
      undefined,
      Store.carried(doc),
      doc._id !== undefined,
    );
    const ids = new Ids(store, doc.seq);
    const text = Text.open(
      0,
      decodeRoots(Bytes.of(doc.roots)),
      [],
      [],
      Texts.of(doc.kind) === "rich",
      ids,
    );
    const standing = new Standing(db, doc.field, doc.seq);
    text.overrides.reach(standing);
    for (const [writer, pin] of placing) await standing.place(text, writer, pin);
    return new Descent(store, ids, text, standing);
  }

  /**
   * Run `work` on a clone of the head, loading what it signals for and running it again; the head
   * becomes the clone once `work` completes. Placement is deterministic and a clone shares nothing
   * it writes, so a run cut by a signal leaves the head as it was.
   */
  async run<T>(work: (text: Text) => T): Promise<T> {
    for (;;) {
      const trial = this.text.clone();
      try {
        const out = work(trial);
        this.text = trial;
        this.#last = undefined;
        return out;
      } catch (error) {
        if (!(await this.#signalled(error))) throw error;
      }
    }
  }

  /** `run` that leaves the head as it was, for work a second mint runs again on the same pages. */
  async trial<T>(work: (text: Text) => T): Promise<T> {
    for (;;) {
      try {
        const out = work(this.text.clone());
        this.#last = undefined;
        return out;
      } catch (error) {
        if (!(await this.#signalled(error))) throw error;
      }
    }
  }

  /**
   * `run` for work that writes nothing: on the head itself, which a load fills and nothing else
   * changes, so no step clones it.
   */
  async read<T>(work: (text: Text) => T): Promise<T> {
    for (;;) {
      try {
        const out = work(this.text);
        this.#last = undefined;
        return out;
      } catch (error) {
        if (!(await this.#signalled(error))) throw error;
      }
    }
  }

  /**
   * `read` of `work` on each of `items` in turn, so every order page the lot steps into is loaded
   * by a call of its own, and a `run` over all of them is never started again from a load.
   */
  async reach<T>(items: Iterable<T>, work: (text: Text, item: T) => void): Promise<void> {
    for (const item of items) await this.read((text) => work(text, item));
  }

  /**
   * `read` for a walk that keeps its own place (`Walk`), so a load costs it nothing already done:
   * whether `work` completed, `false` once `meter` holds no step back for the next load.
   */
  async walk(work: (text: Text) => void, meter: Meter): Promise<boolean> {
    for (let loaded = false; ; loaded = true) {
      if (loaded && (await meter.spent())) return false;
      try {
        work(this.text);
        this.#last = undefined;
        return true;
      } catch (error) {
        if (!(await this.#signalled(error))) throw error;
      }
    }
  }

  /**
   * Load every page of the view the version `roots` names, a level of the tree at a time, so a
   * render steps into no unloaded page and runs once rather than from the start at each.
   */
  async view(roots: Roots): Promise<void> {
    let level = Store.tops(roots).filter((key) => key.position.tree === "view");
    while (level.length > 0) {
      const pages = await Promise.all(level.map((key) => this.store.fetch(key)));
      level.forEach((key, at) => {
        const page = pages[at];
        if (page !== undefined) this.text.load(page, key);
      });
      level = pages.flatMap(Store.children);
    }
  }

  /**
   * `run`, while the transaction holds `meter`'s step back and `keep` takes what it answers:
   * `undefined`, the head as it was, once a load would read into the step or `keep` refuses. A
   * placement is metered by the work it does, never by a constant.
   */
  async fit<T>(
    work: (text: Text) => T,
    meter: Meter,
    keep: (out: T) => boolean,
  ): Promise<T | undefined> {
    for (let loaded = false; ; loaded = true) {
      if (loaded && (await meter.spent())) return undefined;
      const trial = this.text.clone();
      try {
        const out = work(trial);
        if (!keep(out)) return undefined;
        this.text = trial;
        this.#last = undefined;
        return out;
      } catch (error) {
        if (!(await this.#signalled(error))) throw error;
      }
    }
  }

  /** Load what `error` signals for, when it is a load signal; a signal asked for twice breaks. */
  async #signalled(error: unknown): Promise<boolean> {
    const lookup = Lookup.decode(error);
    const need = Need.decode(error);
    const named =
      lookup !== undefined
        ? `id ${lookup.id.writer.hex}:${lookup.id.clock}`
        : need === undefined
          ? undefined
          : `${need.kind} ${need.key?.key ?? need.position.key}`;
    if (named === undefined) {
      const fetched = await this.standing.fetch(error);
      if (fetched) this.signals += 1;
      return fetched;
    }
    if (named === this.#last)
      throw new EmbeddedInvariantError(`sequencer: ${named} asked for again`);
    this.#last = named;
    this.signals += 1;
    if (lookup !== undefined) await this.ids.fetch(lookup.id);
    else if (need !== undefined) await this.#load(need);
    return true;
  }

  /** Load the page `need` names, or the head's leaf at its position and its parents unloaded. */
  async #load(need: Need): Promise<void> {
    if (need.key !== undefined) {
      this.text.load(await this.store.fetch(need.key), need.key);
      return;
    }
    const chain: (readonly [Page, Key])[] = [];
    let position: Position | undefined = need.position;
    while (position !== undefined && !this.text.knows(position)) {
      const { page, key } = await this.store.at(position, this.ids.version);
      chain.push([page, key]);
      position = Pages.order(page).parent;
    }
    for (const [page, key] of chain.reverse()) this.text.load(page, key);
  }
}
