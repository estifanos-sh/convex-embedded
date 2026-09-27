import { ConvexError, v, type Infer } from "convex/values";
import {
  mutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
} from "convex/server";

import { ReplicaId } from "../component/ledger";
import type { PageInput } from "../component/pages";
import { currentRuntime } from "../contract/wire";
import { hashDocument } from "../lib/hash";
import { record } from "../lib/record";
import { memberKey } from "./capture";
import type { Embedded } from "./define";
import {
  assertReplicated,
  completeQueryRows,
  invokeQueryCapture,
  liveResultValidator,
  type QueryRow,
} from "./query";
import type { Read } from "./reads";
import { identityAttribute, runtimeRequestValidator } from "./replay";

/** Rows per page: a page, opened or re-run, past twice this splits into pieces of this. */
export const PAGE_ROWS = 64;
/** Pages one re-run mutation takes. */
export const PAGE_BATCH = 6;
/** Pages one split writes before it leaves the rest as one dirty page for the next batch. */
export const MAX_PIECES = 8;
/** What one run of a page's handler may read, so `PAGE_BATCH` runs fit one mutation. */
export const PAGE_LIMITS = {
  bytesRead: 2 * 1_024 * 1_024,
  databaseQueries: 512,
  documentsRead: 2_048,
};

const scope = { replicaId: v.string(), epoch: v.number(), runtime: runtimeRequestValidator };

const pageRequestValidator = v.union(
  v.object({
    kind: v.literal("open"),
    ...scope,
    functionName: v.string(),
    args: v.any(),
    /** The page this one continues, when its pagination cursor is not the first. */
    after: v.optional(v.string()),
  }),
  v.object({ kind: v.literal("rerun"), ...scope, pageIds: v.array(v.string()) }),
  v.object({ kind: v.literal("close"), ...scope, pageId: v.string() }),
  /** Releases every page of the replica named, as a cleared store's leftover. */
  v.object({ kind: v.literal("remove"), ...scope }),
);

/** A replica whose epoch is not the deployment's holds no page there: it opens them again. */
export const rebaseValidator = v.object({
  code: v.literal("EMBEDDED_REBASE"),
  epoch: v.number(),
});

const rowValidator = v.object({ table: v.string(), rowId: v.string() });

const pageResultValidator = v.union(
  v.object({ pageId: v.string(), pending: v.literal(true) }),
  v.object({
    pageId: v.string(),
    ...liveResultValidator.fields,
    removed: v.array(rowValidator),
    continueCursor: v.union(v.string(), v.null()),
  }),
  v.object({ pageId: v.string(), closed: v.literal(true) }),
  /** The handler threw: the page holds no rows, and what it read before the throw stays held. */
  v.object({ pageId: v.string(), refused: v.string(), removed: v.array(rowValidator) }),
);

type PageRequest = Infer<typeof pageRequestValidator>;
type PageResult = Infer<typeof pageResultValidator>;
type Answered = { pages: PageResult[] } | Infer<typeof rebaseValidator>;
type Ctx = GenericMutationCtx<GenericDataModel>;
type Scope = { identity?: string; replicaId: string; epoch: number };
type Order = "asc" | "desc";
type Member = { table: string; id: string; hash: string };

/** Where a run of a page's query starts, and where it ends when it is pinned. */
interface Span {
  query: string;
  args: Record<string, unknown>;
  cursor: string | null;
  /** The order its paginated read ran in, once some run has seen it. */
  order: Order | undefined;
  /** The boundary a page after the first starts past: its predecessor's `edge`. */
  near: ArrayBuffer | undefined;
  end: { endCursor: string; far: ArrayBuffer; edge: ArrayBuffer | null } | undefined;
}

/** One run of a page's handler, its paginated read resolved against the span it ran over. */
interface Run {
  result: unknown;
  rows: QueryRow[];
  reads: Read[];
  paged: { order: Order; lo: ArrayBuffer; hi: ArrayBuffer; edge: ArrayBuffer | null } | undefined;
  count: number;
  continueCursor: string | null;
  isDone: boolean;
  /** The handler's error, when it threw. */
  refused?: string;
}

/**
 * The hosted endpoint a replica holds pages through: `open` runs a page and registers what it
 * read, `rerun` runs dirty pages again and answers only the rows that changed, splitting a page
 * past twice `PAGE_ROWS`, and `close` releases a page. Registration and result are one mutation,
 * so any later write finds the page's holders.
 */
export class Page {
  readonly mutation: RegisteredMutation<"public", { request: PageRequest }, Promise<Answered>>;

  constructor(private readonly installation: Embedded) {
    this.mutation = mutationGeneric({
      args: { request: pageRequestValidator },
      returns: v.union(v.object({ pages: v.array(pageResultValidator) }), rebaseValidator),
      handler: async (ctx, { request }) => await this.serve(ctx, request),
    });
  }

  private async serve(ctx: Ctx, request: PageRequest): Promise<Answered> {
    if (ReplicaId.decode(request.replicaId) === undefined) {
      throw new ConvexError({
        code: "EMBEDDED_INVALID_REPLICA_ID",
        message: "Replica ID must be a nonzero lowercase 32-hex value.",
      });
    }
    currentRuntime(request.runtime);
    const identity = await identityAttribute(ctx);
    const scope: Scope = {
      ...(identity === null ? {} : { identity }),
      replicaId: request.replicaId,
      epoch: request.epoch,
    };
    const { rows } = this.installation.component;
    if (request.kind === "remove") {
      const { epoch: _any, ...replica } = scope;
      await ctx.runMutation(rows.remove, replica);
      return { pages: [] };
    }
    const epoch = await ctx.runQuery(rows.epoch, {});
    if (epoch !== request.epoch) return { code: "EMBEDDED_REBASE", epoch };
    if (request.kind === "close") {
      await ctx.runMutation(rows.close, { ...scope, pageId: request.pageId });
      return { pages: [{ pageId: request.pageId, closed: true }] };
    }
    if (request.kind === "open") return { pages: await this.open(ctx, scope, request) };
    if (request.pageIds.length > PAGE_BATCH) {
      throw new Error(`An embedded page re-run takes at most ${PAGE_BATCH} pages.`);
    }
    const pages = await ctx.runQuery(rows.read, { ...scope, pageIds: request.pageIds });
    const results: PageResult[] = [];
    for (const [index, page] of pages.entries()) {
      const pageId = request.pageIds[index] ?? "";
      if (page === null) results.push({ pageId, closed: true });
      else results.push(...(await this.rerun(ctx, scope, request.runtime, page)));
    }
    return { pages: results };
  }

  /**
   * Opens a page and registers what it read. A result past twice `PAGE_ROWS` rows opens in the
   * pieces a re-run split would leave: it is read `PAGE_ROWS` at a time, each run a piece, and the
   * runs that together fit twice `PAGE_ROWS` at its end are run again as one last piece pinned
   * where the whole result ends. Every row is read once, and the last piece at most twice.
   */
  private async open(
    ctx: Ctx,
    scope: Scope,
    request: Extract<PageRequest, { kind: "open" }>,
  ): Promise<PageResult[]> {
    assertReplicated(this.installation.manifest, request.functionName, "query");
    const args = record(request.args);
    if (args === undefined) throw new Error("Embedded page arguments must be an object.");
    const pagination = record(args.paginationOpts);
    const numItems = pagination?.numItems;
    const cursor = typeof pagination?.cursor === "string" ? pagination.cursor : null;
    if (
      pagination !== undefined &&
      (typeof numItems !== "number" || !Number.isSafeInteger(numItems) || numItems < 1)
    ) {
      throw new Error("An embedded page reads at least one item.");
    }
    let near: ArrayBuffer | undefined;
    let order: Order | undefined;
    if (cursor !== null) {
      const [before] =
        request.after === undefined
          ? [null]
          : await ctx.runQuery(this.installation.component.rows.read, {
              ...scope,
              pageIds: [request.after],
            });
      const edge = before?.endCursor === cursor ? before.edge : undefined;
      if (edge === undefined || edge === null) {
        throw new Error("An embedded page past the first opens after the page it continues.");
      }
      near = edge;
      order = before?.order;
    }
    const span: Span = { query: request.functionName, args, cursor, order, near, end: undefined };
    const pieces = await this.tile(ctx, span, typeof numItems === "number" ? numItems : undefined);
    const ids = await ctx.runMutation(this.installation.component.rows.write, {
      ...scope,
      pages: pieces.map(({ input }) => input),
    });
    const results: PageResult[] = [];
    for (const [index, { input, run }] of pieces.entries()) {
      const pageId = ids[index] ?? "";
      results.push(
        run.refused === undefined
          ? await this.answer(ctx, request.runtime, pageId, run, input.members, new Map(), [])
          : { pageId, refused: run.refused, removed: [] },
      );
    }
    return results;
  }

  /** The pieces an opened span of `numItems` rows is held in. */
  private async tile(
    ctx: Ctx,
    span: Span,
    numItems: number | undefined,
  ): Promise<Array<{ input: PageInput; run: Run }>> {
    const runs: Array<{ span: Span; run: Run }> = [];
    let at = span;
    let left = numItems;
    for (;;) {
      const run = await this.run(
        ctx,
        at,
        left === undefined ? undefined : Math.min(left, PAGE_ROWS),
      );
      runs.push({ span: at, run });
      left = left === undefined ? undefined : left - run.count;
      if (
        left === undefined ||
        left <= 0 ||
        run.count === 0 ||
        run.isDone ||
        run.continueCursor === null ||
        run.paged === undefined ||
        run.refused !== undefined
      ) {
        break;
      }
      at = {
        ...at,
        cursor: run.continueCursor,
        order: run.paged.order,
        near: run.paged.edge ?? undefined,
      };
    }
    let tail = runs.length;
    let rest = 0;
    while (tail > 0 && rest + (runs[tail - 1]?.run.count ?? 0) <= 2 * PAGE_ROWS) {
      tail -= 1;
      rest += runs[tail]?.run.count ?? 0;
    }
    const last = runs.at(-1);
    const from = runs[tail];
    if (
      last !== undefined &&
      from !== undefined &&
      tail < runs.length - 1 &&
      last.run.refused === undefined
    ) {
      const { paged, continueCursor, isDone } = last.run;
      const end =
        isDone || paged === undefined || continueCursor === null
          ? undefined
          : {
              endCursor: continueCursor,
              far: paged.order === "asc" ? paged.hi : paged.lo,
              edge: paged.edge,
            };
      const merged = { ...from.span, end };
      runs.splice(tail, runs.length - tail, {
        span: merged,
        run: await this.run(ctx, merged, end === undefined ? 2 * PAGE_ROWS + 1 : undefined),
      });
    }
    return await Promise.all(
      runs.map(async ({ span: piece, run }) => ({
        input: await this.piece(
          piece,
          run,
          piece.end?.endCursor ?? (run.isDone ? null : run.continueCursor),
        ),
        run,
      })),
    );
  }

  /**
   * Runs a held page again over its pinned span. A page that now holds more than twice
   * `PAGE_ROWS` rows is re-tiled into pages of `PAGE_ROWS`, each pinned at its last row's
   * cursor; past `MAX_PIECES` the rest is one dirty page the next batch runs.
   */
  private async rerun(
    ctx: Ctx,
    scope: Scope,
    runtime: PageRequest["runtime"],
    page: { _id: string; members: Member[] } & Omit<PageInput, "holders" | "shapes">,
  ): Promise<PageResult[]> {
    const args = record(page.args) ?? {};
    const order = page.order ?? "asc";
    const far = order === "asc" ? page.hi : page.lo;
    let span: Span = {
      query: page.query,
      args,
      cursor: page.cursor,
      order: page.order,
      near: order === "asc" ? page.lo : page.hi,
      end:
        page.endCursor === null || far === undefined
          ? undefined
          : { endCursor: page.endCursor, far, edge: page.edge ?? null },
    };
    const pieces: Array<{ input: PageInput; run?: Run }> = [];
    for (;;) {
      const whole = await this.run(ctx, span, span.end ? undefined : 2 * PAGE_ROWS + 1);
      const fits = whole.count <= 2 * PAGE_ROWS && (span.end !== undefined || whole.isDone);
      if (whole.paged === undefined || fits) {
        const endCursor = span.end?.endCursor ?? (whole.isDone ? null : whole.continueCursor);
        pieces.push({ input: await this.piece(span, whole, endCursor), run: whole });
        break;
      }
      if (pieces.length === MAX_PIECES - 1) {
        pieces.push({ input: this.pending(span, whole.paged.order) });
        break;
      }
      const head = await this.run(ctx, { ...span, end: undefined }, PAGE_ROWS);
      if (head.continueCursor === null || head.paged === undefined) {
        throw new Error("An embedded page split found no boundary.");
      }
      pieces.push({ input: await this.piece(span, head, head.continueCursor), run: head });
      span = { ...span, cursor: head.continueCursor, near: head.paged.edge ?? undefined };
    }
    const ids = await ctx.runMutation(this.installation.component.rows.write, {
      ...scope,
      replaces: page._id,
      pages: pieces.map(({ input }) => input),
    });
    const prior = new Map(
      page.members.map((member) => [memberKey(member.table, member.id), member]),
    );
    const kept = new Set(
      pieces.flatMap(({ run }) => run?.rows.map((row) => memberKey(row.table, row.rowId)) ?? []),
    );
    const removed = [...prior.values()]
      .filter((member) => !kept.has(memberKey(member.table, member.id)))
      .map((member) => ({ table: member.table, rowId: member.id }));
    const results: PageResult[] = [];
    for (const [index, { input, run }] of pieces.entries()) {
      const pageId = ids[index] ?? "";
      results.push(
        run === undefined
          ? { pageId, pending: true }
          : run.refused !== undefined
            ? { pageId, refused: run.refused, removed }
            : await this.answer(
                ctx,
                runtime,
                pageId,
                run,
                input.members,
                prior,
                index === 0 ? removed : [],
              ),
      );
    }
    return results;
  }

  /** Runs the page's query over `span`, asking `numItems` rows unless the span is pinned. */
  private async run(ctx: Ctx, span: Span, numItems: number | undefined): Promise<Run> {
    const pagination = record(span.args.paginationOpts);
    const { endCursor: _asked, ...options } = pagination ?? {};
    const args =
      pagination === undefined
        ? span.args
        : {
            ...span.args,
            paginationOpts: {
              ...options,
              cursor: span.cursor,
              numItems: numItems ?? options.numItems,
              ...(span.end === undefined ? {} : { endCursor: span.end.endCursor }),
            },
          };
    const { result, rows, reads, refused } = await invokeQueryCapture(
      ctx,
      this.installation.component,
      span.query,
      args,
      PAGE_LIMITS,
      true,
    );
    const answered = record(result);
    const continueCursor =
      typeof answered?.continueCursor === "string" ? answered.continueCursor : null;
    const isDone = answered?.isDone !== false;
    let paged: Run["paged"];
    let count = 0;
    const resolved = reads.map((read) => {
      if (read.page === undefined) return read;
      const { order } = read.page;
      count = read.page.rows;
      const asc = order === "asc";
      const near = span.cursor === null ? undefined : span.near;
      const lo = (asc ? near : span.end?.far) ?? read.lo;
      const hi = (asc ? span.end?.far : near) ?? read.hi;
      const edge = span.end === undefined ? read.page.edge : span.end.edge;
      paged = { order, lo, hi, edge };
      return {
        topic: read.topic,
        table: read.table,
        lo,
        hi,
        ...(read.shape ? { shape: read.shape } : {}),
      };
    });
    return {
      result,
      rows,
      reads: resolved,
      paged,
      count,
      continueCursor,
      isDone,
      ...(refused === undefined ? {} : { refused }),
    };
  }

  private async piece(span: Span, run: Run, endCursor: string | null): Promise<PageInput> {
    return {
      query: span.query,
      args: span.args,
      cursor: span.cursor,
      endCursor,
      ...(run.paged !== undefined
        ? { order: run.paged.order, lo: run.paged.lo, hi: run.paged.hi, edge: run.paged.edge }
        : run.refused !== undefined && span.order !== undefined
          ? this.bounds(span, span.order)
          : {}),
      members: await this.members(run.rows),
      dirty: false,
      holders: run.reads.map(({ topic, table, lo, hi }) => ({ topic, table, lo, hi })),
      shapes: run.reads.flatMap(({ shape }) => (shape === undefined ? [] : [shape])),
    };
  }

  /** The rest of a split too long for one mutation: held dirty, with nothing registered yet. */
  private pending(span: Span, order: Order): PageInput {
    return {
      query: span.query,
      args: span.args,
      cursor: span.cursor,
      endCursor: span.end?.endCursor ?? null,
      ...this.bounds(span, order),
      members: [],
      dirty: true,
      holders: [],
      shapes: [],
    };
  }

  /** The span's pinned coverage, kept by a page whose run did not read it. */
  private bounds(span: Span, order: Order): Pick<PageInput, "order" | "lo" | "hi" | "edge"> {
    const near = span.cursor === null ? undefined : span.near;
    const far = span.end?.far;
    return {
      order,
      ...(order === "asc"
        ? { ...(near ? { lo: near } : {}), ...(far ? { hi: far } : {}) }
        : { ...(far ? { lo: far } : {}), ...(near ? { hi: near } : {}) }),
      ...(span.end ? { edge: span.end.edge } : {}),
    };
  }

  /**
   * The page's rows as the replica receives them: every member named, full documents only for
   * the rows whose hash differs from what the page held, and every collaborative row's merge
   * manifest. A member's hash leaves its merge fields out, and a merge group moves only the
   * manifest, so a page re-run by one sends it whether or not the row's plain fields changed.
   */
  private async answer(
    ctx: Ctx,
    runtime: PageRequest["runtime"],
    pageId: string,
    run: Run,
    members: readonly Member[],
    prior: ReadonlyMap<string, Member>,
    removed: Array<{ table: string; rowId: string }>,
  ): Promise<PageResult> {
    const changed = run.rows.filter(
      (row, index) =>
        row.mergeFields.length > 0 ||
        prior.get(memberKey(row.table, row.rowId))?.hash !== members[index]?.hash,
    );
    const live = await completeQueryRows(
      ctx,
      this.installation.component,
      runtime,
      run.rows,
      run.result,
      changed,
    );
    return {
      pageId,
      ...live,
      members: run.rows.map((row) => ({ table: row.table, rowId: row.rowId })),
      removed,
      continueCursor: run.continueCursor,
    };
  }

  private async members(rows: readonly QueryRow[]): Promise<Member[]> {
    return await Promise.all(
      rows.map(async (row) => ({
        table: row.table,
        id: row.rowId,
        hash: await hashDocument(row.fields, row.mergeFields),
      })),
    );
  }
}
