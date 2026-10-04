import type { PaginationOptions } from "convex/server";

import type { internal } from "./_generated/api";
import { errorMessage, hostedError } from "../lib/error";
import { Reference } from "../lib/reference";
import { hashValue } from "../lib/hash";
import { pagination } from "../merge/wire";
import type { Doc, MutationCtx, QueryCtx } from "./server";
import { MAX_ROWS } from "./bounds";
import { RevisionCursor } from "./cursor";
import { read as readTime } from "./time";

type Revision = Doc<"revisions">;
type Origin = Revision["origin"];
type Where = { table: string; rowId: string };

/**
 * Who holds the revisions table: the deployment's component, whose pages of a row's revisions are
 * dirtied when one changes, or a replica's store, whose runtime keeps its own pages.
 */
export type Holder = "component" | "replica";

const MAX_LINEAGE = 256;

// By name rather than through `internal`, whose value import is `convex/server`'s API proxy:
// a replica runs this module in the browser.
const FAN = Reference.make<typeof internal.rows.fan>("rows:fan");

/**
 * The revisions table as a replica's store names it: a page that reads a row's revisions
 * discloses them as rows of this table, so a replica holds them as it holds the application's.
 */
export const REPLICA_TABLE = "__e_revisions";

/**
 * The retained revisions of the application's rows: each the row's value, its collaborative values
 * among it as a read renders them, or a deletion. A restore hands the value back for the
 * application to write over the row as any write is.
 */
export class Revisions<Ctx extends QueryCtx = QueryCtx> {
  constructor(
    private readonly ctx: Ctx,
    private readonly holder: Holder = "component",
  ) {}

  /**
   * The topic every revision of one row is held under: a page that reads any of them is dirtied
   * by any revision of the row written, restored or removed.
   */
  static subject(table: string, rowId: string): string {
    return JSON.stringify([table, rowId]);
  }

  async get(table: string, rowId: string, revId: string, disclose = false) {
    const row = await this.#read(table, rowId, revId);
    return row ? Revisions.#value(row, disclose) : null;
  }

  async list(where: Where, paginationOpts: PaginationOptions, disclose = false) {
    try {
      pagination(paginationOpts);
    } catch (error) {
      // Convex redacts an untyped error thrown on the deployment to "Server Error".
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", errorMessage(error));
    }
    const page = await this.#page(where, paginationOpts);
    return {
      page: page.page.map((row) => Revisions.#value(row, disclose)),
      isDone: page.isDone,
      continueCursor: page.continueCursor,
    };
  }

  /**
   * Retain a revision of the row's value; with `idempotent`, a revision already holding the same
   * value is returned instead.
   */
  async create(
    this: Revisions<MutationCtx>,
    args: {
      table: string;
      rowId: string;
      value?: unknown;
      deleted: boolean;
      origin: Origin;
      replay?: { mutationId: string; ordinal: number; createdAt: number };
      idempotent?: boolean;
      groupId?: string;
    },
  ) {
    const fingerprint = await hashValue({
      deleted: args.deleted,
      value: args.deleted ? null : args.value,
    });
    if (args.idempotent) {
      const existing = await this.ctx.db
        .query("revisions")
        .withIndex("by_table_and_rowid_and_fingerprint", (q) =>
          q.eq("table", args.table).eq("rowId", args.rowId).eq("fingerprint", fingerprint),
        )
        .take(1);
      if (existing[0]) return Revisions.#value(existing[0]);
    }
    // A replayed revision's id is the one its device minted from the mutation and ordinal.
    const revId =
      args.replay === undefined
        ? crypto.randomUUID()
        : (
            await hashValue({ mutationId: args.replay.mutationId, ordinal: args.replay.ordinal })
          ).slice(0, 32);
    await this.ctx.db.insert("revisions", {
      revId,
      groupId: args.groupId ?? args.replay?.mutationId ?? crypto.randomUUID(),
      table: args.table,
      rowId: args.rowId,
      origin: args.origin,
      status: "retained",
      ...(args.value === undefined ? {} : { value: args.value }),
      deleted: args.deleted,
      fingerprint,
      createdAt: args.replay?.createdAt ?? readTime(),
    });
    await this.#changed(args.table, args.rowId);
    const row = await this.#read(args.table, args.rowId, revId);
    if (!row) throw hostedError("EMBEDDED_INVARIANT", "Created revision was not readable.");
    return Revisions.#value(row);
  }

  /** Make a retained revision the row's active one; the caller writes its value over the row. */
  async restore(this: Revisions<MutationCtx>, table: string, rowId: string, revId: string) {
    const target = await this.#read(table, rowId, revId);
    if (!target) throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision not found.");
    if (target.status === "active") return Revisions.#value(target);
    const active = await this.ctx.db
      .query("revisions")
      .withIndex("by_table_and_rowid_and_status", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("status", "active"),
      )
      .take(2);
    if (active.length > 1 && active.some((row) => row._id !== target._id))
      throw hostedError("EMBEDDED_INVARIANT", "Revision active state is inconsistent.");
    let prior: Revision | undefined;
    for (const row of active)
      if (row._id !== target._id) {
        await this.ctx.db.patch("revisions", row._id, { status: "retained" });
        prior = row;
      }
    const parentRevId =
      prior && (await this.#lineage(prior.parentRevId, target.revId)) === "unreached"
        ? prior.revId
        : target.parentRevId;
    await this.ctx.db.patch("revisions", target._id, { status: "active", parentRevId });
    await this.#changed(table, rowId);
    return Revisions.#value({ ...target, status: "active", parentRevId });
  }

  /** Delete a retained revision; the active one stays. */
  async remove(
    this: Revisions<MutationCtx>,
    table: string,
    rowId: string,
    revId: string,
  ): Promise<null> {
    const row = await this.#read(table, rowId, revId);
    if (row === null) return null;
    if (row.status === "active")
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "The active revision cannot be removed.");
    await this.ctx.db.delete("revisions", row._id);
    await this.#changed(table, rowId);
    return null;
  }

  async #read(table: string, rowId: string, revId: string): Promise<Revision | null> {
    const row = await this.ctx.db
      .query("revisions")
      .withIndex("by_revid", (q) => q.eq("revId", revId))
      .unique();
    return row?.table === table && row.rowId === rowId ? row : null;
  }

  /** Dirties the pages holding the row's revisions; a replica's own pages are its runtime's. */
  async #changed(this: Revisions<MutationCtx>, table: string, rowId: string): Promise<void> {
    if (this.holder !== "component") return;
    await this.ctx.scheduler.runAfter(0, FAN, {
      rows: [{ table: REPLICA_TABLE, id: Revisions.subject(table, rowId), keys: [] }],
    });
  }

  /** The revision as `rev` answers it; `disclose` adds the row a replica stores it as. */
  static #value(row: Revision, disclose = false) {
    const { _id, _creationTime, ...fields } = row;
    return {
      ...(disclose ? { row: { id: _id, fields } } : {}),
      revId: row.revId,
      groupId: row.groupId,
      table: row.table,
      rowId: row.rowId,
      origin: row.origin,
      status: row.status,
      parentRevId: row.parentRevId,
      createdAt: row.createdAt,
      deleted: row.deleted,
      value: row.value,
    };
  }

  async #lineage(
    parentRevId: string | undefined,
    targetRevId: string,
  ): Promise<"reaches" | "unreached" | "unknown"> {
    const seen = new Set<string>();
    let cursor = parentRevId;
    while (cursor !== undefined && !seen.has(cursor)) {
      const revId = cursor;
      if (revId === targetRevId) return "reaches";
      if (seen.size >= MAX_LINEAGE) return "unknown";
      seen.add(revId);
      const row = await this.ctx.db
        .query("revisions")
        .withIndex("by_revid", (q) => q.eq("revId", revId))
        .unique();
      cursor = row?.parentRevId;
    }
    return "unreached";
  }

  /**
   * One page of a row's revisions, newest first, walked on the creation index alone so the
   * component and a replica's store read it alike. A cursor names the last row a page returned,
   * and the page resumes past it by index: the rest of its creation time, then every earlier one.
   * With `endCursor`, the page runs to that row whatever `numItems` asks, as Convex's reactive
   * pagination expects.
   */
  async #page({ table, rowId }: Where, opts: PaginationOptions) {
    const after = RevisionCursor.decode(opts.cursor);
    const end = RevisionCursor.decode(opts.endCursor ?? null);
    const limit = end === undefined ? opts.numItems : MAX_ROWS;
    const index = "by_table_and_rowid_and_createdat_and_revid";
    const ranges =
      after === undefined
        ? [
            this.ctx.db
              .query("revisions")
              .withIndex(index, (q) => q.eq("table", table).eq("rowId", rowId))
              .order("desc"),
          ]
        : [
            this.ctx.db
              .query("revisions")
              .withIndex(index, (q) =>
                q
                  .eq("table", table)
                  .eq("rowId", rowId)
                  .eq("createdAt", after.createdAt)
                  .lt("revId", after.revId),
              )
              .order("desc"),
            this.ctx.db
              .query("revisions")
              .withIndex(index, (q) =>
                q.eq("table", table).eq("rowId", rowId).lt("createdAt", after.createdAt),
              )
              .order("desc"),
          ];
    const page: Revision[] = [];
    let isDone = true;
    walk: for (const rows of ranges) {
      for await (const row of rows) {
        if (end !== undefined && end.before(row)) break walk;
        if (page.length >= limit) {
          isDone = false;
          break walk;
        }
        page.push(row);
      }
    }
    const last = page.at(-1);
    const continueCursor =
      end === undefined
        ? last === undefined
          ? (opts.cursor ?? "")
          : RevisionCursor.of(last).encode()
        : (opts.endCursor ?? "");
    return { page, isDone: end === undefined ? isDone : false, continueCursor };
  }
}
