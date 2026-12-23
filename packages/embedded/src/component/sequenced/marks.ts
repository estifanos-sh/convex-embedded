import type { Doc, QueryCtx } from "../server";
import type { Listed } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Listed} */
export class Marks {
  #newest: Promise<Doc<"fieldSeeded"> | null> | undefined;
  readonly #kept = new Map<string, Promise<Doc<"fieldSeeded"> | null>>();

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    private readonly slot: string,
  ) {}

  async *walk(): AsyncGenerator<Doc<"fieldSeeded">> {
    const newest = await this.#top();
    if (newest === null) return;
    yield newest;
    for (const { mark } of [...newest.kept].reverse()) {
      const held = await this.#get(mark);
      if (held !== null) yield held;
    }
  }

  #top(): Promise<Doc<"fieldSeeded"> | null> {
    const { db, field, slot } = this;
    this.#newest ??= db
      .query("fieldSeeded")
      .withIndex("by_slot", (q) => q.eq("field", field).eq("slot", slot))
      .order("desc")
      .first();
    return this.#newest;
  }

  #get(mark: Doc<"fieldSeeded">["_id"]): Promise<Doc<"fieldSeeded"> | null> {
    const held = this.#kept.get(mark);
    if (held !== undefined) return held;
    const read = this.db.get("fieldSeeded", mark);
    this.#kept.set(mark, read);
    return read;
  }
}
