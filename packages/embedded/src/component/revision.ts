import type { PaginationOptions } from "convex/server";

import { EmbeddedError, hostedError, hostedFailure, inadmissible } from "../lib/error";
import type { Doc, MutationCtx, QueryCtx } from "./server";
import { Answer } from "../lib/answer";
import { Cursor } from "../lib/cursor";
import { LIMITS } from "../lib/limits";
import { Minted } from "../lib/minted";
import { Reader } from "../lib/reader";
import { DocumentSize } from "../lib/size";
import { Writer } from "../lib/writer";
import { Scan } from "../client/scan";
import { read as readTime } from "./time";
import type { Stored } from "../../../../docs/spec/mutations/revisions.yaml";

type Revision = Doc<"revisions">;
type Origin = Revision["origin"];
type Where = { table: string; rowId: string; lineage?: string };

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
  constructor(private readonly ctx: Ctx) {}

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
   * `crates/kernel/src/handlers/revision.rs`). A revision already held under it is that revision: one state is held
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
    const encoded = args.value === undefined ? undefined : Revisions.encoding(args.value);
    const revision = {
      revId,
      mutationId: args.replay?.mutationId ?? crypto.randomUUID(),
      table: args.table,
      rowId: args.rowId,
      origin: args.origin,
      status: "retained" as const,
      ...(encoded === undefined ? {} : { value: encoded.bytes }),
      deleted: args.deleted,
      createdAt: args.replay?.createdAt ?? readTime(),
    };
    Revisions.#fits(revision, encoded?.hosted ?? 0);
    await this.ctx.db.insert("revisions", revision);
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
    return null;
  }

  /** {@link Stored} */
  static #fits(revision: Record<string, unknown>, hosted: number): void {
    const rowId = "x".repeat(String(revision.table).length + Minted.SUFFIX);
    const measured = { ...revision, rowId, parentRevId: revision.revId };
    const crossed = DocumentSize.refusal(DocumentSize.measure(measured, LIMITS.longestId) + hosted);
    if (crossed !== undefined) throw inadmissible("limitExceeded", crossed);
  }

  async #read(table: string, rowId: string, revId: string): Promise<Revision | null> {
    return await this.ctx.db
      .query("revisions")
      .withIndex("by_table_and_rowid_and_revid", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("revId", revId),
      )
      .unique();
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
      value: row.value === undefined ? undefined : Revisions.decoded(row.value),
      code: row.code,
      data: row.data,
    };
  }

  /** {@link Stored} */
  static encoded(this: void, value: unknown): ArrayBuffer {
    return Revisions.encoding(value).bytes;
  }

  /** {@link Stored}: `value` in the store's codec, and what its minted ids add hosted. */
  static encoding(this: void, value: unknown): { bytes: ArrayBuffer; hosted: number } {
    const out = new Writer(16);
    out.value(value);
    return { bytes: out.finish().slice().buffer, hosted: out.hosted };
  }

  static decoded(this: void, bytes: ArrayBuffer) {
    const reader = new Reader(new Uint8Array(bytes));
    const value = reader.value();
    reader.finish();
    return value;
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
