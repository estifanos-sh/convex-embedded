import type { Id } from "$convex/_generated/dataModel";

import type { Invite } from "../../lib/invite";
import { Signal } from "../../lib/signal";

/** Where a screen of the app stands. */
export type Route =
  | { readonly kind: "page"; readonly space: Id<"spaces">; readonly page: Id<"pages"> }
  | { readonly kind: "space"; readonly space: Id<"spaces"> }
  | { readonly kind: "search"; readonly query: string }
  | { readonly kind: "trash" }
  | { readonly kind: "settings" }
  | { readonly kind: "devices" }
  | { readonly kind: "add" }
  | { readonly kind: "approve"; readonly request: string }
  | { readonly kind: "recovery" }
  | { readonly kind: "unlock" }
  | { readonly kind: "share"; readonly space: Id<"spaces"> }
  | { readonly kind: "join"; readonly invite: Invite }
  | { readonly kind: "scan" }
  | { readonly kind: "history"; readonly space: Id<"spaces">; readonly page: Id<"pages"> }
  | { readonly kind: "comments"; readonly space: Id<"spaces">; readonly page: Id<"pages"> }
  | { readonly kind: "icon"; readonly page: Id<"pages"> }
  | { readonly kind: "tags"; readonly page: Id<"pages"> };

/** A route on the stack, keyed so the native stack keeps its screen across renders. */
export interface Screen {
  readonly key: string;
  readonly route: Route;
}

/**
 * The app's navigation: the stack of screens over the workspace, and on a wide window the page the
 * sidebar shows beside itself. A native back (an edge swipe, Android's back) ends at `dismissed`,
 * which drops the screen and every screen above it.
 */
export class Navigator {
  readonly screens = new Signal<readonly Screen[]>([]);
  /** The page a wide window shows beside the sidebar. */
  readonly beside = new Signal<Extract<Route, { kind: "page" }> | null>(null);
  #serial = 0;

  /** Opens a page: beside the sidebar when wide, else pushed over what is open. */
  open(space: Id<"spaces">, page: Id<"pages">, wide: boolean): void {
    const route = { kind: "page", space, page } as const;
    if (wide) {
      this.beside.write(route);
      this.screens.write(this.screens.get().filter((screen) => screen.route.kind !== "page"));
      return;
    }
    const top = this.screens.get().at(-1)?.route;
    if (top?.kind === "page" && top.page === page) return;
    this.push(route);
  }

  push(route: Route): void {
    this.screens.write([...this.screens.get(), { key: `${route.kind}:${++this.#serial}`, route }]);
  }

  /** Replaces the whole stack with `routes`, as a link names where to land. */
  reset(routes: readonly Route[]): void {
    this.screens.write(routes.map((route) => ({ key: `${route.kind}:${++this.#serial}`, route })));
  }

  pop(): void {
    this.screens.write(this.screens.get().slice(0, -1));
  }

  dismissed(key: string): void {
    const screens = this.screens.get();
    const at = screens.findIndex((screen) => screen.key === key);
    if (at >= 0) this.screens.write(screens.slice(0, at));
  }

  /** A page that left the workspace (trashed, purged) closes wherever it is shown. */
  closed(page: Id<"pages">): void {
    if (this.beside.get()?.page === page) this.beside.write(null);
    const screens = this.screens.get();
    const at = screens.findIndex((screen) => "page" in screen.route && screen.route.page === page);
    if (at >= 0) this.screens.write(screens.slice(0, at));
  }
}
