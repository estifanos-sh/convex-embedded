import { v, type Infer, type Value } from "convex/values";

import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import type { Id, MutationCtx } from "./server";
import { versionValidator } from "./chunked/version";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";

// docs/spec/runtime/modules.yaml, References
const RUN = Reference.encode<typeof internal.steps.pass>("steps:pass");

/** {@link Hold} */
export const workValidator = () => v.union(collectionValidator(), freedValidator());

const collectionValidator = () =>
  v.object({
    pass: v.literal("collect"),
    rows: v.array(v.object({ table: v.string(), rowId: v.string(), fields: v.array(v.string()) })),
    resume: v.optional(
      v.object({
        row: v.number(),
        field: v.number(),
        range: v.number(),
        after: v.optional(v.any()),
      }),
    ),
    gone: v.optional(v.number()),
  });

/** docs/spec/fields/kinds.yaml, Composed */
const freedValidator = () =>
  v.object({
    pass: v.literal("free"),
    field: v.string(),
    head: v.id("chunkHeads"),
    seeded: v.optional(versionValidator()),
    items: v.array(v.array(v.string())),
    done: v.number(),
  });

export type Work = Infer<ReturnType<typeof workValidator>>;
export type Collection = Extract<Work, { pass: "collect" }>;
export type Freed = Extract<Work, { pass: "free" }>;

/** {@link Hold} */
export class Pass {
  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Hold} */
  static pages<T extends Value>(this: void, items: readonly T[]): T[][] {
    const room = LIMITS.documentBytes - LIMITS.componentRowBytes;
    const pages: T[][] = [];
    let bytes = 0;
    for (const item of items) {
      const size = DocumentSize.value(item);
      const page = pages.at(-1);
      if (page === undefined || bytes + size > room || page.length >= LIMITS.arrayItems) {
        pages.push([item]);
        bytes = size;
      } else {
        page.push(item);
        bytes += size;
      }
    }
    return pages;
  }

  async start(work: Work): Promise<void> {
    const marker = await this.ctx.db.insert("passes", { work });
    await this.ctx.scheduler.runAfter(0, RUN, { marker });
  }

  async run(marker: Id<"passes">, step: (work: Work) => Promise<Work | null>): Promise<void> {
    const held = await this.ctx.db.get("passes", marker);
    if (held === null) return;
    const left = await step(held.work);
    if (left === null) {
      await this.ctx.db.delete("passes", marker);
      return;
    }
    await this.ctx.db.patch("passes", marker, { work: left });
    await this.ctx.scheduler.runAfter(0, RUN, { marker });
  }
}
