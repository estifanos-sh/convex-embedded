import { ConvexError, v, type Infer, type Value } from "convex/values";

import type { Usage } from "../../lib/limit";
import { DocumentSize } from "../../lib/size";
import { Meter } from "../meter";
import type { QueryCtx } from "../server";
import { CAPABILITY_CODES } from "./capabilities";
import type { Many } from "../../../../../docs/spec/fields/feeds.yaml";

type Refused = Infer<typeof Fieldwise.refusedValidator>;

/**
 * One snapshot request's fields ({@link Many}), answered in order, as many as the
 * transaction holds room for, at least the first; the device asks again for the rest. A field
 * whose capability is refused is answered refused, and the others go on: every capability is
 * checked before a field's first write, so a refused field wrote nothing.
 */
export class Fieldwise {
  /** A field's refusal, as its capability check threw it. */
  static readonly refusedValidator = v.object({
    refused: v.object({ message: v.string(), data: v.any() }),
  });

  static async each<Item, Answer extends Value>(
    this: void,
    ctx: Pick<QueryCtx, "meta">,
    items: readonly Item[],
    run: (item: Item) => Promise<Answer>,
  ): Promise<(Answer | Refused)[]> {
    const meter = new Meter(ctx);
    const answers: (Answer | Refused)[] = [];
    let most: Partial<Usage> = {};
    let carried = 0;
    for (const item of items) {
      if (answers.length > 0 && !(await meter.reserve(Meter.plus(Meter.STEP, most)))) break;
      const before = await meter.used();
      let answer: Answer | Refused;
      try {
        answer = await run(item);
      } catch (error) {
        const refused = Fieldwise.#refused(error);
        if (refused === undefined) throw error;
        answer = refused;
      }
      const size = DocumentSize.value(answer);
      if (answers.length > 0 && (await meter.oversize(carried + size)) !== undefined) break;
      carried += size;
      answers.push(answer);
      most = Meter.most(most, before, await meter.used());
    }
    return answers;
  }

  static #refused(this: void, error: unknown): Refused | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const data: unknown = error.data;
    if (typeof data !== "object" || data === null || !("refusal" in data)) return undefined;
    const code = CAPABILITY_CODES.find((known) => known === data.refusal);
    if (code === undefined) return undefined;
    return { refused: { message: error.message, data: error.data } };
  }
}
