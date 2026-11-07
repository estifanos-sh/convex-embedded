import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Pages } from "../../../lib/pages";
import type { BlockRow } from "./block";
import { PAGE } from "./body";

const kept = (): void => {};

/**
 * The reads of every document opened this session, held until the page closes so a document
 * opened again answers at once and edits offline: its row, its outline, every page of its
 * blocks, its likes and tags, its attachments, and its review. The editor's watches of the same queries share
 * these subscriptions; a document whose row is gone lets go of its own.
 */
export class Held {
  readonly #stops = new Map<Id<"documents">, () => void>();

  constructor(private readonly client: ConvexEmbeddedClient) {}

  hold(id: Id<"documents">): void {
    if (this.#stops.has(id)) return;
    const args = { id };
    const read = this.client.watchQuery(api.documents.read, args);
    const pages = new Pages<BlockRow>(
      (paginationOpts) => this.client.watchQuery(api.documents.blocks, { id, paginationOpts }),
      PAGE,
    );
    const stops = [
      read.onUpdate(() => {
        let rows: readonly unknown[] | undefined;
        try {
          rows = read.localQueryResult();
        } catch {
          return;
        }
        if (rows?.length === 0) this.release(id);
      }),
      this.client.watchQuery(api.documents.outline, args).onUpdate(kept),
      pages.subscribe(() => {
        if (pages.snapshot.status === "CanLoadMore") pages.loadMore();
      }),
      this.client.watchQuery(api.meta.get, args).onUpdate(kept),
      this.client.watchQuery(api.files.list, { documentId: id }).onUpdate(kept),
      this.client.watchQuery(api.review.get, args).onUpdate(kept),
    ];
    this.#stops.set(id, () => {
      for (const stop of stops) stop();
    });
  }

  release(id: Id<"documents">): void {
    const stop = this.#stops.get(id);
    this.#stops.delete(id);
    stop?.();
  }
}
