import { ConvexError, v, type Infer } from "convex/values";
import { EMBEDDED_ERROR_CODES, hostedError } from "../lib/error";
import { type GenericQueryCtx, type GenericDataModel } from "convex/server";

import { Meter } from "../component/meter";
import type { Usage } from "../lib/limit";
import { boundaryValidator, pageInputValidator, type PageInput } from "../component/pages";
import { Limit } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { cursorValidator, tailedValidator } from "../component/sequenced/answers";
import { Lineage } from "../component/sequenced/lineage";
import { LOG_FIELD, logAffords } from "../component/sequenced/log";
import { record } from "../lib/record";
import type { Installation } from "./installation";
import { KnownPrints } from "./known";
import { Answer, pageRowsValidator, resultPartValidator, type Answered, type Ask } from "./answer";
import {
  invokeQueryCapture,
  type Boundary,
  type Measured,
  type Refused,
  type Start,
  unplaced,
} from "./query";
import { Bounds } from "./bounds";
import { Budget } from "./budget";
import { Paged, pagedValidator } from "./paged";
import { Pages, type Read } from "./pages";
import { Principal } from "./principal";
import type { Line, Results } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Reread } from "../../../../docs/spec/fields/log.yaml";
import type { Disclose, Tail } from "../../../../docs/spec/fields/feeds.yaml";
import type {
  Caller,
  Fingerprint,
  Known,
  Withholds,
  Lean,
  Owed,
  Reduced,
  Stateless,
  Watch,
  Withheld,
} from "../../../../docs/spec/sync/pages.yaml";
import type { Grown, Pass, Spent, Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Refused as Reset } from "../../../../docs/spec/sync/reset.md";
import type { Scope } from "../../../../docs/spec/sync/peers.yaml";
import type { Unplaced } from "../../../../docs/spec/queries/watches.yaml";

/** {@link Watch} */
export const openValidator = () =>
  v.object({
    kind: v.literal("open"),
    functionName: v.string(),
    args: v.any(),
    after: v.optional(
      v.object({
        edge: pageInputValidator().fields.edge,
        order: pageInputValidator().fields.order,
      }),
    ),
    /** docs/spec/queries/pagination.yaml, Cursors */
    boundary: v.optional(boundaryValidator()),
    /** docs/spec/queries/pagination.yaml, Sent */
    end: v.optional(v.union(boundaryValidator(), v.null())),
  });

const spanFields = () => {
  const { dirty: _dirty, ...fields } = pageInputValidator().fields;
  return fields;
};

const rowValidator = () => v.object({ table: v.string(), rowId: v.string() });

/** {@link Watch}, {@link Stateless} */
export const rerunValidator = () =>
  v.object({
    kind: v.literal("rerun"),
    ...spanFields(),
    /** {@link Fingerprint} */
    known: v.bytes(),
    /** {@link Scope} */
    scoped: v.optional(v.array(rowValidator())),
  });

const refusedValidator = () =>
  v.object({
    refused: v.string(),
    code: v.optional(v.string()),
    refusal: v.optional(v.string()),
    data: v.optional(v.string()),
  });

export const pageResultValidator = () =>
  v.union(
    v.object({ pending: v.literal(true) }),
    v.object({
      /** {@link Lean}, {@link Paged} */
      members: v.optional(pagedValidator(rowValidator())),
      rooms: v.optional(v.bytes()),
      ...pageRowsValidator().fields,
      ...resultPartValidator().fields,
    }),
    refusedValidator(),
  );

/** {@link Watch}, {@link Owed}, {@link Reread}, {@link Tail} */
export const rowsRequestValidator = () =>
  v.object({
    kind: v.literal("rows"),
    ...spanFields(),
    owed: v.optional(v.literal(true)),
    /** {@link Fingerprint} */
    known: v.bytes(),
    /** {@link Withholds} */
    withholds: v.optional(v.bytes()),
    /** {@link Scope} */
    scoped: v.optional(v.array(rowValidator())),
    result: v.optional(v.string()),
    since: v.optional(v.int64()),
    follows: v.optional(
      v.array(
        v.object({
          field: v.string(),
          cursor: v.union(cursorValidator(), v.null()),
          own: v.optional(v.string()),
          behind: v.optional(v.literal(true)),
          upTo: v.optional(v.int64()),
        }),
      ),
    ),
  });

const spanRefusedValidator = () =>
  v.object({
    refused: v.string(),
    code: v.optional(v.string()),
    refusal: v.optional(v.string()),
    data: v.optional(v.string()),
  });

const splitValidator = () => v.object({ split: v.literal(true) });

/** {@link Fingerprint}, {@link Tail} */
const printed = {
  fingerprints: v.bytes(),
  /** {@link Withholds} */
  withholds: v.optional(v.bytes()),
  rooms: v.optional(v.bytes()),
  tails: v.optional(v.array(tailedValidator())),
};

/** {@link Watch} */
export const rowsAnsweredValidator = () =>
  v.union(
    v.object({
      ...printed,
      ...pageRowsValidator().fields,
      ...resultPartValidator().fields,
    }),
    v.object({ ...printed, ...pageRowsValidator().fields }),
    /** {@link Watch} */
    v.object({ holds: v.literal(true) }),
    splitValidator(),
    spanRefusedValidator(),
  );

type RowsRequest = Infer<ReturnType<typeof rowsRequestValidator>>;
type Follows = NonNullable<RowsRequest["follows"]>;
type FieldTail = Infer<ReturnType<typeof tailedValidator>>;
type RowsAnswered = Infer<ReturnType<typeof rowsAnsweredValidator>>;
type OpenRequest = Infer<ReturnType<typeof openValidator>>;
type RerunRequest = Infer<ReturnType<typeof rerunValidator>>;
type PageResult = Infer<ReturnType<typeof pageResultValidator>>;

/** {@link Stateless}, {@link Withheld} */
export const readValidator = () =>
  v.union(
    v.object({
      pages: v.array(pageResultValidator()),
      spans: v.array(pageInputValidator()),
    }),
    v.object({
      withheld: v.string(),
      code: v.string(),
      refusal: v.optional(v.string()),
    }),
  );

type Snapshot = Infer<ReturnType<typeof readValidator>>;
type Reader = GenericQueryCtx<GenericDataModel>;
type SpanCovered = Pick<
  PageInput,
  "query" | "args" | "cursor" | "endCursor" | "order" | "lo" | "hi" | "edge" | "boundary"
>;
type Order = "asc" | "desc";
/** {@link Watch} */
type Found = Read<Refused, { answered: Answered; tails: FieldTail[] }>;

interface Span {
  query: string;
  args: Record<string, unknown>;
  cursor: string | null;
  order: Order | undefined;
  near: ArrayBuffer | undefined;
  end: { endCursor: string; far: ArrayBuffer; edge: ArrayBuffer | null } | undefined;
  boundary?: Boundary;
}

/** {@link Reduced} */
type Run = Ran &
  (
    | { answered: Answered; refused?: undefined }
    | { answered?: undefined; refused: Refused }
    | { answered?: undefined; refused?: undefined }
  );

interface Ran {
  span: Span;
  numItems: number | undefined;
  paged: { order: Order; lo: ArrayBuffer; hi: ArrayBuffer; edge: ArrayBuffer | null } | undefined;
  count: number;
  continueCursor: string | null;
  isDone: boolean;
  start?: Start;
  measured?: Measured;
  /** {@link Single} */
  journaled?: true;
  /** {@link Grown} */
  bytes?: number;
}

/** {@link Known} */
type Piece = { input: PageInput; run?: Run; unasked?: true };

interface Rest {
  span: Span;
  rows: number | undefined;
  pin?: Boundary;
}

interface Tiled {
  span: Span;
  run: Run;
  endCursor: string | null;
}

/** {@link Stateless}, {@link Watch} */
export class Page {
  /** {@link Line} */
  static readonly #LATER: Partial<Usage> = Meter.plus(Meter.CALL, Meter.LINE);
  static readonly #OPENED: Ask = { known: new ArrayBuffer(0), whole: true, prints: false };
  static readonly #UNASKED = new ArrayBuffer(0);

  constructor(private readonly installation: Installation) {}

  /** {@link Results} */
  private static async carried(
    ctx: Reader,
    pages: PageResult[],
    bytes: number,
  ): Promise<PageResult[]> {
    let carried = bytes;
    const out: PageResult[] = [];
    for (const page of pages) {
      if (!("refused" in page) || page.data === undefined) {
        out.push(page);
        continue;
      }
      const size = DocumentSize.value(page.data);
      if (carried + size <= LIMITS.functionResultBytes) {
        carried += size;
        out.push(page);
        continue;
      }
      const { name } = await ctx.meta.getFunctionMetadata();
      const { data: _dropped, ...refused } = page;
      out.push({
        ...refused,
        refused: Limit.result(name, carried + size),
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
      });
    }
    return out;
  }

  private async opened(ctx: Reader, request: OpenRequest, bounds: Bounds) {
    const args = record(request.args);
    if (args === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Embedded page arguments must be an object.");
    const pagination = record(args.paginationOpts);
    const numItems = pagination?.numItems;
    const cursor = typeof pagination?.cursor === "string" ? pagination.cursor : null;
    if (
      pagination !== undefined &&
      (typeof numItems !== "number" || !Number.isSafeInteger(numItems) || numItems < 1)
    ) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An embedded page reads at least one item.");
    }
    const before =
      cursor === null || request.after === undefined ? undefined : await bounds.open(request.after);
    const near = before?.edge ?? undefined;
    const order = before?.order;
    const boundary = cursor === null ? request.boundary : undefined;
    const span: Span = {
      query: request.functionName,
      args,
      cursor,
      order,
      near,
      end: undefined,
      ...(boundary === undefined ? {} : { boundary }),
    };
    const pin = typeof numItems === "number" ? request.end : undefined;
    const count = pin === null || typeof numItems !== "number" ? undefined : numItems;
    return await this.tile(ctx, bounds, span, count, Page.#OPENED, pin ?? undefined);
  }

  /** {@link Known} */
  private async answers(
    ctx: Reader,
    bounds: Bounds,
    pieces: ReadonlyArray<Piece>,
    ask: Ask,
  ): Promise<PageResult[]> {
    const results: PageResult[] = [];
    let known: KnownPrints | undefined;
    for (const { run, unasked } of pieces) {
      if (run === undefined) results.push({ pending: true });
      else if (run.refused !== undefined) results.push(Page.refused(run.refused));
      else {
        const answered = Page.answeredBy(run);
        const held = unasked === true ? (known ??= new KnownPrints(ask.known)) : undefined;
        results.push(
          await this.paged(
            ctx,
            bounds,
            held === undefined ? answered : Answer.kept(answered, held),
          ),
        );
      }
    }
    return results;
  }

  private static answeredBy({ answered }: Run): Answered {
    if (answered === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A page kept a run its tiling dropped.");
    return answered;
  }

  /** {@link Lean} */
  private async paged(ctx: Reader, bounds: Bounds, answered: Answered) {
    const { members, part } = answered;
    if (part === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A page's run answered no part of its result.");
    return {
      ...(members === undefined ? {} : { members: Paged.encode(members) }),
      ...(await this.answer(ctx, bounds, answered)),
      ...part,
      ...Page.roomed(answered),
    };
  }

  /** {@link Stateless}, {@link Withheld}, {@link Reset} */
  async read(ctx: Reader, request: OpenRequest | RerunRequest): Promise<Snapshot> {
    const { bounds, scoped } = await this.keys(ctx, request.kind === "rerun" ? request.scoped : []);
    let pieces: Piece[];
    let pages: PageResult[];
    if (request.kind === "open") {
      try {
        pieces = await this.opened(ctx, request, bounds);
        pages = await this.answers(ctx, bounds, pieces, Page.#OPENED);
      } catch (error) {
        const why = Page.failed(error);
        if (why === undefined) throw error;
        return why;
      }
    } else {
      const covered = Page.covered(await bounds.open(request));
      const ask = { known: request.known, whole: true, ...scoped };
      pieces = await this.tile(ctx, bounds, covered, request.rows, ask, request.pin);
      pages = await this.answers(ctx, bounds, pieces, ask);
    }
    const spans = await Promise.all(pieces.map(async ({ input }) => await bounds.seal(input)));
    const bytes = pieces.reduce((sum, { run }) => sum + (run?.bytes ?? 0), 0);
    return { pages: await Page.carried(ctx, pages, bytes), spans };
  }

  private static failed(
    error: unknown,
  ): { withheld: string; code: string; refusal?: string } | undefined {
    const data = error instanceof ConvexError ? record(error.data) : undefined;
    const code = data?.code;
    if (
      typeof code !== "string" ||
      !Object.hasOwn(EMBEDDED_ERROR_CODES, code) ||
      code === "EMBEDDED_PROTOCOL_MISMATCH"
    )
      return undefined;
    return {
      withheld: typeof data?.message === "string" ? data.message : "Server Error",
      code,
      ...(typeof data?.refusal === "string" ? { refusal: data.refusal } : {}),
    };
  }

  /** {@link Pass}, {@link Spent}, {@link Known} */
  private async tile(
    ctx: Reader,
    bounds: Bounds,
    span: Span,
    rows: number | undefined,
    ask: Ask,
    pin?: Boundary,
  ): Promise<Piece[]> {
    const pieces: Piece[] = [];
    const meter = new Meter(ctx);
    let most: Partial<Usage> = {};
    let returned = 0;
    let largest = 0;
    let next: Rest | undefined = { span, rows, pin };
    let asking = ask;
    while (next !== undefined) {
      const before = await meter.used();
      const { tiled, rest, run } = await this.step(
        ctx,
        bounds,
        next.span,
        next.rows,
        { ...asking, bytes: Budget.LINE - returned },
        next.pin,
      );
      returned += run.bytes ?? 0;
      largest = Math.max(largest, run.bytes ?? 0);
      if (tiled !== undefined)
        pieces.push({
          input: this.piece(tiled.span, tiled.run, tiled.endCursor, next),
          run: tiled.run,
          ...(asking === ask ? {} : { unasked: true as const }),
        });
      if (tiled?.run.answered !== undefined && ask.known.byteLength > 0)
        asking = { ...ask, known: Page.#UNASKED };
      most = Meter.most(most, before, await meter.used());
      if (
        rest !== undefined &&
        ((!ask.whole && pieces.length > 0) ||
          run.journaled === true ||
          returned + largest > Budget.LINE ||
          !(await meter.reserve(Meter.plus(most, Page.#LATER))))
      ) {
        pieces.push({ input: this.pending(rest) });
        break;
      }
      next = rest;
    }
    return pieces;
  }

  private async step(
    ctx: Reader,
    bounds: Bounds,
    span: Span,
    rows: number | undefined,
    ask: Ask,
    pin: Boundary | undefined,
  ): Promise<{ tiled?: Tiled; rest?: Rest; run: Run }> {
    if (span.end !== undefined) {
      const run = await this.run(ctx, bounds, span, undefined, ask);
      const { paged, continueCursor } = run;
      if (
        run.refused !== undefined ||
        paged === undefined ||
        continueCursor === null ||
        continueCursor === span.end.endCursor
      )
        return { tiled: { span, run, endCursor: span.end.endCursor }, run };
      const rest = {
        ...span,
        cursor: continueCursor,
        order: paged.order,
        near: paged.edge ?? undefined,
      };
      return {
        tiled: { span: { ...span, end: undefined }, run, endCursor: continueCursor },
        rest: { span: rest, rows: undefined },
        run,
      };
    }
    const asked = record(span.args.paginationOpts)?.numItems;
    // docs/spec/queries/pagination.yaml, Asked
    const numItems =
      typeof asked === "number" ? Math.min(asked, Math.max(rows ?? asked, 1)) : undefined;
    const run = await this.run(ctx, bounds, span, numItems, ask, pin);
    let pinned = pin;
    const { paged, continueCursor, measured } = run;
    if (pinned !== undefined) {
      if (measured === undefined || run.refused !== undefined) pinned = undefined;
      else if (measured.rows === 0) {
        if (span.cursor === null || span.near === undefined) pinned = undefined;
        else {
          const end = { endCursor: span.cursor, far: span.near, edge: span.near };
          return { rest: { span: Page.ordered({ ...span, end }, run), rows: undefined }, run };
        }
      } else if (measured.rows < run.count) {
        return { rest: { span: Page.ordered(span, run), rows: measured.rows }, run };
      } else if (measured.reached) {
        return { tiled: { span, run, endCursor: continueCursor }, run };
      }
    }
    const left = rows === undefined ? undefined : rows - run.count;
    if (
      paged === undefined ||
      continueCursor === null ||
      run.refused !== undefined ||
      run.isDone ||
      run.count === 0 ||
      (pinned === undefined && left !== undefined && left <= 0)
    ) {
      return { tiled: { span, run, endCursor: run.isDone ? null : continueCursor }, run };
    }
    const rest = {
      ...span,
      cursor: continueCursor,
      order: paged.order,
      near: paged.edge ?? undefined,
    };
    return {
      tiled: { span, run, endCursor: continueCursor },
      rest: { span: rest, rows: left, ...(pinned === undefined ? {} : { pin: pinned }) },
      run,
    };
  }

  private static ordered(span: Span, run: Run): Span {
    return { ...span, order: run.paged?.order ?? span.order ?? "asc" };
  }

  /** {@link Watch}, {@link Reset} */
  async rows(ctx: Reader, request: RowsRequest): Promise<RowsAnswered> {
    const { bounds, scoped } = await this.keys(ctx, request.scoped);
    return await this.answered(ctx, bounds, request, scoped);
  }

  /** {@link Sealed}, {@link Scope} */
  private async keys(
    ctx: Reader,
    rows: readonly { table: string; rowId: string }[] = [],
  ): Promise<{ bounds: Bounds; scoped: Pick<Ask, "scoped"> }> {
    const { page } = this.installation.component.rows;
    const { units, ...ring } = await ctx.runQuery(
      page,
      rows.length === 0 ? {} : { rows: [...rows] },
    );
    return {
      bounds: new Bounds(ctx, page, ring),
      scoped: units === undefined || units.length === 0 ? {} : { scoped: units },
    };
  }

  private async answered(
    ctx: Reader,
    bounds: Bounds,
    request: RowsRequest,
    scoped: Pick<Ask, "scoped">,
  ): Promise<RowsAnswered> {
    const answer = Pages.answer(await this.found(ctx, bounds, request, scoped));
    switch (answer.kind) {
      case "split":
        return { split: true };
      case "refused":
        return Page.refused(answer.refused);
      case "holds":
        return { holds: true };
      case "rows": {
        const { answered, tails } = answer.rows;
        return {
          fingerprints: answered.prints,
          ...(answered.withholds === undefined ? {} : { withholds: answered.withholds }),
          ...Page.roomed(answered),
          ...(tails.length === 0 ? {} : { tails }),
          ...(await this.answer(ctx, bounds, answered)),
          ...answered.part,
        };
      }
      default:
        return answer satisfies never;
    }
  }

  /** {@link Watch} */
  private async found(
    ctx: Reader,
    bounds: Bounds,
    request: RowsRequest,
    scoped: Pick<Ask, "scoped">,
  ): Promise<Found> {
    const spanned = await this.spanned(ctx, bounds, request, scoped);
    switch (spanned.kind) {
      case "ran":
        break;
      default:
        return spanned;
    }
    const { answered, bytes } = spanned;
    const tails = await this.tails(ctx, request.follows ?? [], answered, bytes);
    const rows = { answered, tails };
    if (answered.part !== undefined) return { kind: "whole", rows };
    return Page.carries(answered, request.known, tails.length)
      ? { kind: "rows", rows }
      : { kind: "same" };
  }

  /** {@link Watch}, docs/spec/sync/peers.yaml, Ranked */
  static carries(this: void, answered: Answered, known: ArrayBuffer, tails: number): boolean {
    return (
      answered.rooms !== undefined ||
      answered.changes.length > 0 ||
      tails > 0 ||
      answered.prints.byteLength + Page.withheld(answered) * 8 !== known.byteLength
    );
  }

  static roomed(this: void, { rooms }: Answered): { rooms?: ArrayBuffer } {
    return rooms === undefined ? {} : { rooms };
  }

  /** {@link Withholds} */
  private static withheld({ withholds }: Answered): number {
    return withholds === undefined ? 0 : new DataView(withholds).getUint32(0);
  }

  /** {@link Tail} */
  private async tails(
    ctx: Reader,
    follows: Follows,
    { followed, changes }: Answered,
    bytes: number,
  ): Promise<FieldTail[]> {
    if (followed === undefined || followed.length === 0) return [];
    const returned = new Set(followed);
    const sent = new Set(
      changes.flatMap((row) =>
        typeof row === "string"
          ? []
          : (row.merged ?? []).map((field) => Lineage.ref(row.table, row.rowId, field)),
      ),
    );
    const named = new Set<string>();
    const fields = follows.flatMap(({ field, cursor, own, behind, upTo }) => {
      if (named.has(field)) return [];
      named.add(field);
      return returned.has(field) &&
        (sent.has(field) || behind === true || own !== undefined || upTo !== undefined)
        ? [
            {
              field,
              cursor,
              ...(own === undefined ? {} : { own }),
              ...(upTo === undefined ? {} : { upTo }),
            },
          ]
        : [];
    });
    if (fields.length === 0) return [];
    const left = await new Meter(ctx).residual(
      Meter.plus(Meter.CALL, {
        documentsRead: LOG_FIELD.documents,
        databaseQueries: LOG_FIELD.ranges,
      }),
    );
    const room = {
      bytes: Math.min(Budget.LINE - bytes, left.bytesRead - LIMITS.documentBytes),
      documents: left.documentsRead,
      ranges: left.databaseQueries,
    };
    if (!logAffords({ ...room, taken: true })) {
      const snapshot = ctx.meta.getSnapshotTs();
      return fields.map(({ field, cursor, upTo }) => ({
        field,
        rows: [],
        prefix: 0,
        cursor,
        more: true,
        named: [],
        upTo: upTo !== undefined && upTo < snapshot ? upTo : snapshot,
      }));
    }
    return await ctx.runQuery(this.installation.component.fields.tails, { fields, room });
  }

  /** {@link Reduced} */
  private async spanned(
    ctx: Reader,
    bounds: Bounds,
    request: RowsRequest,
    scoped: Pick<Ask, "scoped">,
  ): Promise<
    | Exclude<Found, { kind: "same" | "rows" | "whole" }>
    | { kind: "ran"; answered: Answered; bytes: number }
  > {
    const covered = Page.covered(await bounds.open(request));
    const ask = {
      ...scoped,
      known: request.known,
      ...(request.withholds === undefined ? {} : { withholds: request.withholds }),
      whole: false,
      ...(request.result === undefined ? {} : { result: request.result }),
      ...(request.follows === undefined || request.follows.length === 0
        ? {}
        : { follows: request.follows.map(({ field }) => field) }),
    };
    const pieces = await this.tile(ctx, bounds, covered, request.rows, ask, request.pin);
    const [only] = pieces;
    if (pieces.length !== 1 || only?.run === undefined) return { kind: "pieces" };
    const { run } = only;
    if (run.refused !== undefined) return { kind: "refused", refused: run.refused };
    if (request.owed === true) return { kind: "owed" };
    if (run.continueCursor !== request.endCursor && request.endCursor !== null)
      return { kind: "moved" };
    return { kind: "ran", answered: Page.answeredBy(run), bytes: run.bytes ?? 0 };
  }

  private static covered(page: SpanCovered): Span {
    const order = page.order ?? "asc";
    const far = order === "asc" ? page.hi : page.lo;
    return {
      query: page.query,
      args: record(page.args) ?? {},
      cursor: page.cursor,
      ...(page.boundary === undefined ? {} : { boundary: page.boundary }),
      order: page.order,
      near: order === "asc" ? page.lo : page.hi,
      end:
        page.endCursor === null || far === undefined
          ? undefined
          : { endCursor: page.endCursor, far, edge: page.edge ?? null },
    };
  }

  private static refused({ message, ...typed }: Refused) {
    return { refused: message, ...typed };
  }

  private async run(
    ctx: Reader,
    bounds: Bounds,
    span: Span,
    numItems: number | undefined,
    asking: Ask,
    measure?: Boundary,
  ): Promise<Run> {
    /** {@link Unplaced} */
    const missing = unplaced(this.installation.manifest, span.query, "query");
    if (missing !== undefined)
      return {
        span,
        numItems,
        paged: undefined,
        count: 0,
        continueCursor: null,
        isDone: true,
        refused: missing,
      };
    const ask = {
      ...asking,
      ...(measure !== undefined && span.cursor !== null && span.near !== undefined
        ? { past: true as const }
        : {}),
    };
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
    const { answered, reads, refused, start, measured, journaled, bytes, continueCursor, isDone } =
      await invokeQueryCapture(
        ctx,
        this.installation.component,
        span.query,
        args,
        ask,
        await new Meter(ctx).residual(Meter.CALL),
        span.boundary,
        measure,
        await bounds.ring(),
      );
    let paged: Run["paged"];
    let count = 0;
    const end = continueCursor === span.end?.endCursor ? span.end : undefined;
    for (const read of reads) {
      const { order } = read.page;
      count = read.page.rows;
      const asc = order === "asc";
      const near = span.cursor === null ? (start?.near ?? undefined) : span.near;
      const lo = (asc ? near : end?.far) ?? read.lo;
      const hi = (asc ? end?.far : near) ?? read.hi;
      const edge = end === undefined ? read.page.edge : end.edge;
      paged = { order, lo, hi, edge };
    }
    const ran = {
      span,
      numItems,
      paged,
      count,
      continueCursor,
      isDone,
      ...(start === undefined ? {} : { start }),
      ...(measured === undefined ? {} : { measured }),
      ...(journaled === undefined ? {} : { journaled }),
      ...(bytes === undefined ? {} : { bytes }),
    };
    if (refused !== undefined) return { ...ran, refused };
    return answered === undefined ? ran : { ...ran, answered };
  }

  /** {@link Owed} */
  private piece(span: Span, run: Run, endCursor: string | null, { rows, pin }: Rest): PageInput {
    const owed = run.refused !== undefined && span.end === undefined;
    return {
      query: span.query,
      args: span.args,
      cursor: span.cursor,
      ...(span.boundary === undefined ? {} : { boundary: span.boundary }),
      endCursor,
      ...(run.paged !== undefined
        ? { order: run.paged.order, lo: run.paged.lo, hi: run.paged.hi, edge: run.paged.edge }
        : run.refused !== undefined && span.order !== undefined
          ? this.bounds(span, span.order)
          : {}),
      ...(owed && rows !== undefined ? { rows } : {}),
      ...(owed && pin !== undefined ? { pin } : {}),
      dirty: false,
    };
  }

  private pending({ span, rows, pin }: Rest): PageInput {
    const order = span.order ?? "asc";
    return {
      query: span.query,
      args: span.args,
      cursor: span.cursor,
      ...(span.boundary === undefined ? {} : { boundary: span.boundary }),
      endCursor: span.end?.endCursor ?? null,
      ...this.bounds(span, order),
      ...(rows === undefined ? {} : { rows }),
      ...(pin === undefined ? {} : { pin }),
      dirty: true,
    };
  }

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

  /** {@link Fingerprint}, {@link Disclose}, {@link Caller} */
  private async answer(ctx: Reader, bounds: Bounds, { changes, files }: Answered) {
    const fields: string[] = [];
    for (const row of changes)
      if (typeof row !== "string")
        for (const field of row.merged ?? []) fields.push(Lineage.ref(row.table, row.rowId, field));
    const upTo = fields.length === 0 ? 0n : ctx.meta.getSnapshotTs();
    const identity = fields.length === 0 ? undefined : (await Principal.open(ctx))?.key;
    const caps = await Promise.all(
      fields.map(async (field) => await bounds.cap(identity, field, upTo)),
    );
    let at = 0;
    return {
      changes: Paged.encode(
        changes.map((row) => {
          if (typeof row === "string") return row;
          const { merged, ...change } = row;
          const held = (merged ?? []).flatMap((field) => {
            const cap = caps[at++];
            return cap === undefined ? [] : [{ field, cap, upTo }];
          });
          return { ...change, ...(held.length === 0 ? {} : { caps: held }) };
        }),
      ),
      files: Paged.encode(files),
    };
  }
}
