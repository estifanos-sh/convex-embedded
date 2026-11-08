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
    private readonly snapshot: bigint,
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
    for await (const doc of this.db
      .query("fieldLog")
      .withIndex("by_flagged", (q) =>
        q.eq("field", this.field).eq("rendered", true).eq("writer", writer),
      )
      .order("desc"))
      if (this.#visible(doc)) return Math.max(view.get(writer), doc.counter);
    return view.get(writer);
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
    for await (const doc of this.db
      .query("fieldLog")
      .withIndex("by_flagged", (q) =>
        q.eq("field", this.field).eq("rendered", true).eq("writer", writer).gte("counter", counter),
      ))
      if (this.#visible(doc)) {
        this.#flagged.set(writer, doc.counter);
        return true;
      }
    this.#unflagged.set(writer, counter);
    return false;
  }

  #visible(doc: Doc<"fieldLog">): boolean {
    return typeof doc.ts === "bigint" && doc.ts <= this.snapshot;
  }
}
