import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Title } from "../../../lib/title";
import { title as named } from "../../../lib/workspace";

/**
 * One title binding per page opened this session, kept across switches so a page switched back
 * to while its writes resolve is still shown through the binding that knows them. A shared page's
 * title is `e.text`, each keystroke rebased by `pages:editTitle` onto the title its run reads and
 * merged; a private page's is sealed, written whole, the head run deciding between two.
 */
export class Titles {
  readonly #held = new Map<Id<"pages">, Title>();

  constructor(private readonly client: ConvexEmbeddedClient) {}

  /** The binding of `id`; `seed` is read only when the binding is made. */
  get(id: Id<"pages">, space: Id<"spaces">, sealed: boolean, seed: string): Title {
    const held = this.#held.get(id);
    if (held !== undefined) return held;
    const created = new Title(
      (edit) =>
        sealed
          ? this.client.mutation(api.pages.sealTitle, { space, id, sealed: edit.next })
          : this.client.mutation(api.pages.editTitle, {
              id,
              title: edit.next,
              ...(edit.base === undefined ? {} : { base: edit.base }),
            }),
      seed,
    );
    this.#held.set(id, created);
    return created;
  }

  /**
   * Feeds `id`'s binding each title the page's watch delivers until the returned stop. A read
   * reaches the binding as the watch delivers it, never from a render's effect: a read delivered
   * while a save was pending, taken once the save resolved, would undo what was typed.
   */
  watch(id: Id<"pages">, binding: Title): () => void {
    const watch = this.client.watchQuery(api.pages.get, { id });
    const read = (): void => {
      let answer;
      try {
        answer = watch.localQueryResult();
      } catch {
        return;
      }
      if (answer !== undefined && answer !== null) binding.read(named(answer.page));
    };
    const stop = watch.onUpdate(read);
    read();
    return stop;
  }

  /** Every binding dropped, as a move to another identity's partition drops what it held. */
  clear(): void {
    this.#held.clear();
  }
}
