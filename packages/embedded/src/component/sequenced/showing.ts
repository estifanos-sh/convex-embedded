import type { Doc, QueryCtx } from "../server";
import type { Feed, Reread, Shown } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Shown}, {@link Reread} */
export class Showing {
  #live: Promise<boolean> | undefined;
  #ranges = 0;
  readonly #shown = new Map<string, number>();
  readonly #unshown = new Map<string, number>();

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
  ) {}

  /** {@link Feed} */
  get ranges(): number {
    return this.#ranges;
  }

  async knows(doc: Doc<"fieldLog">): Promise<boolean> {
    if (!(await this.#lives())) return false;
    if (doc.rendered === true || (this.#shown.get(doc.writer) ?? 0) >= doc.counter) return true;
    if (doc.counter >= (this.#unshown.get(doc.writer) ?? Infinity)) return false;
    this.#ranges += 1;
    const marked = await this.db
      .query("fieldShown")
      .withIndex("by_writer", (q) =>
        q.eq("field", this.field).eq("writer", doc.writer).gte("counter", doc.counter),
      )
      .first();
    if (marked === null) this.#ranges += 1;
    const shown =
      marked ??
      (await this.db
        .query("fieldLog")
        .withIndex("by_flagged", (q) =>
          q
            .eq("field", this.field)
            .eq("rendered", true)
            .eq("writer", doc.writer)
            .gte("counter", doc.counter),
        )
        .first());
    if (shown === null) {
      this.#unshown.set(doc.writer, doc.counter);
      return false;
    }
    this.#shown.set(doc.writer, shown.counter);
    return true;
  }

  async get(writer: string): Promise<number> {
    if (!(await this.#lives())) return 0;
    const flagged =
      (
        await this.db
          .query("fieldLog")
          .withIndex("by_flagged", (q) =>
            q.eq("field", this.field).eq("rendered", true).eq("writer", writer),
          )
          .order("desc")
          .first()
      )?.counter ?? 0;
    const marked = await this.db
      .query("fieldShown")
      .withIndex("by_writer", (q) =>
        q.eq("field", this.field).eq("writer", writer).gt("counter", flagged),
      )
      .order("desc")
      .first();
    return marked?.counter ?? flagged;
  }

  async #lives(): Promise<boolean> {
    return await (this.#live ??= this.db
      .query("fieldLive")
      .withIndex("by_field", (q) => q.eq("field", this.field))
      .first()
      .then((live) => live !== null));
  }
}
