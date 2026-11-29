import type { Doc, QueryCtx } from "../server";
import type { Listed } from "../../../../../docs/spec/fields/log.yaml";

/**
 * A slot's marks, newest first ({@link Listed}), read once as one descending stream however many
 * of a push's folds walk them: they write no mark, so what it read stands.
 */
export class Marks {
  readonly #read: Promise<Doc<"fieldSeeded"> | null>[] = [];
  #stream: AsyncIterator<Doc<"fieldSeeded">> | undefined;

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    private readonly slot: string,
  ) {}

  async *walk(): AsyncGenerator<Doc<"fieldSeeded">> {
    for (let at = 0; ; at += 1) {
      const mark = await this.#at(at);
      if (mark === null) return;
      yield mark;
    }
  }

  #at(at: number): Promise<Doc<"fieldSeeded"> | null> {
    const held = this.#read[at];
    if (held !== undefined) return held;
    const read =
      at === 0
        ? this.#next()
        : this.#at(at - 1).then(async (later) => (later === null ? null : await this.#next()));
    this.#read[at] = read;
    return read;
  }

  async #next(): Promise<Doc<"fieldSeeded"> | null> {
    const { db, field, slot } = this;
    this.#stream ??= db
      .query("fieldSeeded")
      .withIndex("by_slot", (q) => q.eq("field", field).eq("slot", slot))
      .order("desc")
      [Symbol.asyncIterator]();
    const next = await this.#stream.next();
    return next.done === true ? null : next.value;
  }
}
