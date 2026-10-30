import type { Id } from "$convex/_generated/dataModel";

import { Body } from "./body";

/**
 * The bodies of the notes opened this session, each held until the list's screen goes: a note
 * opened again answers at once from the reads it already holds, as the other demos keep theirs.
 */
export class Bodies {
  readonly #held = new Map<Id<"documents">, Body>();

  open(id: Id<"documents">): Body {
    const held = this.#held.get(id);
    if (held !== undefined) return held;
    const body = Body.open(id);
    this.#held.set(id, body);
    return body;
  }

  get(id: Id<"documents">): Body | undefined {
    return this.#held.get(id);
  }

  close(): void {
    for (const body of this.#held.values()) body.close();
    this.#held.clear();
  }
}
