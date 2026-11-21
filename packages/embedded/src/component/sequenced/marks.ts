import type { Doc, QueryCtx } from "../server";
import type { Listed } from "../../../../../docs/spec/fields/log.yaml";

/**
 * A slot's marks, newest first ({@link Listed}), each read once by a seek past the one after it,
 * however many of a push's folds walk them: they write no mark, so what it read stands.
 */
export class Marks {
  readonly #read: Promise<Doc<"fieldSeeded"> | null>[] = [];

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
        ? this.#slot().order("desc").first()
        : this.#at(at - 1).then(async (later) =>
            later === null ? null : await this.#before(later),
          );
    this.#read[at] = read;
    return read;
  }

  async #before({ ts, seq }: Doc<"fieldSeeded">): Promise<Doc<"fieldSeeded"> | null> {
    const { db, field, slot } = this;
    const same = await db
      .query("fieldSeeded")
      .withIndex("by_slot", (q) =>
        q.eq("field", field).eq("slot", slot).eq("ts", ts).lt("seq", seq),
      )
      .order("desc")
      .first();
    return (
      same ??
      (await db
        .query("fieldSeeded")
        .withIndex("by_slot", (q) => q.eq("field", field).eq("slot", slot).lt("ts", ts))
        .order("desc")
        .first())
    );
  }

  #slot() {
    const { db, field, slot } = this;
    return db
      .query("fieldSeeded")
      .withIndex("by_slot", (q) => q.eq("field", field).eq("slot", slot));
  }
}
