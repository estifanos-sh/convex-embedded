import { ConvexError, v, type GenericId, type Infer } from "convex/values";
import { EMBEDDED_ERROR_CODES, hostedError } from "../lib/error";
import {
  mutationGeneric,
  type DocumentByName,
  type GenericQueryCtx,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
  type SystemDataModel,
} from "convex/server";

import { Meter } from "../component/meter";
import {
  type Pin,
  type PinAnswer,
  pinAnswerValidator,
  pinValidator,
} from "../component/sequenced/answers";
import type { Usage } from "../lib/limit";
import { ReplicaId } from "../component/replicas";
import { boundaryValidator, pageInputValidator, type PageInput } from "../component/pages";
import { currentRuntime } from "../contract/wire";
import { WIRE_PAGE_ROWS } from "../contract/generated";
import { fingerprint, hashDocument, hashValue } from "../lib/hash";
import { Domain } from "../lib/domain";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import { Block } from "../lib/block";
import { Writer as Codec } from "../lib/writer";
import { WRITER, Writer } from "../sequence/id";
import { Heads, type Opened } from "./heads";
import { record } from "../lib/record";
import { unbase64 } from "../lib/base64";
import { Hex } from "../lib/digest";
import { memberKey } from "./capture";
import type { Installation } from "./installation";
import {
  completeQueryRows,
  invokeQueryCapture,
  pageRowsValidator,
  resultPart,
  resultPartValidator,
  rowManifest,
  type Boundary,
  type Measured,
  type QueryRow,
  type Refused,
  type SentRow,
  type Start,
  unplaced,
  wireManifests,
} from "./query";
import { runtimeRequestValidator } from "./batch";
import { Identities } from "./identities";
import type { Carried } from "../../../../docs/spec/fields/feeds.yaml";
import type { Logs } from "../../../../docs/spec/sync/hosted.yaml";
import type { Outlined, Returned } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Line } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Unread } from "../schema/disclosure";
import type {
  Caller,
  Cut,
  Fingerprint,
  Hold,
  Lean,
  Owed,
  Predicted,
  Together,
  Watch,
} from "../../../../docs/spec/sync/pages.yaml";

/** Rows per page: a page, opened or re-run, past twice this splits into pieces of this. */
export const PAGE_ROWS = WIRE_PAGE_ROWS;
const scope = { replicaId: v.string(), era: v.number(), runtime: runtimeRequestValidator };

/** One query's first page, or a later page of it, that an open reads. */
const openingValidator = v.object({
  functionName: v.string(),
  args: v.any(),
  after: v.optional(
    v.object({
      edge: pageInputValidator.fields.edge,
      order: pageInputValidator.fields.order,
      built: pageInputValidator.fields.built,
      returned: pageInputValidator.fields.returned,
      outlined: pageInputValidator.fields.outlined,
    }),
  ),
  predicted: v.optional(
    v.object({
      built: pageInputValidator.fields.built,
      returned: pageInputValidator.fields.returned,
      outlined: pageInputValidator.fields.outlined,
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

/**
 * Every page a replica opens at once, read at one snapshot in order, as many as the transaction
 * holds back as much as the largest one spent, the first always ({@link Together}, {@link Cut}).
 */
export const openValidator = v.object({
  kind: v.literal("open"),
  ...scope,
  opens: v.array(openingValidator),
});

const { dirty: _dirty, ...spanFields } = pageInputValidator.fields;

/** A held page run again over the span the device holds it at ({@link Watch}). */
export const rerunValidator = v.object({
  kind: v.literal("rerun"),
  ...scope,
  pageId: v.string(),
  ...spanFields,
  /** {@link Fingerprint}: the rows the device holds of the page, 8 bytes each, whose bodies stay. */
  known: v.bytes(),
});

const registrationValidator = v.object({
  scope: v.object({
    identity: v.optional(v.string()),
    replicaId: v.string(),
    era: v.number(),
  }),
  /** One group an open or a re-run: closed, refused by the read itself, or its pages. */
  groups: v.array(
    v.union(
      v.object({ closed: v.string() }),
      v.object({ refused: v.string(), code: v.string(), refusal: v.optional(v.string()) }),
      v.object({
        replaces: v.optional(v.string()),
        pages: v.array(pageInputValidator),
      }),
    ),
  ),
});

const pageRequestValidator = v.union(
  /**
   * Holds the pages a read answered at its snapshot: page records only, so the registration reads
   * nothing a writer writes, and the first pins of the read's fresh fields.
   */
  v.object({
    kind: v.literal("hold"),
    ...scope,
    registration: registrationValidator,
    pins: v.array(pinValidator),
  }),
  /** Closes `pageIds` in order, as many as the transaction holds room for, and answers those. */
  v.object({ kind: v.literal("close"), ...scope, pageIds: v.array(v.string()) }),
  /** Releases every page of the replica named, as a cleared store's leftover. */
  v.object({ kind: v.literal("remove"), ...scope }),
);

/**
 * A replica whose era is not the deployment's holds no page there: it is answered the era, and
 * opens its pages again at it.
 */
export const eraValidator = v.object({ kind: v.literal("era"), era: v.number() });

const rowValidator = v.object({ table: v.string(), rowId: v.string() });

const closedValidator = v.object({ pageId: v.string(), closed: v.literal(true) });

/**
 * The handler threw: the page holds no rows, and what it read before the throw stays held. An
 * Embedded error keeps its `code` and `refusal`, an application's `ConvexError` its `data` as
 * Convex JSON text, and `refused` its text.
 */
const refusedValidator = v.object({
  pageId: v.string(),
  refused: v.string(),
  code: v.optional(v.string()),
  refusal: v.optional(v.string()),
  data: v.optional(v.string()),
});

/** An open's or a re-run's page: every row it holds is a member, and its result goes whole. */
export const pageResultValidator = v.union(
  v.object({ pageId: v.string(), pending: v.literal(true) }),
  v.object({
    pageId: v.string(),
    /** {@link Lean} */
    members: v.optional(v.array(rowValidator)),
    ...pageRowsValidator.fields,
    ...resultPartValidator.fields,
  }),
  closedValidator,
  refusedValidator,
);

/** A held page's span ({@link Watch}, {@link Owed}). */
export const spanRequestValidator = v.object({
  kind: v.literal("span"),
  runtime: runtimeRequestValidator,
  era: v.number(),
  ...spanFields,
  owed: v.optional(v.literal(true)),
});

/** {@link Watch}: the span's rows the device does not hold, and its part unless it is `result`. */
export const rowsRequestValidator = v.object({
  ...spanRequestValidator.fields,
  kind: v.literal("rows"),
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

/** A span's answer: its rows' fingerprints and its part's digest, `split`, or its refusal. */
export const spannedValidator = v.union(
  v.object({ ...printed, resultHash: v.string() }),
  splitValidator,
  spanRefusedValidator,
  eraValidator,
);

/** {@link Carried} */
const carriedValidator = { opened: v.optional(v.bytes()) };

/**
 * A `rows` answer, read at its own snapshot: every row's fingerprint, the rows the device does
 * not hold, whole, and the part when its digest moved.
 */
export const rowsAnsweredValidator = v.union(
  v.object({
    ...printed,
    ...pageRowsValidator.fields,
    ...resultPartValidator.fields,
    ...carriedValidator,
  }),
  v.object({ ...printed, ...pageRowsValidator.fields, ...carriedValidator }),
  splitValidator,
  spanRefusedValidator,
  eraValidator,
);

type SpanRequest = Infer<typeof spanRequestValidator>;
type RowsRequest = Infer<typeof rowsRequestValidator>;
type Spanned = Infer<typeof spannedValidator>;
type RowsAnswered = Infer<typeof rowsAnsweredValidator>;
type PageRequest = Infer<typeof pageRequestValidator>;
type OpenRequest = Infer<typeof openValidator>;
type Opening = Infer<typeof openingValidator>;
type RerunRequest = Infer<typeof rerunValidator>;
type Registration = Infer<typeof registrationValidator>;
/** A registration group as the read answers it. */
type Group =
  | { closed: string }
  | { refused: string; code: string; refusal?: string }
  | { replaces?: string; pages: PageInput[] };
type Read =
  | Exclude<Group, { pages: PageInput[] }>
  | { replaces?: string; pages: PageInput[]; pieces: readonly Piece[] };
type PageResult = Infer<typeof pageResultValidator>;
/**
 * One page a hold registered, in its read's order: its id, that it closed since the read, or the
 * refusal its read answered.
 */
const heldValidator = v.union(
  v.object({ pageId: v.string() }),
  v.object({ pageId: v.string(), closed: v.literal(true) }),
  v.object({
    pageId: v.string(),
    refused: v.string(),
    code: v.string(),
    refusal: v.optional(v.string()),
  }),
);

/**
 * What a watching replica's read answers: its pages' rows at the snapshot, before any is held,
 * and the registration `embedded:page` holds them by.
 */
export const readValidator = v.object({
  pages: v.array(pageResultValidator),
  registration: registrationValidator,
  /** {@link Carried} */
  opened: v.optional(v.bytes()),
});

type Held = Infer<typeof heldValidator>;
type Snapshot = Infer<typeof readValidator> | Infer<typeof eraValidator>;
type Answered =
  | { pages: PageResult[] }
  | { held: Held[]; pinned: PinAnswer[] }
  | Infer<typeof eraValidator>;
type Ctx = GenericMutationCtx<GenericDataModel>;
type Reader = GenericQueryCtx<GenericDataModel>;
type SpanCovered = Pick<
  PageInput,
  | "query"
  | "args"
  | "cursor"
  | "endCursor"
  | "order"
  | "lo"
  | "hi"
  | "edge"
  | "boundary"
  | "built"
  | "returned"
  | "outlined"
>;
type Scope = { identity?: string; replicaId: string; era: number };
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
  /** The collaborative fields its last run read, which a run builds before its handler reads. */
  built?: readonly string[];
  returned?: readonly string[];
  outlined?: readonly string[];
  /** {@link Returned} */
  predicted?: true;
  /** {@link Logs} */
  tag?: string;
  /** {@link Caller} */
  unsealed?: true;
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
  /** {@link Returned} */
  unread?: Unread[];
  returned?: string[];
  outlined?: string[];
  /** The handler's error, when it threw. */
  refused?: Refused;
  /** Where the span's boundary resolved to, when the run resolved one. */
  start?: Start;
  /** Its rows up to the boundary it measured, when it measured one. */
  measured?: Measured;
  /** It spent its call's one Convex `paginate` (`Capture.journaled`). */
  journaled?: true;
}

/** A run's result as a page part (`resultPart`). */
type Part = ReturnType<typeof resultPart>;

/**
 * What a run's page names of each of its rows (`rows`, in the run's order) and the `_storage`
 * documents of the files they name, by id, as the run read them.
 */
interface Named {
  rows: (Omit<SentRow, "row"> & { digests: [string, string | null][] })[];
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

/**
 * The pages a replica holds: `read` (through `embedded:pull`) runs an open or a re-run of one
 * page at the query's snapshot, tiling it into pieces of at most twice `PAGE_ROWS` rows, one run
 * of its handler each, and leaving what the call cannot take as one pending page its device
 * re-runs; the `embedded:page` mutation `hold`s what a read answered and `close`s a page; and
 * `span` answers a held page's rows' fingerprints as they read now, which Convex runs again
 * whenever what it read changes, and `rows` the rows of it a device does not hold ({@link Watch}).
 */
export class Page {
  /** {@link Line}: what a read holds back before a later open or piece. */
  static readonly #LATER: Partial<Usage> = Meter.plus(Meter.CALL, Meter.LINE);

  readonly mutation: RegisteredMutation<"public", { request: PageRequest }, Promise<Answered>>;

  constructor(private readonly installation: Installation) {
    this.mutation = mutationGeneric({
      args: { request: pageRequestValidator },
      returns: v.union(
        v.object({ pages: v.array(pageResultValidator) }),
        v.object({ held: v.array(heldValidator), pinned: v.array(pinAnswerValidator) }),
        eraValidator,
      ),
      handler: async (ctx, { request }) => await this.serve(ctx, request),
    });
  }

  /** The replica a request names, under the caller's identity, its runtime checked current. */
  private static async scope(
    ctx: Reader,
    request: { replicaId: string; era: number; runtime: PageRequest["runtime"] },
  ): Promise<Scope> {
    if (ReplicaId.decode(request.replicaId) === undefined) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Replica ID must be a nonzero lowercase 32-hex value.",
      );
    }
    currentRuntime(request.runtime);
    const identity = await Identities.of(ctx);
    return {
      ...(identity === undefined ? {} : { identity }),
      replicaId: request.replicaId,
      era: request.era,
    };
  }

  private async serve(ctx: Ctx, request: PageRequest): Promise<Answered> {
    const scope = await Page.scope(ctx, request);
    const { rows } = this.installation.component;
    if (request.kind === "remove") {
      const { era: _any, ...replica } = scope;
      await ctx.runMutation(rows.remove, {
        ...replica,
        ...(await this.installation.search.handed()),
      });
      return { pages: [] };
    }
    if (request.kind === "close") {
      const { era, closed } = await ctx.runMutation(rows.close, {
        ...scope,
        pageIds: request.pageIds,
      });
      if (era !== request.era) return { kind: "era", era };
      return { pages: closed.map((pageId) => ({ pageId, closed: true as const })) };
    }
    return await this.hold(ctx, scope, request.registration, request.pins);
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

  /** The pieces an open tiles its page into, read at `ctx`'s snapshot ({@link Predicted}). */
  private async opened(ctx: Reader, request: Opening, carry: ArrayBuffer | undefined, tag: string) {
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
    const before = cursor === null ? undefined : request.after;
    const near = before?.edge ?? undefined;
    const order = before?.order;
    const known = before ?? request.predicted;
    const learned: Pick<Span, "built" | "returned" | "outlined" | "predicted"> =
      known === undefined
        ? {}
        : {
            ...(known.built === undefined ? {} : { built: known.built }),
            ...(known.returned === undefined ? {} : { returned: known.returned }),
            ...(known.outlined === undefined ? {} : { outlined: known.outlined }),
            predicted: true,
          };
    const boundary = cursor === null ? request.boundary : undefined;
    const span: Span = {
      query: request.functionName,
      args,
      cursor,
      order,
      near,
      end: undefined,
      ...(boundary === undefined ? {} : { boundary }),
      ...learned,
      tag,
    };
    const pin = typeof numItems === "number" ? request.end : undefined;
    // A page pinned at the range's end reads to it, whatever its count.
    const count = pin === null || typeof numItems !== "number" ? undefined : numItems;
    return await this.tile(ctx, span, count, pin ?? undefined, carry);
  }

  /** Each piece's answer, its rows the device holds (`known`) named and not sent. */
  private async answers(
    ctx: Reader,
    runtime: PageRequest["runtime"],
    pieces: ReadonlyArray<Piece>,
    known: ReadonlySet<string>,
  ): Promise<PageResult[]> {
    const results: PageResult[] = [];
    for (const piece of pieces) {
      results.push(
        piece.run === undefined
          ? { pageId: "", pending: true }
          : piece.run.refused !== undefined
            ? { pageId: "", ...Page.refused(piece.run.refused) }
            : { pageId: "", ...(await this.paged(ctx, runtime, piece, known)) },
      );
    }
    return results;
  }

  /** {@link Lean} */
  private async paged(
    ctx: Reader,
    runtime: PageRequest["runtime"],
    piece: { run: Run; named: Named; part: Part },
    known: ReadonlySet<string>,
  ) {
    const { rows } = piece.run;
    const answer = await this.answer(ctx, runtime, piece, known);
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

  /**
   * An open or re-run a watching replica reads at the query's snapshot: each piece's answer and
   * the registration `embedded:page` then holds, which names the pieces in order. It writes
   * nothing, so it never races a writer of what it reads, and the pages' watches, which start
   * once they are held, take up every write past the snapshot.
   */
  async read(ctx: Reader, request: OpenRequest | RerunRequest): Promise<Snapshot> {
    const scope = await Page.scope(ctx, request);
    const { rows } = this.installation.component;
    const carry = Writer.replica(scope.replicaId).bytes.slice().buffer;
    if (request.kind === "open") {
      const { groups, pages } = await this.opens(ctx, request.runtime, request.opens, carry);
      const answer = await this.answered(ctx, scope, groups, pages);
      const opened = Page.opened(answer, Page.carry(groups));
      return { ...answer, ...(opened === undefined ? {} : { opened }) };
    }
    const {
      era,
      pages: [page],
    } = await ctx.runQuery(rows.read, { ...scope, pageIds: [request.pageId] });
    if (era !== request.era) return { kind: "era", era };
    if (page === null || page === undefined)
      return await this.answered(
        ctx,
        scope,
        [{ closed: request.pageId }],
        [{ pageId: request.pageId, closed: true }],
      );
    const pieces = await this.tile(ctx, Page.covered(request), request.rows, request.pin);
    const answered = await this.answers(ctx, request.runtime, pieces, Page.known(request.known));
    const groups = [{ replaces: page._id, pages: Page.registered(pieces), pieces }];
    const answer = await this.answered(ctx, scope, groups, answered);
    const opened = Page.opened(answer, Page.carry(groups));
    return { ...answer, ...(opened === undefined ? {} : { opened }) };
  }

  /**
   * The pages `request`'s opens read at the query's snapshot, in order: the opens a read leaves
   * past its transaction's limits, or past the one Convex `paginate` a search spent, are answered
   * by no group: the replica asks for them in its next read, where the first open has the whole
   * budget. Only the first can be refused `limitExceeded`, as a lone call is; a later one whose run
   * crossed a limit may have met only what the opens before it spent. A typed Embedded refusal of
   * an open is that open's alone; any other throw fails the query as a lone Convex call does when
   * it is the first open, and defers a later one.
   */
  private async opens(
    ctx: Reader,
    runtime: PageRequest["runtime"],
    openings: readonly Opening[],
    carry: ArrayBuffer,
  ): Promise<{ groups: Read[]; pages: PageResult[] }> {
    const groups: Read[] = [];
    const pages: PageResult[] = [];
    const meter = new Meter(ctx);
    let most: Partial<Usage> = {};
    for (const [index, opening] of openings.entries()) {
      if (index > 0 && !(await meter.reserve(Meter.plus(most, Page.#LATER)))) break;
      const before = await meter.used();
      let pieces: Piece[];
      let answered: PageResult[];
      try {
        pieces = await this.opened(ctx, opening, carry, String(index));
        answered = await this.answers(ctx, runtime, pieces, new Set());
      } catch (error) {
        const why = Page.failed(error);
        if (why === undefined) {
          if (index > 0) break;
          throw error;
        }
        if (index > 0 && why.refusal === "limitExceeded") break;
        const refused: PageResult = { pageId: "", ...why };
        groups.push(why);
        pages.push(refused);
        most = Meter.most(most, before, await meter.used());
        continue;
      }
      if (index > 0 && pieces.some((piece) => piece.run?.refused?.refusal === "limitExceeded"))
        break;
      const group = { pages: Page.registered(pieces), pieces };
      groups.push(group);
      pages.push(...answered);
      most = Meter.most(most, before, await meter.used());
      if (pieces.some((piece) => piece.run?.journaled === true)) break;
    }
    return { groups, pages };
  }

  private async answered(
    ctx: Reader,
    scope: Scope,
    groups: readonly Read[],
    pages: PageResult[],
  ): Promise<Omit<Infer<typeof readValidator>, "opened">> {
    const sent = groups.map((group) =>
      "closed" in group || "refused" in group
        ? group
        : {
            ...(group.replaces === undefined ? {} : { replaces: group.replaces }),
            pages: group.pages,
          },
    );
    return { pages: await Page.carried(ctx, pages), registration: { scope, groups: sent } };
  }

  /** {@link Carried} */
  private static carry(groups: readonly Read[]): Map<string, { seq: number; opened: Opened }> {
    const carried = new Map<string, { seq: number; opened: Opened }>();
    for (const group of groups)
      if ("pieces" in group)
        for (const { run } of group.pieces)
          for (const row of run?.rows ?? [])
            for (const { field, seq, opened } of row.opened ?? [])
              carried.set(Page.#field(row.table, row.rowId, field), { seq, opened });
    return carried;
  }

  static #field(this: void, table: string, rowId: string, field: string): string {
    return `${memberKey(table, rowId)}\u0000${field}`;
  }

  /** {@link Carried}: an open's or re-run's carried snapshots. */
  private static opened(
    answer: Omit<Infer<typeof readValidator>, "opened">,
    carried: ReadonlyMap<string, { seq: number; opened: Opened }>,
  ): ArrayBuffer | undefined {
    return Page.whole(
      answer.pages.flatMap((page) => ("changes" in page ? page.changes : [])),
      DocumentSize.value({ ...answer, opened: new ArrayBuffer(0) }),
      carried,
    );
  }

  /** {@link Carried}: `count(n) count(place)* u64(size) block`. */
  private static whole(
    changes: readonly Infer<typeof pageRowsValidator>["changes"][number][],
    bytes: number,
    carried: ReadonlyMap<string, { seq: number; opened: Opened }>,
  ): ArrayBuffer | undefined {
    if (carried.size === 0) return undefined;
    const places: number[] = [];
    const raw = new Codec(1024);
    const left = LIMITS.functionResultBytes - bytes;
    const seen = new Set<string>();
    const manifests = changes.flatMap(({ table, rowId, merge }) =>
      (merge ?? []).map(({ field, seq, cap }) => ({
        key: Page.#field(table, rowId, field),
        seq: cap === undefined ? undefined : seq,
      })),
    );
    let named = 0;
    let size = 0;
    for (const [at, { key, seq }] of manifests.entries()) {
      const found = carried.get(key);
      if (seq === undefined || seq === 0 || found?.seq !== seq || seen.has(key)) continue;
      const header = named + Codec.width(at) + Codec.width(places.length + 1);
      const grown = size + found.opened.byteLength;
      if (header + Codec.width(grown) + Block.bound(grown) > left) break;
      seen.add(key);
      places.push(at);
      named += Codec.width(at);
      size = grown;
      raw.raw(new Uint8Array(found.opened));
    }
    if (places.length === 0) return undefined;
    const snapshots = raw.finish();
    return Codec.encode((out) => {
      out.count(places.length);
      for (const at of places) out.count(at);
      out.count(snapshots.length);
      out.raw(Block.encode(snapshots));
    }).slice().buffer;
  }

  /**
   * An open's failure as its group's refusal: an Embedded error keeps its code, refusal and text.
   * Any other throw is no refusal.
   */
  private static failed(
    error: unknown,
  ): { refused: string; code: string; refusal?: string } | undefined {
    const data = error instanceof ConvexError ? record(error.data) : undefined;
    const code = data?.code;
    if (typeof code !== "string" || !Object.hasOwn(EMBEDDED_ERROR_CODES, code)) return undefined;
    return {
      refused: typeof data?.message === "string" ? data.message : "Server Error",
      code,
      ...(typeof data?.refusal === "string" ? { refusal: data.refusal } : {}),
    };
  }

  /** What a hold redeems once: the group at its place in its registration, under `scope`. */
  private static digest(scope: Scope, index: number, group: Group): string {
    return hashValue(Domain.VALUE, { scope, index, group });
  }

  /** Each piece as the read registers it: its record, and no holder. */
  private static registered(pieces: ReadonlyArray<Piece>): PageInput[] {
    return pieces.map((piece) => piece.input);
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

  /** {@link Hold} */
  private async hold(
    ctx: Ctx,
    scope: Scope,
    registration: Registration,
    pins: Pin[],
  ): Promise<Answered> {
    const read = registration.scope;
    if (
      read.replicaId !== scope.replicaId ||
      read.era !== scope.era ||
      read.identity !== scope.identity
    ) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "An embedded page registration was read under another replica, era or identity.",
      );
    }
    const groups = [];
    for (const [index, group] of registration.groups.entries()) {
      if ("closed" in group || "refused" in group) continue;
      groups.push({
        digest: Page.digest(read, index, group),
        ...(group.replaces === undefined ? {} : { replaces: group.replaces }),
        pages: group.pages,
      });
    }
    const answered = await ctx.runMutation(this.installation.component.rows.hold, {
      ...scope,
      groups,
      pins,
    });
    if (answered.era !== scope.era) return { kind: "era", era: answered.era };
    const held: Held[] = [];
    let at = 0;
    for (const group of registration.groups) {
      if ("closed" in group) {
        held.push({ pageId: group.closed, closed: true });
        continue;
      }
      if ("refused" in group) {
        held.push({
          pageId: "",
          refused: group.refused,
          code: group.code,
          ...(group.refusal === undefined ? {} : { refusal: group.refusal }),
        });
        continue;
      }
      const answer = answered.groups[at];
      at += 1;
      const pageId = group.replaces ?? "";
      for (const [offset] of group.pages.entries())
        held.push(
          answer === "closed" || answer?.[offset] === undefined
            ? { pageId, closed: true }
            : { pageId: answer[offset] },
        );
    }
    return { held, pinned: answered.pinned };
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
    carry?: ArrayBuffer,
  ): Promise<Piece[]> {
    const pieces: Piece[] = [];
    const meter = new Meter(ctx);
    let most: Partial<Usage> = {};
    let next: Rest | undefined = { span, rows, pin };
    while (next !== undefined) {
      const before = await meter.used();
      const { tiled, rest, run } = await this.step(ctx, next.span, next.rows, next.pin, carry);
      if (tiled !== undefined) {
        const part = resultPart(tiled.run.result, tiled.run.rows, tiled.run.unread);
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
        pieces.push({ input: this.pending(Page.learned(rest, run)) });
        break;
      }
      next = rest === undefined ? undefined : Page.learned(rest, run);
    }
    return pieces;
  }

  /** One run over `span`: the piece it holds, if any, and the rest of the span past it. */
  private async step(
    ctx: Reader,
    span: Span,
    rows: number | undefined,
    pin: Boundary | undefined,
    carry: ArrayBuffer | undefined,
  ): Promise<{ tiled?: Tiled; rest?: Rest; run: Run }> {
    const asked = record(span.args.paginationOpts)?.numItems;
    const most = typeof asked === "number" ? asked : 2 * PAGE_ROWS;
    const size = Math.min(most, PAGE_ROWS);
    if (span.end !== undefined) {
      if (rows === undefined || rows <= 2 * PAGE_ROWS) {
        const run = await this.run(ctx, span, undefined, { carry });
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
      const run = await this.run(ctx, at, size, { carry });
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
    const run = await this.run(ctx, span, numItems, { measure: pin, carry });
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

  /**
   * `rest` building the collaborative fields `run`, its predecessor over the same query, read:
   * a run that reads another goes again with it built (`Disclosure`), so this only spares a
   * render of fields no run of the span reads.
   */
  private static learned(rest: Rest, run: Run): Rest {
    if (run.refused !== undefined || run.rows.length === 0) return rest;
    const { predicted: _predicted, ...span } = rest.span;
    return {
      ...rest,
      span: {
        ...span,
        built: Page.built(run),
        returned: Page.returned(run),
        outlined: Page.outlined(run),
      },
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
   * A held page's span as it reads now ({@link Watch}): its rows' fingerprints and its part's
   * digest, or `split`, or its refusal, rendered unsealed ({@link Caller}). It reads no record a
   * device writes.
   */
  async span(ctx: Reader, request: SpanRequest): Promise<Spanned> {
    const spanned = await this.spanned(ctx, request, true);
    return "piece" in spanned
      ? { fingerprints: spanned.prints, resultHash: spanned.piece.part.resultHash }
      : spanned;
  }

  /**
   * A held page's span run again sealed ({@link Watch}): every row's fingerprint, each row whose
   * fingerprint `known` does not hold, whole, and the part unless its digest is `result`.
   */
  async rows(ctx: Reader, request: RowsRequest): Promise<RowsAnswered> {
    const spanned = await this.spanned(ctx, request, false);
    if (!("piece" in spanned)) return spanned;
    const { piece, prints } = spanned;
    const known = Page.known(request.known);
    const answer = {
      fingerprints: prints,
      ...(await this.answer(ctx, request.runtime, piece, known)),
      ...(piece.part.resultHash === request.result ? {} : Page.part(piece)),
    };
    const opened = Page.whole(
      answer.changes,
      DocumentSize.value({ ...answer, opened: new ArrayBuffer(0) }),
      await this.started(ctx, piece, known),
    );
    return { ...answer, ...(opened === undefined ? {} : { opened }) };
  }

  /** {@link Carried} */
  private async started(
    ctx: Reader,
    { run, named }: { run: Run; named: Named },
    known: ReadonlySet<string>,
  ): Promise<Map<string, { seq: number; opened: Opened }>> {
    const asked = new Map<string, { rowId: string; fields: string[]; lineage: string }[]>();
    for (const [index, row] of run.rows.entries()) {
      const held = named.rows[index];
      if (held === undefined || known.has(held.print)) continue;
      const wired = wireManifests(row, held.merge);
      const fields = held.merge.flatMap(({ field, seq, cap }, at) =>
        seq !== undefined &&
        seq > 0 &&
        cap !== undefined &&
        known.has(
          Hex.encode(
            fingerprint(
              row.table,
              row.rowId,
              held.plainHash,
              wired.map((manifest, other) => (other === at ? { ...manifest, seq: 0 } : manifest)),
              held.digests,
            ),
          ),
        )
          ? [field]
          : [],
      );
      if (fields.length === 0) continue;
      const rows = asked.get(row.table) ?? [];
      rows.push({ rowId: row.rowId, fields, lineage: row.sync?.lineage ?? row.rowId });
      asked.set(row.table, rows);
    }
    const heads = new Heads(ctx, this.installation, Page.#nobody.bytes.slice().buffer);
    const carried = new Map<string, { seq: number; opened: Opened }>();
    for (const [table, rows] of asked) {
      const read = await heads.opened(table, rows);
      for (const { rowId, fields } of rows)
        for (const { field, seq, opened } of read.get(rowId)?.fields ?? [])
          if (seq !== undefined && opened !== undefined && fields.includes(field))
            carried.set(Page.#field(table, rowId, field), { seq, opened });
    }
    return carried;
  }

  static readonly #nobody = new Writer(new Uint8Array(WRITER));

  /** The span's one piece and its fingerprints, or why it answers none. */
  private async spanned(
    ctx: Reader,
    request: SpanRequest | RowsRequest,
    unsealed: boolean,
  ): Promise<
    | { piece: { run: Run; named: Named; part: Part }; prints: ArrayBuffer }
    | Exclude<Spanned, { fingerprints: ArrayBuffer }>
  > {
    currentRuntime(request.runtime);
    const era = await ctx.runQuery(this.installation.component.rows.era, {});
    if (era !== request.era) return { kind: "era", era };
    const span = { ...Page.covered(request), ...(unsealed ? { unsealed: true as const } : {}) };
    const pieces = await this.tile(ctx, span, request.rows, request.pin);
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
      ...(page.built === undefined ? {} : { built: page.built }),
      ...(page.returned === undefined ? {} : { returned: page.returned }),
      ...(page.outlined === undefined ? {} : { outlined: page.outlined }),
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
    { measure, carry }: { measure?: Boundary; carry?: ArrayBuffer | undefined } = {},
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
    const { rows, reads, refused, start, measured, journaled, unread, returned, outlined, ...ran } =
      await invokeQueryCapture(
        ctx,
        this.installation.component,
        span.query,
        args,
        await new Meter(ctx).residual(Meter.CALL),
        true,
        span.boundary,
        measure,
        span.built,
        carry,
        span.returned,
        span.outlined,
        span.tag,
        span.unsealed,
      );
    const answered = record(ran.result);
    const continueCursor =
      typeof answered?.continueCursor === "string" ? answered.continueCursor : null;
    const isDone = answered?.isDone !== false;
    let paged: Run["paged"];
    let count = 0;
    // A pinned run cut short of its pin (`server/hosted.ts`, `rendered`) covers up to its last row,
    // as an unpinned one does.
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
      ...(unread === undefined ? {} : { unread }),
      ...(returned === undefined ? {} : { returned }),
      ...(outlined === undefined ? {} : { outlined }),
      ...(refused === undefined ? {} : { refused }),
      ...(start === undefined ? {} : { start }),
      ...(measured === undefined ? {} : { measured }),
      ...(journaled === undefined ? {} : { journaled }),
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
      built: Page.built(run),
      returned: Page.returned(run),
      outlined: Page.outlined(run),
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
      ...(span.built === undefined || span.predicted ? {} : { built: [...span.built] }),
      ...(span.returned === undefined || span.predicted ? {} : { returned: [...span.returned] }),
      ...(span.outlined === undefined || span.predicted ? {} : { outlined: [...span.outlined] }),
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

  /**
   * The page's rows as the replica receives them: each row whose fingerprint the device does not
   * hold (`known`, {@link Fingerprint}), whole, with its merge manifest and the files it names.
   */
  private async answer(
    ctx: Reader,
    runtime: PageRequest["runtime"],
    { run, named }: { run: Run; named: Named },
    known: ReadonlySet<string>,
  ) {
    const sent = run.rows.flatMap((row, index) => {
      const held = named.rows[index];
      return held !== undefined && !known.has(held.print) ? [{ row, ...held }] : [];
    });
    return {
      ...completeQueryRows(runtime, sent),
      files: await this.files(ctx, sent, named.stored),
    };
  }

  /**
   * What the page names of each of `rows`: its body's hash, its merge manifest, and every file it
   * names where its table's validator types a `v.id("_storage")`, with the fingerprint covering
   * the row and the three, a file by what the deployment holds of it. Each file is read, which is
   * what the span depends on: a file deleted later runs it again, and the row naming it changes.
   */
  private async named(ctx: Reader, rows: readonly QueryRow[]): Promise<Named> {
    const stored = new Map<string, StoredFile | null>();
    const named = [];
    const prints = new Uint8Array(rows.length * 8);
    for (const [at, row] of rows.entries()) {
      const plainHash = hashDocument(row.fields, row.mergeFields);
      const merge = rowManifest(row);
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
      const print = fingerprint(
        row.table,
        row.rowId,
        plainHash,
        wireManifests(row, merge),
        digests,
      );
      prints.set(print, at * 8);
      named.push({ plainHash, print: Hex.encode(print), merge, files, digests });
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

  /** The collaborative fields a run read (`memberKey` of table and field), sorted. */
  private static built({ rows, returned, span }: Run): string[] {
    const read = new Set<string>();
    for (const row of rows)
      for (const field of row.disclosedFields ?? row.mergeFields)
        read.add(memberKey(row.table, field));
    for (const key of returned ?? []) read.delete(key);
    if (span.predicted === undefined) for (const key of span.built ?? []) read.add(key);
    return [...read].sort();
  }

  /** {@link Outlined} */
  private static outlined(run: Run): string[] {
    const built = new Set(Page.built(run));
    return (run.outlined ?? []).filter((key) => built.has(key));
  }

  private static returned(run: Run): string[] {
    const built = new Set(Page.built(run));
    return (run.returned ?? []).filter((key) => !built.has(key));
  }
}
