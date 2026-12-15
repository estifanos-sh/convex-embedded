import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import type { Id } from "~convex/_generated/dataModel";

import { Signal } from "../../../lib/signal";
import { PageTitle } from "../../../lib/titles";

/**
 * One title per page opened this session, kept across switches so a page switched back to while
 * its writes resolve is still shown through the title that knows them.
 */
export class Titles {
  /** The titles opened, a new map each time one opens: a render reads its page's from it. */
  readonly held = new Signal<ReadonlyMap<Id<"pages">, PageTitle>>(new Map());

  constructor(private readonly client: ConvexEmbeddedClient) {}

  /** Opens the title of `id` unless it is held; `seed` is read only when the title is made. */
  open(id: Id<"pages">, space: Id<"spaces">, seed: string): void {
    if (this.held.get().has(id)) return;
    const created = new PageTitle(this.client, space, id, seed);
    this.held.write(new Map([...this.held.get(), [id, created]]));
  }

  /** Every title dropped, as a move to another identity's partition drops what it held. */
  clear(): void {
    this.held.write(new Map());
  }
}
