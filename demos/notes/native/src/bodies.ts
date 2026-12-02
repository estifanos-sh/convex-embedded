import type { Id } from "$convex/_generated/dataModel";

import { createContext } from "react";

import { Body } from "./body";

/** The pages opened so far, each body read once and kept while the app runs. */
export class Bodies {
  readonly #held = new Map<Id<"pages">, Body>();

  open(space: Id<"spaces">, id: Id<"pages">, sealed: boolean): Body {
    const held = this.#held.get(id);
    if (held !== undefined) return held;
    const body = Body.open(space, id, sealed);
    this.#held.set(id, body);
    return body;
  }

  close(): void {
    for (const body of this.#held.values()) body.close();
    this.#held.clear();
  }
}

/** The app's one `Bodies`, which the root makes and every page screen reads. */
export const Shelf = createContext(new Bodies());
