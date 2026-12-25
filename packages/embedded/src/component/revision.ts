import type {
  IndexNames,
  IndexRange,
  IndexRangeBuilder,
  NamedIndex,
  NamedTableInfo,
  PaginationOptions,
} from "convex/server";

import { EmbeddedError, hostedError, hostedFailure, inadmissible } from "../lib/error";
import type { DataModel, Doc, MutationCtx, QueryCtx } from "./server";
import { Answer } from "../lib/answer";
import { Cursor } from "../lib/cursor";
import { LIMITS } from "../lib/limits";
import { Minted } from "../lib/minted";
import { Reader } from "../lib/reader";
import { DocumentSize } from "../lib/size";
import { Writer } from "../lib/writer";
import { Scan } from "../client/scan";
import { read as readTime } from "./time";
import type {
  Called,
  Content,
  Helpers,
  Refused,
  Kept,
  Newest,
  Replicas,
  Restore,
  Scope,
  Stored,
} from "../../../../docs/spec/mutations/revisions.yaml";
import type { Scoped } from "../../../../docs/spec/queries/pagination.yaml";

type Revision = Doc<"revisions">;
type Listed = NamedTableInfo<DataModel, "revisions">;
type RowRevision = Extract<Revision, { subject: "row" }>;
type CallRevision = Extract<Revision, { subject: "call" }>;
type Notice = Extract<Revision, { subject: "notice" }>;
type Refusal = Extract<Revision, { origin: "rejected" }>;
type Origin = Exclude<Revision["origin"], "rejected" | "replaced" | "unseen">;
type Where = { table: string; rowId: string; lineage?: string; hosted?: string };
/** docs/spec/mutations/revisions.yaml, Kept */
type Of = { subject: "row"; table: string; rowId: string };
type Position = { createdAt: number; revId: string };

/** {@link Replicas} */
export const REPLICA_TABLE = "__e_revisions";

/** {@link Restore}, {@link Helpers} */
export class Revisions<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  async get(table: string, rowId: string, revId: string, disclose = false) {
    const row = await this.#read(table, rowId, revId);
    return row ? Revisions.#value(row, disclose) : null;
  }

  /** {@link Replicas}, {@link Scoped} */
  async list(
    { table, rowId, lineage, hosted = lineage }: Where,
    paginationOpts: PaginationOptions,
    disclose = false,
  ) {
    if (lineage === undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A row's revisions are listed only inside a replicated function.",
      );
    const scoped = [JSON.stringify([table, hosted]), JSON.stringify([table, lineage])] as const;
    const page = await this.#page(scoped, paginationOpts, (position) =>
      this.#descending(
        "by_table_and_rowid_and_createdat_and_revid",
        position === undefined
          ? [(q) => q.eq("table", table).eq("rowId", rowId)]
          : [
              (q) =>
                q
                  .eq("table", table)
                  .eq("rowId", rowId)
                  .eq("createdAt", position.createdAt)
                  .lt("revId", position.revId),
              (q) => q.eq("table", table).eq("rowId", rowId).lt("createdAt", position.createdAt),
            ],
      ),
    );
    return { ...page, page: page.page.flatMap((row) => Revisions.#rowed(row, disclose)) };
  }

  /** {@link Refused} */
  async refused(paginationOpts: PaginationOptions) {
    const page = await this.#page([JSON.stringify("unseen")], paginationOpts, (position) =>
      this.#descending(
        "by_origin_and_createdat_and_revid",
        position === undefined
          ? [(q) => q.eq("origin", "unseen")]
          : [
              (q) =>
                q
                  .eq("origin", "unseen")
                  .eq("createdAt", position.createdAt)
                  .lt("revId", position.revId),
              (q) => q.eq("origin", "unseen").lt("createdAt", position.createdAt),
            ],
      ),
    );
    const notices = [];
    for (const notice of page.page) {
      const shown = notice.subject === "notice" ? await this.#card(notice) : null;
      if (shown !== null) notices.push(shown);
    }
    return { ...page, page: notices };
  }

  /** {@link Refused} */
  async placed(
    place: string,
    paginationOpts: PaginationOptions,
    lineage = place,
    hosted = lineage,
  ) {
    const scoped = [
      JSON.stringify(["rejected", hosted]),
      JSON.stringify(["rejected", lineage]),
    ] as const;
    const page = await this.#page(scoped, paginationOpts, (position) =>
      this.#descending(
        "by_origin_and_place_and_createdat_and_revid",
        position === undefined
          ? [(q) => q.eq("origin", "rejected").eq("place", place)]
          : [
              (q) =>
                q
                  .eq("origin", "rejected")
                  .eq("place", place)
                  .eq("createdAt", position.createdAt)
                  .lt("revId", position.revId),
              (q) =>
                q.eq("origin", "rejected").eq("place", place).lt("createdAt", position.createdAt),
            ],
      ),
    );
    return {
      ...page,
      page: page.page.flatMap((row) => (row.origin === "rejected" ? [Revisions.#shown(row)] : [])),
    };
  }

  /** {@link Refused} */
  async notice(place: string) {
    const notice = await this.#notice(place);
    return notice === null ? null : await this.#card(notice);
  }

  /** {@link Refused} */
  async dismiss(this: Revisions<MutationCtx>, revId: string): Promise<null> {
    const refusal = await this.#refusal(revId);
    if (refusal === null) return null;
    const notice = await this.#notice(refusal.place);
    if (notice?.refused !== revId) return null;
    await this.ctx.db.patch("revisions", refusal._id, { dismissed: true });
    await this.#carded(refusal.place);
    return null;
  }

  /** {@link Newest} */
  async newest(table: string, rowIds: readonly string[], disclose = false) {
    const newest = [];
    for (const rowId of rowIds) {
      const row = await this.ctx.db
        .query("revisions")
        .withIndex("by_table_and_rowid_and_createdat_and_revid", (q) =>
          q.eq("table", table).eq("rowId", rowId),
        )
        .order("desc")
        .first();
      newest.push(row?.subject === "row" ? Revisions.#value(row, disclose) : null);
    }
    return newest;
  }

  /** {@link Scope} */
  async scoped(table: string, scope: string, disclose = false) {
    const row = await this.ctx.db
      .query("revisions")
      .withIndex("by_table_and_scope_and_createdat_and_revid", (q) =>
        q.eq("table", table).eq("scope", scope),
      )
      .order("desc")
      .first();
    return row?.subject === "row" ? Revisions.#value(row, disclose) : null;
  }

  /** {@link Content} */
  async create(
    this: Revisions<MutationCtx>,
    args: {
      table: string;
      rowId: string;
      value?: unknown;
      deleted: boolean;
      scope?: string;
      origin: Origin;
      revId?: string;
      replay?: { mutationId: string; createdAt: number };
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
      // docs/spec/mutations/revisions.yaml, Mutation
      mutationId: args.replay?.mutationId ?? crypto.randomUUID(),
      subject: "row" as const,
      table: args.table,
      rowId: args.rowId,
      origin: args.origin,
      status: "retained" as const,
      ...(encoded === undefined ? {} : { value: encoded.bytes }),
      deleted: args.deleted,
      createdAt: args.replay?.createdAt ?? readTime(),
      ...(args.scope === undefined ? {} : { scope: args.scope }),
    };
    Revisions.#fits(revision, encoded?.hosted ?? 0);
    await this.ctx.db.insert("revisions", revision);
    const row = await this.#read(args.table, args.rowId, revId);
    if (!row) throw hostedError("EMBEDDED_INVARIANT", "Created revision was not readable.");
    return Revisions.#value(row);
  }

  /** {@link Restore} */
  async restore(this: Revisions<MutationCtx>, table: string, rowId: string, revId: string) {
    const target = await this.#read(table, rowId, revId);
    if (!target) throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision not found.");
    if (target.status === "active" || target.origin === "rejected" || target.origin === "replaced")
      return Revisions.#value(target);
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
    // docs/spec/mutations/revisions.yaml, Parent
    const parentRevId = prior && Revisions.#older(prior, target) ? prior.revId : target.parentRevId;
    await this.ctx.db.patch("revisions", target._id, { status: "active", parentRevId });
    return Revisions.#value({ ...target, status: "active", parentRevId });
  }

  /** {@link Kept} */
  async remove(this: Revisions<MutationCtx>, revId: string, of: Of): Promise<null> {
    const row = await this.ctx.db
      .query("revisions")
      .withIndex("by_revid", (q) => q.eq("revId", revId))
      .first();
    if (row?.subject !== "row" || row.table !== of.table || row.rowId !== of.rowId) return null;
    if (row.status === "active")
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "The active revision cannot be removed.");
    await this.ctx.db.delete("revisions", row._id);
    if (row.origin === "rejected") await this.#carded(row.place);
    return null;
  }

  /** {@link Refused} */
  async #carded(this: Revisions<MutationCtx>, place: string): Promise<void> {
    const notice = await this.#notice(place);
    const first = await this.ctx.db
      .query("revisions")
      .withIndex("by_origin_and_place_and_createdat_and_revid", (q) =>
        q.eq("origin", "rejected").eq("place", place),
      )
      .order("desc")
      .first();
    if (first?.origin !== "rejected" || first.dismissed !== undefined) {
      if (notice !== null) await this.ctx.db.delete("revisions", notice._id);
      return;
    }
    const named = { refused: first.revId, createdAt: first.createdAt };
    if (notice === null)
      await this.ctx.db.insert("revisions", {
        revId: `notice:${place}`,
        origin: "unseen",
        subject: "notice",
        place,
        ...named,
      });
    else if (notice.refused !== first.revId)
      await this.ctx.db.patch("revisions", notice._id, named);
  }

  /** {@link Refused} */
  async #card({ place, refused }: Notice) {
    const refusal = await this.#refusal(refused);
    return refusal === null ? null : { place, refusal: Revisions.#shown(refusal) };
  }

  async #notice(place: string): Promise<Notice | null> {
    const row = await this.ctx.db
      .query("revisions")
      .withIndex("by_revid", (q) => q.eq("revId", `notice:${place}`))
      .first();
    return row?.subject === "notice" ? row : null;
  }

  async #refusal(revId: string): Promise<Refusal | null> {
    const row = await this.ctx.db
      .query("revisions")
      .withIndex("by_revid", (q) => q.eq("revId", revId))
      .first();
    return row?.origin === "rejected" ? row : null;
  }

  /** {@link Stored} */
  static #fits(revision: Record<string, unknown>, hosted: number): void {
    const rowId = "x".repeat(String(revision.table).length + Minted.SUFFIX);
    const measured = { ...revision, rowId, parentRevId: revision.revId };
    const crossed = DocumentSize.refusal(DocumentSize.measure(measured, LIMITS.longestId) + hosted);
    if (crossed !== undefined) throw inadmissible("limitExceeded", crossed);
  }

  async #read(table: string, rowId: string, revId: string): Promise<RowRevision | null> {
    const row = await this.ctx.db
      .query("revisions")
      .withIndex("by_table_and_rowid_and_revid", (q) =>
        q.eq("table", table).eq("rowId", rowId).eq("revId", revId),
      )
      .unique();
    return row?.subject === "row" ? row : null;
  }

  static #rowed(row: Revision, disclose: boolean) {
    return row.subject === "row" ? [Revisions.#value(row, disclose)] : [];
  }

  static #shown(row: Refusal) {
    return row.subject === "row" ? Revisions.#value(row) : Revisions.#called(row);
  }

  /** {@link Called} */
  static #called(row: CallRevision) {
    return {
      subject: row.subject,
      revId: row.revId,
      mutationId: row.mutationId,
      path: row.path,
      origin: row.origin,
      status: row.status,
      parentRevId: row.parentRevId,
      createdAt: row.createdAt,
      code: row.code,
      data: Revisions.#unread(row.data),
    } satisfies Omit<CallRevision, "_id" | "_creationTime" | "place" | "dismissed">;
  }

  /** {@link Called} */
  static #unread(data: unknown) {
    return typeof data === "object" && data !== null && Reflect.get(data, "unread") === true
      ? { args: null, failure: Reflect.get(data, "failure") }
      : data;
  }

  static #value(row: RowRevision, disclose = false) {
    const { _id, _creationTime, ...fields } = row;
    return {
      ...(disclose ? { row: { id: _id, fields } } : {}),
      subject: row.subject,
      revId: row.revId,
      mutationId: row.mutationId,
      table: row.table,
      rowId: row.rowId,
      origin: row.origin,
      status: row.status,
      parentRevId: row.parentRevId,
      createdAt: row.createdAt,
      deleted: row.deleted,
      scope: row.scope,
      value: row.value === undefined ? undefined : Revisions.decoded(row.value),
      call: row.origin === "rejected" ? row.call : undefined,
      code: row.code,
      data: row.data,
    };
  }

  /** {@link Stored} */
  static encoded(this: void, value: unknown): ArrayBuffer {
    return Revisions.encoding(value).bytes;
  }

  /** {@link Stored} */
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

  /** {@link Scoped} */
  #descending<Index extends IndexNames<Listed>>(
    index: Index,
    bounds: ((q: IndexRangeBuilder<Revision, NamedIndex<Listed, Index>>) => IndexRange)[],
  ) {
    return bounds.map((bound) =>
      this.ctx.db.query("revisions").withIndex(index, bound).order("desc"),
    );
  }

  async #page(
    [minted, taken]: readonly [string, string?],
    opts: PaginationOptions,
    ranges: (position: Position | undefined) => AsyncIterable<Revision>[],
  ) {
    const scope = (scoped: string) => Cursor.scope("revisions", scoped);
    let answer: Answer;
    try {
      answer = Answer.open(opts, [scope(minted), taken === undefined ? undefined : scope(taken)]);
    } catch (error) {
      if (error instanceof EmbeddedError) throw hostedFailure(error);
      throw error;
    }
    const exhausted = answer.exhausted;
    if (exhausted !== undefined) return exhausted;
    const end = Revisions.#position(answer.end);
    const scan = new Scan<Revision>(opts, answer.pinned);
    const page: Revision[] = [];
    let exhaustedRange = true;
    walk: for (const rows of ranges(Revisions.#position(answer.start))) {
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

  static #position(cursor: Cursor | undefined): Position | undefined {
    const [createdAt, revId] = cursor?.key ?? [];
    if (cursor === undefined || cursor.end) return undefined;
    if (typeof createdAt !== "number" || typeof revId !== "string")
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Failed to parse cursor");
    return { createdAt, revId };
  }
}
