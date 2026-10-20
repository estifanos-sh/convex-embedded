import type { PaginationOptions } from "convex/server";

import type { internal } from "./_generated/api";
import { EmbeddedError, hostedError, hostedFailure } from "../lib/error";
import { Reference } from "../lib/reference";
import type { Doc, MutationCtx, QueryCtx } from "./server";
import { Answer } from "../lib/answer";
import { Cursor } from "../lib/cursor";
import { Scan } from "../runtime/scan";
import { read as readTime } from "./time";

type Revision = Doc<"revisions">;
type Origin = Revision["origin"];
type Where = { table: string; rowId: string; lineage?: string };

/**
 * Who holds the revisions table: the deployment's component, whose pages of a row's revisions are
 * dirtied when one changes, or a replica's store, whose runtime keeps its own pages.
 */
export type Holder = "component" | "replica";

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
    const page = await this.#page(where, paginationOpts);
    return { ...page, page: page.page.map((row) => Revisions.#value(row, disclose)) };
  }

  /**
   * Retain a revision of the row's value under `revId`, the content address its caller derived
   * from the row and value as every replica names them (`server/revision.ts`,
   * `crates/device/src/handlers/revision.rs`). A revision already held under it is that revision: one state is held
   * once.
   */
  async create(
    this: Revisions<MutationCtx>,
    args: {
      table: string;
      rowId: string;
      value?: unknown;
      deleted: boolean;
      origin: Origin;
      revId?: string;
      replay?: { mutationId: string; ordinal: number; createdAt: number };
    },
  ) {
    const { revId } = args;
    if (revId === undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A revision is created only inside a replicated function.",
      );
    const existing = await this.#read(args.table, args.rowId, revId);
    if (existing) return Revisions.#value(existing);
    await this.ctx.db.insert("revisions", {
      revId,
      mutationId: args.replay?.mutationId ?? crypto.randomUUID(),
      table: args.table,
      rowId: args.rowId,
      origin: args.origin,
      status: "retained",
      ...(args.value === undefined ? {} : { value: args.value }),
      deleted: args.deleted,
      createdAt: args.replay?.createdAt ?? readTime(),
    });
    await this.#changed(args.table, args.rowId);
    const row = await this.#read(args.table, args.rowId, revId);
    if (!row) throw hostedError("EMBEDDED_INVARIANT", "Created revision was not readable.");
    return Revisions.#value(row);
  }

  /**
   * Make a retained revision the row's active one; the caller writes its value over the row. A
   * refused write's revision is its device's alone, which no other replica holds, so restoring it
   * changes no revision's status: every replica keeps the one the deployment keeps active.
   */
  async restore(this: Revisions<MutationCtx>, table: string, rowId: string, revId: string) {
    const target = await this.#read(table, rowId, revId);
    if (!target) throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision not found.");
    if (target.status === "active" || target.origin === "rejected") return Revisions.#value(target);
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
    // An edge only ever points to an older revision, so the lineage never closes a cycle and no
    // restore walks it to prove so.
    const parentRevId = prior && Revisions.#older(prior, target) ? prior.revId : target.parentRevId;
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
    return await this.ctx.db
      .query("revisions")
      .withIndex("by_table_and_rowid_and_revid", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("revId", revId),
      )
      .unique();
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
      mutationId: row.mutationId,
      table: row.table,
      rowId: row.rowId,
      origin: row.origin,
      status: row.status,
      parentRevId: row.parentRevId,
      createdAt: row.createdAt,
      deleted: row.deleted,
      value: row.value,
      code: row.code,
      data: row.data,
    };
  }

  static #older(a: Revision, b: Pick<Revision, "createdAt" | "revId">): boolean {
    return a.createdAt < b.createdAt || (a.createdAt === b.createdAt && a.revId < b.revId);
  }

  /**
   * One page of a row's revisions, newest first, walked on the creation index alone so the
   * component and a replica's store read it alike, as Convex's `paginate` reads a range: held to
   * `maximumRowsRead` and `maximumBytesRead` and answering `splitCursor` and `pageStatus` by the
   * runtime's `Scan`, and, with `endCursor`, running to that position whatever `numItems` asks. A
   * cursor is scoped to the row's table and lineage id, the same on the device and the deployment,
   * so a device's cursor resumes the deployment's run of the same page, and names the last row a
   * page read by its creation time and `revId`, which every replica holding the revision shares:
   * the page resumes past it by index, the rest of its creation time, then every earlier one.
   */
  async #page({ table, rowId, lineage }: Where, opts: PaginationOptions) {
    if (lineage === undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A row's revisions are listed only inside a replicated function.",
      );
    const scope = Cursor.scope("revisions", JSON.stringify([table, lineage]));
    let answer: Answer;
    try {
      answer = Answer.open(opts, scope);
    } catch (error) {
      if (error instanceof EmbeddedError) throw hostedFailure(error);
      throw error;
    }
    const exhausted = answer.exhausted;
    if (exhausted !== undefined) return exhausted;
    const position = Revisions.#position(answer.start);
    const end = Revisions.#position(answer.end);
    const index = "by_table_and_rowid_and_createdat_and_revid";
    const ranges =
      position === undefined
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
                  .eq("createdAt", position.createdAt)
                  .lt("revId", position.revId),
              )
              .order("desc"),
            this.ctx.db
              .query("revisions")
              .withIndex(index, (q) =>
                q.eq("table", table).eq("rowId", rowId).lt("createdAt", position.createdAt),
              )
              .order("desc"),
          ];
    const scan = new Scan<Revision>(opts, answer.pinned);
    const page: Revision[] = [];
    let exhaustedRange = true;
    walk: for (const rows of ranges) {
      for await (const row of rows) {
        if ((end !== undefined && Revisions.#older(row, end)) || scan.spent) {
          exhaustedRange = false;
          break walk;
        }
        scan.read(row);
        page.push(row);
        if (!answer.pinned && page.length >= opts.numItems) {
          exhaustedRange = false;
          break walk;
        }
      }
    }
    if (exhaustedRange) scan.drained();
    // A page a limit cut ends after the last row it read.
    if (scan.cut) exhaustedRange = false;
    const middle = scan.middle;
    return answer.page({
      page,
      exhausted: exhaustedRange,
      last: Revisions.#entries(page.at(-1)),
      middle: Revisions.#entries(middle),
      status: scan.status(page.length),
    });
  }

  static #entries(row: Revision | undefined) {
    return row === undefined
      ? undefined
      : [
          { field: "createdAt", value: row.createdAt },
          { field: "revId", value: row.revId },
        ];
  }

  /** The revision a cursor stands at, `undefined` at the end of the range or for none. */
  static #position(cursor: Cursor | undefined): { createdAt: number; revId: string } | undefined {
    const [createdAt, revId] = cursor?.key ?? [];
    if (cursor === undefined || cursor.end) return undefined;
    if (typeof createdAt !== "number" || typeof revId !== "string")
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `invalid pagination cursor: ${cursor.encode()}`,
      );
    return { createdAt, revId };
  }
}
