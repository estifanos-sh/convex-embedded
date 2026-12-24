import { type Infer, v } from "convex/values";

import type { Doc, MutationCtx } from "../server";
import type { Marked as MarkedLaw, Slot } from "../../../../../docs/spec/mutations/admission.yaml";

/** {@link MarkedLaw} */
export const skipValidator = () =>
  v.union(
    v.object({ kind: v.literal("none") }),
    v.object({ kind: v.literal("through"), counter: v.number() }),
  );
export type Skip = Infer<ReturnType<typeof skipValidator>>;
export type Skipped = "claimed" | "minted" | "amendable";

/** {@link MarkedLaw} */
export class Skips {
  static readonly NONE = {
    claimed: { kind: "none" },
    minted: { kind: "none" },
    amendable: { kind: "none" },
  } as const satisfies Record<Skipped, Skip>;

  /** {@link Slot} */
  static readonly WIDEST = {
    claimed: { kind: "through", counter: Number.MAX_SAFE_INTEGER },
    minted: { kind: "through", counter: Number.MAX_SAFE_INTEGER },
    amendable: { kind: "through", counter: Number.MAX_SAFE_INTEGER },
  } as const satisfies Record<Skipped, Skip>;

  constructor(private readonly db: MutationCtx["db"]) {}

  static covers(this: void, mark: Skip, counter: number): boolean {
    return mark.kind === "through" && mark.counter >= counter;
  }

  /** {@link MarkedLaw} */
  async open(writer: string): Promise<Record<Skipped, Skip>> {
    const last = await this.db
      .query("claims")
      .withIndex("by_claimed", (q) => q.eq("claimed", writer))
      .order("desc")
      .first();
    return last === null
      ? Skips.NONE
      : { ...Skips.NONE, claimed: { kind: "through", counter: last.at } };
  }

  /** {@link MarkedLaw} */
  async raise(row: Doc<"admissions">, name: Skipped, counter: number): Promise<void> {
    if (Skips.covers(row[name], counter)) return;
    const mark: Skip = { kind: "through", counter };
    await this.db.patch(
      "admissions",
      row._id,
      name === "claimed"
        ? { claimed: mark }
        : name === "minted"
          ? { minted: mark }
          : { amendable: mark },
    );
  }
}
