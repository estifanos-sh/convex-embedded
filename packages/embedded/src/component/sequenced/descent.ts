import { decodeRoots } from "../../sequence/v2/roots";
import { EmbeddedInvariantError } from "../../lib/error";
import { type Key, Need, Pages, type Page, type Position } from "../../sequence/v2/store";
import { Text } from "../../sequence/v2/text";
import type { Meter } from "../meter";
import type { MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Head } from "./fields";
import { Ids, Lookup } from "./ids";
import { Store } from "./store";
import { Texts } from "./texts";
import { Tops } from "./tops";
import { Tracks } from "./tracks";

/**
 * A text's version as a placement or a read descends into it (architecture v2 §5.2, D13): opened
 * from its tops with its order unloaded, each step run on a clone and run again once the page it
 * signalled for is loaded, so a batch or a `B` reads the order pages its steps touch and the path
 * above each, O(h) a position, never the whole order. An id no loaded leaf holds is found through
 * `ids` at the version; a leaf found that way is read at the version, with each parent above it up
 * to one the tree holds.
 */
export class Descent<D extends QueryCtx["db"] = MutationCtx["db"]> {
  /** The last load signalled, so a placement asking for one twice breaks rather than spins. */
  #last: string | undefined;

  constructor(
    readonly store: Store<D>,
    readonly ids: Ids,
    public text: Text,
  ) {}

  /**
   * The head of `doc`, its order unloaded, with the overrides and marks its version row holds: no
   * read of the head row carries them, since only a placement reads them.
   */
  static async open(this: void, db: MutationCtx["db"], doc: Head): Promise<Descent> {
    if (doc.roots === undefined)
      throw new EmbeddedInvariantError("sequencer: a text with no roots");
    const store = new Store(db, doc.field, "", doc.seq);
    const ids = new Ids(db, doc.field, doc.seq);
    const version = await new Tops(db, doc.field).row(doc.seq);
    if (version.seq !== doc.seq)
      throw new EmbeddedInvariantError("sequencer: a head with no version at its seq");
    const held = Tracks.decode(version.tracks);
    const text = Text.open(
      0,
      decodeRoots(Bytes.of(doc.roots)),
      [...held.overrides],
      [...held.marks],
      Texts.of(doc.kind) === "rich",
      ids,
    );
    return new Descent(store, ids, text);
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
   * `run`, while the transaction holds `meter`'s step back and `keep` takes what it answers:
   * `undefined`, the head as it was, once a load would read into the step or `keep` refuses. A
   * placement is metered by the work it does, never by a constant.
   */
  async fit<T>(
    work: (text: Text) => T,
    meter: Meter,
    keep: (out: T) => boolean,
  ): Promise<T | undefined> {
    for (;;) {
      if (await meter.spent()) return undefined;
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
    if (named === undefined) return false;
    if (named === this.#last)
      throw new EmbeddedInvariantError(`sequencer: ${named} asked for again`);
    this.#last = named;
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
    for (let at = chain.length - 1; at >= 0; at--) {
      const [page, key] = chain[at] as readonly [Page, Key];
      this.text.load(page, key);
    }
  }
}
