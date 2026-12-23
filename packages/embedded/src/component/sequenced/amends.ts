import type { WithoutSystemFields } from "convex/server";

import type { Doc, MutationCtx } from "../server";
import type { Amended, Retired } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Sealed } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Flipped } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Amended} */
export class Amends {
  readonly #ended = new Map<string, boolean>();

  constructor(private readonly db: MutationCtx["db"]) {}

  /** {@link Flipped}, {@link Amended} */
  async file(amend: WithoutSystemFields<Doc<"amends">>): Promise<void> {
    if ((await this.#over(amend.writer)) || (await this.#retired(amend.writer, amend.counter)))
      return;
    await this.db.insert("amends", amend);
  }

  /** {@link Amended} */
  async #retired(writer: string, counter: number): Promise<boolean> {
    return (
      (await this.db
        .query("admissions")
        .withIndex("by_writer_and_amended", (q) =>
          q.eq("writer", writer).gte("retiredAmends.counter", counter),
        )
        .first()) !== null
    );
  }

  /** {@link Sealed}, {@link Retired} */
  async #over(writer: string): Promise<boolean> {
    const known = this.#ended.get(writer);
    if (known !== undefined) return known;
    const ended =
      (await this.db
        .query("admissions")
        .withIndex("by_ended_and_writer", (q) => q.eq("ended", "sealed").eq("writer", writer))
        .first()) !== null ||
      (await this.db
        .query("admissions")
        .withIndex("by_ended_and_writer", (q) => q.eq("ended", "retired").eq("writer", writer))
        .first()) !== null;
    this.#ended.set(writer, ended);
    return ended;
  }
}
