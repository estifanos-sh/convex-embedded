import type { Doc, QueryCtx } from "../server";
import { View } from "./view";
import type { Reread, Shown } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Shown}, {@link Reread} */
export class Showing {
  #rendered: Promise<View | undefined> | undefined;
  readonly #flagged = new Map<string, number>();
  readonly #unflagged = new Map<string, number>();

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
  ) {}

  async knows(doc: Doc<"fieldLog">): Promise<boolean> {
    const view = await this.#view();
    if (view === undefined) return false;
    if (doc.rendered === true || view.knows(doc.writer, doc.counter)) return true;
    return await this.#flags(doc.writer, doc.counter);
  }

  async get(writer: string): Promise<number> {
    const view = await this.#view();
    if (view === undefined) return 0;
    const last = await this.db
      .query("fieldLog")
      .withIndex("by_flagged", (q) =>
        q.eq("field", this.field).eq("rendered", true).eq("writer", writer),
      )
      .order("desc")
      .first();
    return Math.max(view.get(writer), last?.counter ?? 0);
  }

  async #view(): Promise<View | undefined> {
    return await (this.#rendered ??= this.db
      .query("fieldRendered")
      .withIndex("by_field", (q) => q.eq("field", this.field))
      .unique()
      .then((rendered) => (rendered === null ? undefined : View.decode(rendered.shown))));
  }

  async #flags(writer: string, counter: number): Promise<boolean> {
    if ((this.#flagged.get(writer) ?? 0) >= counter) return true;
    if (counter >= (this.#unflagged.get(writer) ?? Infinity)) return false;
    const flagged = await this.db
      .query("fieldLog")
      .withIndex("by_flagged", (q) =>
        q.eq("field", this.field).eq("rendered", true).eq("writer", writer).gte("counter", counter),
      )
      .first();
    if (flagged === null) {
      this.#unflagged.set(writer, counter);
      return false;
    }
    this.#flagged.set(writer, flagged.counter);
    return true;
  }
}
