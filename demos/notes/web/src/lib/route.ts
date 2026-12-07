import type { Id } from "~convex/_generated/dataModel";

/**
 * What the canvas shows: nothing chosen, a page, the trash, settings, or an invite link opened,
 * its `code` the link's path and its `text` the fragment no server receives
 * (docs/spec/sync/keys.yaml, Invited).
 */
export type Route =
  | { readonly kind: "home" }
  | { readonly kind: "page"; readonly id: Id<"pages"> }
  | { readonly kind: "trash" }
  | { readonly kind: "settings" }
  | { readonly kind: "join"; readonly code: string; readonly text: string };

const HOME: Route = { kind: "home" };

/** A page id as the address names it; the device answers whether it stands. */
function page(text: string): text is Id<"pages"> {
  return /^[\w|-]+$/.test(text);
}

/**
 * The route an address names: an invite link's `/join/<code>#<text>`, else its hash's
 * `#/page/<id>`, `#/trash` or `#/settings`.
 */
export function decodeRoute(path: string, hash: string): Route {
  const joined = /^\/join\/([0-9a-z-]+)\/?$/.exec(path);
  if (joined?.[1] !== undefined) return { kind: "join", code: joined[1], text: hash.slice(1) };
  const [kind, id] = hash.replace(/^#\/?/, "").split("/");
  if (kind === "trash") return { kind: "trash" };
  if (kind === "settings") return { kind: "settings" };
  const decoded = decodeURIComponent(id ?? "");
  if (kind === "page" && page(decoded)) return { kind: "page", id: decoded };
  return HOME;
}

function encodeRoute(route: Exclude<Route, { kind: "join" }>): string {
  return route.kind === "page"
    ? `#/page/${encodeURIComponent(route.id)}`
    : route.kind === "home"
      ? "#/"
      : `#/${route.kind}`;
}

/** Where the app is, kept in the address so back and forward move through it. */
export class Router {
  #route: Route = decodeRoute(location.pathname, location.hash);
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

  /**
   * The open page `from`, made on this device, now reads as its hosted id `to`
   * (`docs/spec/storage/ids.md`, Settled): the address names it by `to` in place, so a copied
   * address opens it on any device, while the page stays built under `from`, which still reads it.
   */
  settle(from: Id<"pages">, to: Id<"pages">): void {
    const now = this.#route;
    if (now.kind !== "page" || now.id !== from) return;
    history.replaceState(history.state, "", encodeRoute({ kind: "page", id: to }));
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    if (this.#listeners.size === 0) addEventListener("hashchange", this.#changed);
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
      if (this.#listeners.size === 0) removeEventListener("hashchange", this.#changed);
    };
  };

  readonly #changed = (): void => this.#write(decodeRoute(location.pathname, location.hash));

  #write(route: Route): void {
    const now = this.#route;
    if (
      now.kind === route.kind &&
      (now.kind !== "page" || route.kind !== "page" || now.id === route.id) &&
      (now.kind !== "join" || route.kind !== "join" || now.text === route.text)
    )
      return;
    this.#route = route;
    for (const listener of this.#listeners) listener();
  }
}
