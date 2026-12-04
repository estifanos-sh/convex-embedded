import type { Id } from "~convex/_generated/dataModel";

/** What the canvas shows: nothing chosen, a page, the trash, or settings. */
export type Route =
  | { readonly kind: "home" }
  | { readonly kind: "page"; readonly id: Id<"pages"> }
  | { readonly kind: "trash" }
  | { readonly kind: "settings" };

const HOME: Route = { kind: "home" };

/** A page id as the address names it; the device answers whether it stands. */
function page(text: string): text is Id<"pages"> {
  return /^[\w|-]+$/.test(text);
}

/** The route an address's hash names, `#/page/<id>`, `#/trash` or `#/settings`. */
export function decodeRoute(hash: string): Route {
  const [kind, id] = hash.replace(/^#\/?/, "").split("/");
  if (kind === "trash") return { kind: "trash" };
  if (kind === "settings") return { kind: "settings" };
  const decoded = decodeURIComponent(id ?? "");
  if (kind === "page" && page(decoded)) return { kind: "page", id: decoded };
  return HOME;
}

function encodeRoute(route: Route): string {
  return route.kind === "page"
    ? `#/page/${encodeURIComponent(route.id)}`
    : route.kind === "home"
      ? "#/"
      : `#/${route.kind}`;
}

/** Where the app is, kept in the address so back and forward move through it. */
export class Router {
  #route: Route = decodeRoute(location.hash);
  readonly #listeners = new Set<() => void>();

  get route(): Route {
    return this.#route;
  }

  go(route: Route): void {
    const hash = encodeRoute(route);
    if (location.hash !== hash) location.hash = hash;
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

  readonly #changed = (): void => this.#write(decodeRoute(location.hash));

  #write(route: Route): void {
    const now = this.#route;
    if (
      now.kind === route.kind &&
      (now.kind !== "page" || route.kind !== "page" || now.id === route.id)
    )
      return;
    this.#route = route;
    for (const listener of this.#listeners) listener();
  }
}
