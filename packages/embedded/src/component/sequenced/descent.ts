import { decodeRoots } from "../../sequence/v2/roots";
import { EmbeddedInvariantError } from "../../lib/error";
import { type Key, Need, Pages, type Page, type Position } from "../../sequence/v2/store";
import { Text } from "../../sequence/v2/text";
import type { MutationCtx } from "../server";
import { Bytes } from "./bytes";
import type { Head } from "./fields";
import { Ids, Lookup } from "./ids";
import { Store } from "./store";
import { Tracks } from "./tracks";

/**
 * A text's head as a placement descends into it (architecture v2 §5.2, D13): opened from its tops
 * with every page unloaded, each step run on a clone and run again once the page it signalled for
 * is loaded, so a batch reads the pages its records touch and the path above each, O(h) a
 * placement, never the whole text. An id no loaded leaf holds is found through `ids`.
 */
export class Descent {
  private constructor(
    readonly store: Store<MutationCtx["db"]>,
    readonly ids: Ids,
    public text: Text,
  ) {}

  static open(this: void, db: MutationCtx["db"], doc: Head): Descent {
    if (doc.roots === undefined)
      throw new EmbeddedInvariantError("sequencer: a text with no roots");
    const store = new Store(db, doc.field, "", doc.seq);
    const ids = new Ids(db, doc.field);
    const held = Tracks.decode(doc.tracks);
    const text = Text.open(
      0,
      decodeRoots(Bytes.of(doc.roots)),
      [...held.overrides],
      [...held.marks],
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
    let last: string | undefined;
    for (;;) {
      const trial = this.text.clone();
      try {
        const out = work(trial);
        this.text = trial;
        return out;
      } catch (error) {
        const lookup = Lookup.decode(error);
        const need = Need.decode(error);
        const named =
          lookup !== undefined
            ? `id ${lookup.id.writer.hex}:${lookup.id.clock}`
            : need === undefined
              ? undefined
              : `${need.kind} ${need.key?.key ?? need.position.key}`;
        if (named === undefined) throw error;
        if (named === last) throw new EmbeddedInvariantError(`sequencer: ${named} asked for again`);
        last = named;
        if (lookup !== undefined) await this.ids.fetch(lookup.id);
        else if (need !== undefined) await this.#load(need);
      }
    }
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
      const { page, key } = await this.store.head(position);
      chain.push([page, key]);
      position = Pages.order(page).parent;
    }
    for (let at = chain.length - 1; at >= 0; at--) {
      const [page, key] = chain[at] as readonly [Page, Key];
      this.text.load(page, key);
    }
  }
}
