import { ConvexError, v, type GenericId, type Infer } from "convex/values";
import { EMBEDDED_ERROR_CODES, hostedError } from "../lib/error";
import {
  mutationGeneric,
  type DocumentByName,
  type GenericQueryCtx,
  type GenericDataModel,
  type RegisteredMutation,
  type SystemDataModel,
} from "convex/server";

import { Meter } from "../component/meter";
import { ReplicaId } from "../component/replicas";
import type { Usage } from "../lib/limit";
import { boundaryValidator, pageInputValidator, type PageInput } from "../component/pages";
import { currentRuntime } from "../contract/wire";
import { WIRE_PAGE_ROWS } from "../contract/generated";
import { fingerprint, hashDocument } from "../lib/hash";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { Lineage } from "../component/sequenced/lineage";
import { record } from "../lib/record";
import { unbase64 } from "../lib/base64";
import { Hex } from "../lib/digest";
import type { Installation } from "./installation";
import {
  invokeQueryCapture,
  pageRowsValidator,
  resultPart,
  resultPartValidator,
  type Boundary,
  type Measured,
  type Minted,
  type QueryRow,
  type Refused,
  type SentRow,
  type Start,
  unplaced,
} from "./query";
import { runtimeRequestValidator } from "./batch";
import { Bounds } from "./bounds";
import { Identities } from "./identities";
import type { Line } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type {
  Fingerprint,
  Lean,
  Owed,
  Stateless,
  Watch,
  Withheld,
} from "../../../../docs/spec/sync/pages.yaml";

/** Rows per page: a page, opened or re-run, past twice this splits into pieces of this. */
export const PAGE_ROWS = WIRE_PAGE_ROWS;

/** {@link Watch} */
export const openValidator = v.object({
  kind: v.literal("open"),
  runtime: runtimeRequestValidator,
  functionName: v.string(),
  args: v.any(),
  after: v.optional(
    v.object({
      edge: pageInputValidator.fields.edge,
      order: pageInputValidator.fields.order,
    }),
  ),
  /** Where a page past the first starts when its cursor was minted on a device, not here. */
  boundary: v.optional(boundaryValidator),
  /**
   * Where the device pinned the page's end: past this row, or at the end of the range (`null`).
   * The page ends there too, rather than after its first `numItems` rows.
   */
  end: v.optional(v.union(boundaryValidator, v.null())),
});

const { dirty: _dirty, ...spanFields } = pageInputValidator.fields;

/** A held page run again over the span the device holds it at ({@link Watch}, {@link Stateless}). */
export const rerunValidator = v.object({
  kind: v.literal("rerun"),
  runtime: runtimeRequestValidator,
  ...spanFields,
  /** {@link Fingerprint}: the rows the device holds of the page, 8 bytes each, whose bodies stay. */
  known: v.bytes(),
});

const pageRequestValidator = v.object({
  kind: v.literal("remove"),
  replicaId: v.string(),
  runtime: runtimeRequestValidator,
});

const rowValidator = v.object({ table: v.string(), rowId: v.string() });

/**
 * The handler threw: the page holds no rows, and what it read before the throw stays held. An
 * Embedded error keeps its `code` and `refusal`, an application's `ConvexError` its `data` as
 * Convex JSON text, and `refused` its text.
 */
const refusedValidator = v.object({
  refused: v.string(),
  code: v.optional(v.string()),
  refusal: v.optional(v.string()),
  data: v.optional(v.string()),
});

/** An open's or a re-run's page: every row it holds is a member, and its result goes whole. */
export const pageResultValidator = v.union(
  v.object({ pending: v.literal(true) }),
  v.object({
    /** {@link Lean} */
    members: v.optional(v.array(rowValidator)),
    ...pageRowsValidator.fields,
    ...resultPartValidator.fields,
  }),
  refusedValidator,
);

/**
 * A held page's standing read over its span ({@link Watch}, {@link Owed}): the rows the device
 * does not hold, and its part unless it is `result`.
 */
export const rowsRequestValidator = v.object({
  kind: v.literal("rows"),
  runtime: runtimeRequestValidator,
  ...spanFields,
  owed: v.optional(v.literal(true)),
  /** {@link Fingerprint}: the rows the device holds, 8 bytes each. */
  known: v.bytes(),
  result: v.optional(v.string()),
});

const spanRefusedValidator = v.object({
  refused: v.string(),
  code: v.optional(v.string()),
  refusal: v.optional(v.string()),
  data: v.optional(v.string()),
});

const splitValidator = v.object({ split: v.literal(true) });

/** {@link Fingerprint}: each row's, in the page's order. */
const printed = { fingerprints: v.bytes() };

/**
 * A `rows` answer, read at its own snapshot: every row's fingerprint, the rows the device does
 * not hold, whole, and the part when its digest moved.
 */
export const rowsAnsweredValidator = v.union(
  v.object({
    ...printed,
    ...pageRowsValidator.fields,
    ...resultPartValidator.fields,
  }),
  v.object({ ...printed, ...pageRowsValidator.fields }),
  /** {@link Watch}: the rows are those the read names, its part standing. */
  v.object({ holds: v.literal(true) }),
  splitValidator,
  spanRefusedValidator,
);

type RowsRequest = Infer<typeof rowsRequestValidator>;
type RowsAnswered = Infer<typeof rowsAnsweredValidator>;
type PageRequest = Infer<typeof pageRequestValidator>;
type OpenRequest = Infer<typeof openValidator>;
type RerunRequest = Infer<typeof rerunValidator>;
type PageResult = Infer<typeof pageResultValidator>;

/** {@link Stateless}, {@link Withheld} */
export const readValidator = v.union(
  v.object({
    pages: v.array(pageResultValidator),
    spans: v.array(pageInputValidator),
  }),
  v.object({
    withheld: v.string(),
    code: v.string(),
    refusal: v.optional(v.string()),
  }),
);

type Snapshot = Infer<typeof readValidator>;
type Reader = GenericQueryCtx<GenericDataModel>;
type SpanCovered = Pick<
  PageInput,
  "query" | "args" | "cursor" | "endCursor" | "order" | "lo" | "hi" | "edge" | "boundary"
>;
type Order = "asc" | "desc";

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
  /** A device's boundary the span starts past, while no run has resolved it to `cursor`. */
  boundary?: Boundary;
}

/** One run of a page's handler, its paginated read resolved against the span it ran over. */
interface Run {
  span: Span;
  numItems: number | undefined;
  result: unknown;
  rows: QueryRow[];
  paged: { order: Order; lo: ArrayBuffer; hi: ArrayBuffer; edge: ArrayBuffer | null } | undefined;
  count: number;
  continueCursor: string | null;
  isDone: boolean;
  /** The handler's error, when it threw. */
  refused?: Refused;
  /** Where the span's boundary resolved to, when the run resolved one. */
  start?: Start;
  /** Its rows up to the boundary it measured, when it measured one. */
  measured?: Measured;
  /** It spent its call's one Convex `paginate` (`Capture.journaled`). */
  journaled?: true;
  minted?: Minted[];
}

/** A run's result as a page part (`resultPart`). */
type Part = ReturnType<typeof resultPart>;

/**
 * What a run's page names of each of its rows (`rows`, in the run's order) and the `_storage`
 * documents of the files they name, by id, as the run read them.
 */
interface Named {
  rows: Omit<SentRow, "row">[];
  stored: ReadonlyMap<string, StoredFile | null>;
  /** {@link Fingerprint}: each row's, in order, 8 bytes each. */
  prints: Uint8Array;
}

/** A file a row names, as the run read it: its id and its `_storage` document. */
type StoredFile = {
  storageId: GenericId<"_storage">;
  document: DocumentByName<SystemDataModel, "_storage">;
};

/**
 * A piece a tiling holds: its page, and the run that read it, what it names of its rows and its
 * result part, unless pending.
 */
type Piece =
  | { input: PageInput; run?: undefined }
  | { input: PageInput; run: Run; named: Named; part: Part };

/** What is left of a span past a run: where it starts, the rows it owes, and the pin it counts to. */
interface Rest {
  span: Span;
  rows: number | undefined;
  pin?: Boundary;
}

/** A piece of a tiling read by one run, ending at `endCursor`. */
interface Tiled {
  span: Span;
  run: Run;
  endCursor: string | null;
}

/** {@link Stateless}, {@link Watch} */
export class Page {
  /** {@link Line}: what a read holds back before a later open or piece. */
  static readonly #LATER: Partial<Usage> = Meter.plus(Meter.CALL, Meter.LINE);

  readonly mutation: RegisteredMutation<"public", { request: PageRequest }, Promise<null>>;

  constructor(private readonly installation: Installation) {
    this.mutation = mutationGeneric({
      args: { request: pageRequestValidator },
      returns: v.null(),
      handler: async (_ctx, { request }) => {
        currentRuntime(request.runtime);
        if (ReplicaId.decode(request.replicaId) === undefined)
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            "Replica ID must be a nonzero lowercase 32-hex value.",
          );
        return null;
      },
    });
  }

  /**
   * `pages` as one answer carries them: each refusal's data spends the budget the pages' rows do
   * ({@link Meter.oversize}), and one whose data would cross it is refused `limitExceeded` in its
   * place, with Convex's text for this function's result, so the answer always fits.
   */
  private static async carried(ctx: Reader, pages: PageResult[]): Promise<PageResult[]> {
    const meter = new Meter(ctx);
    let carried = 0;
    const out: PageResult[] = [];
    for (const page of pages) {
      if (!("refused" in page) || page.data === undefined) {
        out.push(page);
        continue;
      }
      const size = DocumentSize.value(page.data);
      const bytes = await meter.oversize(carried + size);
      if (bytes === undefined) {
        carried += size;
        out.push(page);
        continue;
      }
      const { name } = await ctx.meta.getFunctionMetadata();
      const { data: _dropped, ...refused } = page;
      out.push({
        ...refused,
        refused: Limit.result(name, bytes),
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
    // A page pinned at the range's end reads to it, whatever its count.
    const count = pin === null || typeof numItems !== "number" ? undefined : numItems;
    return await this.tile(ctx, span, count, pin ?? undefined);
  }

  /** Each piece's answer, its rows the device holds (`known`) named and not sent. */
  private async answers(
    ctx: Reader,
    pieces: ReadonlyArray<Piece>,
    known: ReadonlySet<string>,
  ): Promise<PageResult[]> {
    const results: PageResult[] = [];
    for (const piece of pieces) {
      results.push(
        piece.run === undefined
          ? { pending: true }
          : piece.run.refused !== undefined
            ? Page.refused(piece.run.refused)
            : await this.paged(ctx, piece, known),
      );
    }
    return results;
  }

  /** {@link Lean} */
  private async paged(
    ctx: Reader,
    piece: { run: Run; named: Named; part: Part },
    known: ReadonlySet<string>,
  ) {
    const { rows } = piece.run;
    const answer = await this.answer(ctx, piece, known);
    return {
      ...(answer.changes.length === rows.length
        ? {}
        : { members: rows.map(({ table, rowId }) => ({ table, rowId })) }),
      ...answer,
      ...Page.part(piece),
    };
  }

  /** {@link Lean}: the piece's result part, naming its rows only where they are not its items. */
  private static part(piece: { run: Run; part: Part }) {
    const { rows } = piece.run;
    const { resultRows, ...part } = piece.part;
    const items = record(piece.run.result)?.page;
    const held = (at: number) => {
      const item = Array.isArray(items) ? record(items[at]) : undefined;
      return resultRows[at]?.keys ?? (item === undefined ? undefined : Object.keys(item));
    };
    const keys = resultRows.some((row) => row.keys !== undefined) ? held(0) : undefined;
    const derived =
      resultRows.length === rows.length &&
      resultRows.every(
        (row, at) =>
          row.path === `/page/${at}` &&
          rows[at]?.table === row.table &&
          rows[at]?.rowId === row.rowId &&
          (keys === undefined || held(at)?.join("\u0000") === keys.join("\u0000")),
      );
    return {
      ...part,
      ...(derived ? (keys === undefined ? {} : { resultKeys: keys }) : { resultRows }),
    };
  }

  /** {@link Stateless}, {@link Withheld}: any throw but a typed refusal fails the query. */
  async read(ctx: Reader, request: OpenRequest | RerunRequest): Promise<Snapshot> {
    currentRuntime(request.runtime);
    const bounds = new Bounds(ctx, this.installation.component);
    await bounds.read();
    let pieces: Piece[];
    let pages: PageResult[];
    if (request.kind === "open") {
      try {
        pieces = await this.opened(ctx, request, bounds);
        pages = await this.answers(ctx, pieces, new Set());
      } catch (error) {
        const why = Page.failed(error);
        if (why === undefined) throw error;
        return why;
      }
    } else {
      const covered = Page.covered(await bounds.open(request));
      pieces = await this.tile(ctx, covered, request.rows, request.pin);
      pages = await this.answers(ctx, pieces, Page.known(request.known));
    }
    const spans = await Promise.all(pieces.map(async ({ input }) => await bounds.seal(input)));
    return { pages: await Page.carried(ctx, pages), spans };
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

  /** {@link Fingerprint}: the fingerprints `packed` holds, 8 bytes each, as hex. */
  private static known(packed: ArrayBuffer): Set<string> {
    const bytes = new Uint8Array(packed);
    if (bytes.length % 8 !== 0)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Embedded page fingerprints are 8 bytes each.",
      );
    const known = new Set<string>();
    for (let at = 0; at < bytes.length; at += 8) known.add(Hex.encode(bytes.subarray(at, at + 8)));
    return known;
  }

  /**
   * The pieces `span` is held in, one run of its handler each, at the call's one snapshot. A page's
   * run over an index spends no Convex `paginate` (`ProjectedQuery`), so the call runs one after
   * another until the span is tiled; what it cannot take is one pending page its watch splits, so
   * the device's re-run of it, on the split answer, goes on: the rest past a search, which spends
   * the call's one `paginate` (`MultiplePaginatedDatabaseQueries`), or past the run the call's
   * transaction no longer holds back as much as its largest run spent. A span whose end is pinned
   * runs to its end, as Convex runs a page with its `endCursor` again, a run returning the rows
   * its transaction can still take (`server/hosted.ts`, `rendered`) and the rest past its last row the
   * next piece; one
   * the device's count says holds more is read `PAGE_ROWS` at a time with the rows it counted. Any other span reads `rows` when a count of at most twice `PAGE_ROWS` bounds
   * it, else `PAGE_ROWS` (twice that with no count, to the range's end), never more than the device
   * asked for. A run that holds the row `pin` names before its last reads the span again to
   * exactly that row's count, and a pin no run can count to (the handler refuses to, or it stands
   * before the span) bounds nothing: the span is held by its count. Each row is read once, but for
   * a span read again to its end or to the pin's row, so a tiling costs what it covers.
   */
  private async tile(
    ctx: Reader,
    span: Span,
    rows: number | undefined,
    pin?: Boundary,
  ): Promise<Piece[]> {
    const pieces: Piece[] = [];
    const meter = new Meter(ctx);
    let most: Partial<Usage> = {};
    let next: Rest | undefined = { span, rows, pin };
    while (next !== undefined) {
      const before = await meter.used();
      const { tiled, rest, run } = await this.step(ctx, next.span, next.rows, next.pin);
      if (tiled !== undefined) {
        const part = resultPart(tiled.run.result, tiled.run.rows, tiled.run.minted);
        const named = await this.named(ctx, tiled.run.rows);
        pieces.push({
          input: this.piece(tiled.span, tiled.run, tiled.endCursor, next),
          run: tiled.run,
          named,
          part,
        });
      }
      most = Meter.most(most, before, await meter.used());
      if (
        rest !== undefined &&
        (run.journaled === true || !(await meter.reserve(Meter.plus(most, Page.#LATER))))
      ) {
        pieces.push({ input: this.pending(rest) });
        break;
      }
      next = rest;
    }
    return pieces;
  }

  /** One run over `span`: the piece it holds, if any, and the rest of the span past it. */
  private async step(
    ctx: Reader,
    span: Span,
    rows: number | undefined,
    pin: Boundary | undefined,
  ): Promise<{ tiled?: Tiled; rest?: Rest; run: Run }> {
    const asked = record(span.args.paginationOpts)?.numItems;
    const most = typeof asked === "number" ? asked : 2 * PAGE_ROWS;
    const size = Math.min(most, PAGE_ROWS);
    if (span.end !== undefined) {
      if (rows === undefined || rows <= 2 * PAGE_ROWS) {
        const run = await this.run(ctx, span, undefined);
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
      const at: Span = { ...span, end: undefined };
      const run = await this.run(ctx, at, size);
      if (run.refused !== undefined)
        return { tiled: { span, run, endCursor: span.end.endCursor }, run };
      const { paged, continueCursor } = run;
      if (
        paged === undefined ||
        continueCursor === null ||
        run.isDone ||
        Page.reaches(paged, span.end)
      ) {
        return { rest: { span: Page.ordered(span, run), rows: undefined }, run };
      }
      const rest = {
        ...span,
        cursor: continueCursor,
        order: paged.order,
        near: paged.edge ?? undefined,
      };
      return {
        tiled: { span: at, run, endCursor: continueCursor },
        rest: { span: rest, rows: rows - run.count },
        run,
      };
    }
    const numItems =
      pin !== undefined || (rows !== undefined && rows > 2 * PAGE_ROWS)
        ? size
        : Math.min(most, rows ?? 2 * PAGE_ROWS);
    const run = await this.run(ctx, span, numItems, pin);
    let pinned = pin;
    const { paged, continueCursor, measured } = run;
    if (pinned !== undefined) {
      if (measured === undefined || run.refused !== undefined) pinned = undefined;
      else if (measured.rows === 0) {
        // The piece before ends at the pin's row: what is left is the empty span to it, which the
        // next run reads as one piece ending where this one starts.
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

  /** `span` in the order a run of it read, or the one it already holds. */
  private static ordered(span: Span, run: Run): Span {
    return { ...span, order: run.paged?.order ?? span.order ?? "asc" };
  }

  /** Whether a run from inside a pinned span read to its end, or past it. */
  private static reaches(paged: NonNullable<Run["paged"]>, end: NonNullable<Span["end"]>): boolean {
    if (paged.edge === null) return true;
    const edge = new Uint8Array(paged.edge);
    const bound = new Uint8Array(end.edge ?? end.far);
    let order = edge.length - bound.length;
    for (let index = 0; index < Math.min(edge.length, bound.length); index += 1) {
      const byte = (edge[index] ?? 0) - (bound[index] ?? 0);
      if (byte !== 0) {
        order = byte;
        break;
      }
    }
    return paged.order === "asc" ? order >= 0 : order <= 0;
  }

  /**
   * A held page's span run again ({@link Watch}): every row's fingerprint, each row whose
   * fingerprint `known` does not hold, whole, and the part unless its digest is `result`; or that
   * it holds when its rows are those `known` names and its part is `result`.
   */
  async rows(ctx: Reader, request: RowsRequest): Promise<RowsAnswered> {
    const spanned = await this.spanned(ctx, request);
    if (!("piece" in spanned)) return spanned;
    const { piece, prints } = spanned;
    const known = Page.known(request.known);
    if (
      piece.part.resultHash === request.result &&
      piece.named.rows.length === known.size &&
      piece.named.rows.every(({ print }) => known.has(print))
    )
      return { holds: true };
    return {
      fingerprints: prints,
      ...(await this.answer(ctx, piece, known)),
      ...(piece.part.resultHash === request.result ? {} : Page.part(piece)),
    };
  }

  /** The span's one piece and its fingerprints, or why it answers none. */
  private async spanned(
    ctx: Reader,
    request: RowsRequest,
  ): Promise<
    | { piece: { run: Run; named: Named; part: Part }; prints: ArrayBuffer }
    | Exclude<RowsAnswered, { fingerprints: ArrayBuffer }>
  > {
    currentRuntime(request.runtime);
    const covered = Page.covered(await new Bounds(ctx, this.installation.component).open(request));
    const pieces = await this.tile(ctx, covered, request.rows, request.pin);
    const [only] = pieces;
    if (pieces.length !== 1 || only?.run === undefined) return { split: true };
    const { run, named, part } = only;
    if (run.refused !== undefined) return Page.refused(run.refused);
    if (request.owed === true) return { split: true };
    if (run.continueCursor !== request.endCursor && request.endCursor !== null)
      return { split: true };
    return { piece: { run, named, part }, prints: named.prints.slice().buffer };
  }

  /** The span a held page covers. */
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

  /** A refused page's answer fields. */
  private static refused({ message, ...typed }: Refused) {
    return { refused: message, ...typed };
  }

  /**
   * Runs the page's query over `span`, asking `numItems` rows unless the span is pinned, and
   * counting its rows up to `measure` when one is named.
   */
  private async run(
    ctx: Reader,
    span: Span,
    numItems: number | undefined,
    measure?: Boundary,
  ): Promise<Run> {
    // A query the deployment does not place as a replicated one (a deployment older or newer than
    // its device's bundle) refuses its page as a run that threw would, so the call answers.
    const missing = unplaced(this.installation.manifest, span.query, "query");
    if (missing !== undefined)
      return {
        span,
        numItems,
        result: null,
        rows: [],
        paged: undefined,
        count: 0,
        continueCursor: null,
        isDone: true,
        refused: missing,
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
    const { rows, reads, refused, start, measured, journaled, minted, ...ran } =
      await invokeQueryCapture(
        ctx,
        this.installation.component,
        span.query,
        args,
        await new Meter(ctx).residual(Meter.CALL),
        true,
        span.boundary,
        measure,
      );
    const answered = record(ran.result);
    const continueCursor =
      typeof answered?.continueCursor === "string" ? answered.continueCursor : null;
    const isDone = answered?.isDone !== false;
    let paged: Run["paged"];
    let count = 0;
    // A pinned run that stopped at its last row covers up to it, as an unpinned one does.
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
    return {
      span,
      numItems,
      result: ran.result,
      rows,
      paged,
      count,
      continueCursor,
      isDone,
      ...(refused === undefined ? {} : { refused }),
      ...(start === undefined ? {} : { start }),
      ...(measured === undefined ? {} : { measured }),
      ...(journaled === undefined ? {} : { journaled }),
      ...(minted === undefined ? {} : { minted }),
    };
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

  /** The rest of a tiling past the runs its call took: held dirty, with nothing read yet. */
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

  /** {@link Fingerprint} */
  private async answer(
    ctx: Reader,
    { run, named }: { run: Run; named: Named },
    known: ReadonlySet<string>,
  ) {
    const sent = run.rows.flatMap((row, index) => {
      const held = named.rows[index];
      return held !== undefined && !known.has(held.print) ? [{ row, ...held }] : [];
    });
    const fields = sent.flatMap(({ row }) =>
      row.mergeFields.map((field) => Lineage.ref(row.table, row.rowId, field)),
    );
    const identity = await Identities.of(ctx);
    const caps =
      fields.length === 0
        ? []
        : await ctx.runQuery(this.installation.component.fields.caps, {
            ...(identity === undefined ? {} : { identity }),
            fields,
          });
    let at = 0;
    return {
      changes: sent.map(({ row, files }) => {
        const { _id: _named, ...body } = record(row.fields) ?? {};
        const held = row.mergeFields.flatMap((field) => {
          const cap = caps[at++];
          return cap === undefined ? [] : [{ field, cap }];
        });
        return {
          table: row.table,
          rowId: row.rowId,
          fields: body,
          ...(files.length === 0 ? {} : { files }),
          ...(held.length === 0 ? {} : { caps: held }),
        };
      }),
      files: await this.files(ctx, sent, named.stored),
    };
  }

  private async named(ctx: Reader, rows: readonly QueryRow[]): Promise<Named> {
    const stored = new Map<string, StoredFile | null>();
    const named = [];
    const prints = new Uint8Array(rows.length * 8);
    for (const [at, row] of rows.entries()) {
      const ids = new Set<string>();
      for (const reference of this.installation.walks.get(row.table)?.references(row.fields) ?? [])
        if (reference.tables.includes("_storage")) ids.add(reference.id);
      const files = [];
      for (const id of [...ids].sort()) {
        const storageId = ctx.db.system.normalizeId("_storage", id);
        if (storageId === null) continue;
        if (!stored.has(id)) {
          const document = await ctx.db.system.get("_storage", storageId);
          stored.set(id, document === null ? null : { storageId, document });
        }
        files.push(id);
      }
      const digests = files.map((id): [string, string | null] => {
        const file = stored.get(id) ?? null;
        return [id, file === null ? null : Page.sha256(file)];
      });
      const print = fingerprint(row.table, row.rowId, hashDocument(row.fields), [], digests);
      prints.set(print, at * 8);
      named.push({ print: Hex.encode(print), files });
    }
    return { rows: named, stored, prints };
  }

  /**
   * Each file the rows `sent` name, as the deployment holds it: whole with its URL, or `null`
   * once it holds no such file, which takes it off every device holding it. A row discloses the
   * files it names: the device holds a file only while a row a page it holds names it.
   */
  private async files(
    ctx: Reader,
    sent: readonly Omit<SentRow, "row">[],
    stored: ReadonlyMap<string, StoredFile | null>,
  ) {
    const files = [];
    for (const id of [...new Set(sent.flatMap((row) => row.files))].sort()) {
      const held = stored.get(id) ?? null;
      const url = held === null ? null : await ctx.storage.getUrl(held.storageId);
      files.push({
        storageId: id,
        file:
          held === null || url === null
            ? null
            : {
                sha256: Page.sha256(held),
                size: held.document.size,
                // Convex answers `null` for a file stored with no content type.
                ...(typeof held.document.contentType === "string"
                  ? { contentType: held.document.contentType }
                  : {}),
                creationTime: Math.floor(held.document._creationTime),
                url,
              },
      });
    }
    return files;
  }

  /** A `_storage` document carries its digest base64; the device keeps it hex. */
  private static sha256(held: StoredFile): string {
    return Hex.encode(unbase64(held.document.sha256));
  }
}
