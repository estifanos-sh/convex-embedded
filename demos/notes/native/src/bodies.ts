import type { Id } from "$convex/_generated/dataModel";

import { Body } from "./body";

export class Bodies {
  readonly #held = new Map<Id<"pages">, Body>();

  open(space: Id<"spaces">, id: Id<"pages">): Body {
    const held = this.#held.get(id);
    if (held !== undefined) return held;
    const body = Body.open(space, id);
    this.#held.set(id, body);
    return body;
  }

  get(id: Id<"pages">): Body | undefined {
    return this.#held.get(id);
  }

  close(): void {
    for (const body of this.#held.values()) body.close();
    this.#held.clear();
  }
}
