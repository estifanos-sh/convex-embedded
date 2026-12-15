import type { Id, TableNames } from "~convex/_generated/dataModel";

import { decodeInvite, type Invite } from "../../../lib/invite";

/**
 * What the canvas shows: nothing chosen, a space's pages, a page, the trash, settings, or an
 * invite link opened.
 */
export type Route =
  | { readonly kind: "home" }
  | { readonly kind: "space"; readonly id: Id<"spaces"> }
  | { readonly kind: "page"; readonly id: Id<"pages"> }
  | { readonly kind: "trash" }
  | { readonly kind: "settings" }
  | { readonly kind: "join"; readonly invite: Invite };

const HOME: Route = { kind: "home" };

/**
 * An id as the address names it, opaque to the app (Convex's `Id`): the query that reads it
 * refuses one that names no row.
 */
function named<T extends TableNames>(text: string): text is Id<T> {
  return text !== "";
}

/**
 * The route an address names: an invite link's `/join#<text>`, else its hash's `#/space/<id>`,
 * `#/page/<id>`, `#/trash` or `#/settings`.
 */
export function decodeRoute(address: { readonly href: string; readonly hash: string }): Route {
  const invite = decodeInvite(address.href);
  if (invite !== undefined) return { kind: "join", invite };
  const [kind, id] = address.hash.replace(/^#\/?/, "").split("/");
  if (kind === "trash") return { kind: "trash" };
  if (kind === "settings") return { kind: "settings" };
  const decoded = decodeURIComponent(id ?? "");
  if (kind === "page" && named<"pages">(decoded)) return { kind: "page", id: decoded };
  if (kind === "space" && named<"spaces">(decoded)) return { kind: "space", id: decoded };
  return HOME;
}

function encodeRoute(route: Exclude<Route, { kind: "join" }>): string {
  return route.kind === "page" || route.kind === "space"
    ? `#/${route.kind}/${encodeURIComponent(route.id)}`
    : route.kind === "home"
      ? "#/"
      : `#/${route.kind}`;
}

/** Where the app is, kept in the address so back and forward move through it. */
export class Router {
  #route: Route = decodeRoute(location);
  readonly #listeners = new Set<() => void>();

  get route(): Route {
    return this.#route;
  }

  /**
   * Moves to `route`. Leaving an invite link replaces its address, so its text stays in no
   * history entry once the link is used or put aside.
   */
  go(route: Exclude<Route, { kind: "join" }>): void {
    const hash = encodeRoute(route);
    if (location.pathname !== "/") history.replaceState(null, "", `/${hash}`);
    else if (location.hash !== hash) location.hash = hash;
    this.#write(route);
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    if (this.#listeners.size === 0) addEventListener("hashchange", this.#changed);
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
      if (this.#listeners.size === 0) removeEventListener("hashchange", this.#changed);
    };
  };

  readonly #changed = (): void => this.#write(decodeRoute(location));

  #write(route: Route): void {
    const now = this.#route;
    if (
      now.kind === route.kind &&
      (now.kind !== "page" || route.kind !== "page" || now.id === route.id) &&
      (now.kind !== "space" || route.kind !== "space" || now.id === route.id) &&
      (now.kind !== "join" || route.kind !== "join" || sameInvite(now.invite, route.invite))
    )
      return;
    this.#route = route;
    for (const listener of this.#listeners) listener();
  }
}

function sameInvite(one: Invite, other: Invite): boolean {
  return one.kind === "whole"
    ? other.kind === "whole" && one.text === other.text
    : other.kind === "cut";
}
