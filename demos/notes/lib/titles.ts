import type { ConvexReactClient } from "convex/react";

import { api } from "../convex/_generated/api.ts";
import type { Id } from "../convex/_generated/dataModel.ts";
import { Title } from "./title.ts";
import { unsealed } from "./workspace.ts";

/**
 * A page's title as its field edits it: each keystroke is rebased by `pages:editTitle` onto the
 * title its run reads (a shared page's merged, a private page's sealed), and each title
 * `pages:get` answers is read as it arrives.
 */
export class PageTitle extends Title {
  constructor(
    private readonly client: ConvexReactClient,
    space: Id<"spaces">,
    private readonly page: Id<"pages">,
    seed = "",
  ) {
    super(
      (edit) =>
        client.mutation(api.pages.editTitle, {
          space,
          id: page,
          title: edit.next,
          ...(edit.base === undefined ? {} : { base: edit.base }),
        }),
      seed,
    );
  }

  /**
   * Reads each title the page's watch delivers until the returned stop. A read reaches the title
   * as the watch delivers it, never from a render's effect: a read delivered while a save was
   * pending, taken once the save resolved, would undo what was typed. A refused read is the
   * screen's to show, through its own `pages:get`; it leaves the title as it was.
   */
  follow(): () => void {
    const watch = this.client.watchQuery(api.pages.get, { id: this.page });
    const read = (): void => {
      let answer;
      try {
        answer = watch.localQueryResult();
      } catch {
        return;
      }
      const name =
        answer === undefined || answer === null ? undefined : unsealed<string>(answer.page.title);
      if (name !== undefined) this.read(name);
    };
    const stop = watch.onUpdate(read);
    read();
    return stop;
  }
}
