import type { Doc, QueryCtx } from "../server";
import { View } from "./view";
import type { Feed, Reread, Shown } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Shown}, {@link Reread} */
export class Display {
  #live: Promise<boolean> | undefined;
  #rendered: Promise<View> | undefined;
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
    if (
      doc.verdict === "rendered" ||
      (this.#shown.get(doc.writer) ?? 0) >= doc.counter ||
      (await this.#shows()).knows(doc.writer, doc.counter)
    )
      return true;
    if (doc.counter >= (this.#unshown.get(doc.writer) ?? Infinity)) return false;
    this.#ranges += 1;
    const flagged = await this.db
      .query("fieldLog")
      .withIndex("by_flagged", (q) =>
        q
          .eq("field", this.field)
          .eq("verdict", "rendered")
          .eq("writer", doc.writer)
          .gte("counter", doc.counter),
      )
      .first();
    if (flagged === null) {
      this.#unshown.set(doc.writer, doc.counter);
      return false;
    }
    this.#shown.set(doc.writer, flagged.counter);
    return true;
  }

  async get(writer: string): Promise<number> {
    if (!(await this.#lives())) return 0;
    const folded = (await this.#shows()).get(writer);
    const flagged = await this.db
      .query("fieldLog")
      .withIndex("by_flagged", (q) =>
        q
          .eq("field", this.field)
          .eq("verdict", "rendered")
          .eq("writer", writer)
          .gt("counter", folded),
      )
      .order("desc")
      .first();
    return flagged?.counter ?? folded;
  }

  async #lives(): Promise<boolean> {
    return await (this.#live ??= this.db
      .query("fieldLive")
      .withIndex("by_field", (q) => q.eq("field", this.field))
      .first()
      .then((live) => live !== null));
  }

  async #shows(): Promise<View> {
    return await (this.#rendered ??= this.db
      .query("fieldRendered")
      .withIndex("by_field", (q) => q.eq("field", this.field))
      .first()
      .then((rendered) => (rendered === null ? new View() : View.decode(rendered.shown))));
  }
}
