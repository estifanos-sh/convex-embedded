import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Signal } from "../../../lib/signal";
import { Title } from "../../../lib/title";
import { unsealed } from "../../../lib/workspace";

/**
 * One title binding per page opened this session, kept across switches so a page switched back
 * to while its writes resolve is still shown through the binding that knows them. Each keystroke
 * is rebased by `pages:editTitle` onto the title its run reads: a shared page's merged, a private
 * page's sealed, the head run deciding between two.
 */
export class Titles {
  /** The bindings opened, a new map each time one opens: a render reads its page's from it. */
  readonly held = new Signal<ReadonlyMap<Id<"pages">, Title>>(new Map());

  constructor(private readonly client: ConvexEmbeddedClient) {}

  /** Opens the binding of `id` unless it is held; `seed` is read only when the binding is made. */
  open(id: Id<"pages">, space: Id<"spaces">, seed: string): void {
    if (this.held.get().has(id)) return;
    const created = new Title(
      (edit) =>
        this.client.mutation(api.pages.editTitle, {
          space,
          id,
          title: edit.next,
          ...(edit.base === undefined ? {} : { base: edit.base }),
        }),
      seed,
    );
    this.held.write(new Map([...this.held.get(), [id, created]]));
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
      const name =
        answer === undefined || answer === null ? undefined : unsealed<string>(answer.page.title);
      if (name !== undefined) binding.read(name);
    };
    const stop = watch.onUpdate(read);
    read();
    return stop;
  }

  /** Every binding dropped, as a move to another identity's partition drops what it held. */
  clear(): void {
    this.held.write(new Map());
  }
}
