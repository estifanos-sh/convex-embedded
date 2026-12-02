import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Pages } from "../../../lib/pages";
import type { BlockRow } from "./block";
import { PAGE } from "./body";

const kept = (): void => {};

/**
 * The reads of every page opened this session, held until the browser page closes so a page
 * opened again answers at once and edits offline: its row with its tags and lock, its outline,
 * every page of its blocks, and its attachments. The editor's watches of the same queries share
 * these subscriptions; a page whose row is gone lets go of its own.
 */
export class Held {
  readonly #stops = new Map<Id<"pages">, () => void>();

  constructor(private readonly client: ConvexEmbeddedClient) {}

  hold(id: Id<"pages">): void {
    if (this.#stops.has(id)) return;
    const args = { id };
    const read = this.client.watchQuery(api.pages.get, args);
    const pages = new Pages<BlockRow>(
      (paginationOpts) => this.client.watchQuery(api.pages.blocks, { id, paginationOpts }),
      PAGE,
    );
    const stops = [
      read.onUpdate(() => {
        let row: unknown;
        try {
          row = read.localQueryResult();
        } catch {
          return;
        }
        if (row === null) this.release(id);
      }),
      this.client.watchQuery(api.pages.outline, args).onUpdate(kept),
      pages.subscribe(() => {
        if (pages.snapshot.status === "CanLoadMore") pages.loadMore();
      }),
      this.client.watchQuery(api.files.list, { page: id }).onUpdate(kept),
    ];
    this.#stops.set(id, () => {
      for (const stop of stops) stop();
    });
  }

  release(id: Id<"pages">): void {
    const stop = this.#stops.get(id);
    this.#stops.delete(id);
    stop?.();
  }
}
