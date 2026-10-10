import { hostedError } from "../lib/error";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";

/** A registration in progress: its generation, the read set it files, and how far it got. */
export interface Building {
  readonly generation: number;
  /** The digest of the read set's sorted holder digests. */
  readonly set: string;
  /** The last holder digest filed, in digest order; every one up to it is filed. */
  readonly through: string;
}

/**
 * Each page's dirty flag, a small row of its own beside the page, so a write that reaches a page
 * marks it without reading the page's members, and the inbox reads only flags. It also carries
 * the page's published generation, whose holders are its read set, and the registration in
 * progress (`building`) toward the next: a run files its holders under the building generation,
 * a retry of the same read set resumes past `through`, and the building generation is published
 * only once every holder is filed, after which `rows.prune` deletes the earlier ones.
 */
export class Flags<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  async read(pageId: Id<"pages">): Promise<Doc<"flags"> | null> {
    return await this.ctx.db
      .query("flags")
      .withIndex("by_pageid", (q) => q.eq("pageId", pageId))
      .first();
  }

  /**
   * The page's flag set to `dirty`, created with the page's scope and no published generation
   * (`-1`) when it has none.
   */
  async open(
    this: Flags<MutationCtx>,
    page: Pick<Doc<"pages">, "_id" | "identity" | "replicaId" | "epoch">,
    dirty: boolean,
    grant?: string,
  ): Promise<Doc<"flags">> {
    const flag = await this.read(page._id);
    if (flag !== null) {
      if (flag.dirty !== dirty || (grant !== undefined && flag.grant !== grant))
        await this.ctx.db.patch("flags", flag._id, {
          dirty,
          ...(grant === undefined ? {} : { grant }),
        });
      return { ...flag, dirty };
    }
    const { identity, replicaId, epoch } = page;
    const document = {
      pageId: page._id,
      ...(identity === undefined ? {} : { identity }),
      replicaId,
      epoch,
      dirty,
      generation: -1,
      ...(grant === undefined ? {} : { grant }),
    };
    const id = await this.ctx.db.insert("flags", document);
    const created = await this.ctx.db.get("flags", id);
    if (created === null)
      throw hostedError("EMBEDDED_INVARIANT", "A page flag vanished in the write that made it.");
    return created;
  }

  /** The page a granted registration's piece wrote, when one did. */
  async granted(grant: string): Promise<Doc<"flags"> | null> {
    return await this.ctx.db
      .query("flags")
      .withIndex("by_grant", (q) => q.eq("grant", grant))
      .first();
  }

  /** Publishes `generation` as the page's read set, ending its registration. */
  async publish(this: Flags<MutationCtx>, flag: Doc<"flags">, generation: number): Promise<void> {
    await this.ctx.db.patch("flags", flag._id, { generation, building: undefined });
  }

  /** Records how far a registration got, leaving the page dirty so its device runs it again. */
  async progress(this: Flags<MutationCtx>, flag: Doc<"flags">, building: Building): Promise<void> {
    await this.ctx.db.patch("flags", flag._id, { building, dirty: true });
  }

  /** Marks a page dirty for a holder of `generation`; a stale holder or a page gone marks none. */
  async mark(this: Flags<MutationCtx>, pageId: Id<"pages">, generation: number): Promise<void> {
    const flag = await this.read(pageId);
    if (flag === null || flag.dirty || generation < flag.generation) return;
    await this.ctx.db.patch("flags", flag._id, { dirty: true });
  }

  async delete(this: Flags<MutationCtx>, pageId: Id<"pages">): Promise<void> {
    const flag = await this.read(pageId);
    if (flag === null) return;
    await this.ctx.db.delete("flags", flag._id);
  }
}
