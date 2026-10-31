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
import { type PinAnswer, pinAnswerValidator, pinValidator } from "../component/sequenced/answers";
import type { Usage } from "../lib/limit";
import { ReplicaId } from "../component/replicas";
import { boundaryValidator, pageInputValidator, type PageInput } from "../component/pages";
import { currentRuntime } from "../contract/wire";
import { WIRE_PAGE_ROWS } from "../contract/generated";
import { hashDocument, hashValue } from "../lib/hash";
import { Domain } from "../lib/domain";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import { Writer } from "../sequence/id";
import type { Opened } from "./heads";
import { record } from "../lib/record";
import { unbase64 } from "../lib/base64";
import { Hasher, Hex } from "../lib/digest";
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
} from "./query";
import { runtimeRequestValidator } from "./batch";
import { Identities } from "./identities";
import type { Carried } from "../../../../docs/spec/fields/feeds.yaml";
import type { Returned } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Unread } from "../schema/disclosure";
import type {
  Cut,
  Lean,
  Rows as RowsRule,
  Span as SpanRule,
  Together,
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

export const rerunValidator = v.object({
  kind: v.literal("rerun"),
  ...scope,
  pageId: v.string(),
  /**
   * The base the replica holds the page at: a page it holds at another base than the
   * deployment's is answered every body, since the members it was acknowledged at are not the
   * ones its store holds.
   */
  base: v.union(v.number(), v.null()),
});

const { members: _members, ...registeredFields } = pageInputValidator.fields;

/**
 * A page a read registers, as `embedded:page` `hold` names it: its record but for its members,
 * which the replica rebuilds from the page's answer, each member and, for a row whose body the
 * answer carried, its member hash ({@link Lean}). A row the answer left out is held at the hash the
 * page it replaces holds it at. The registration carries no `members`, so each fact goes down once,
 * in the answer, and up once, in the hold.
 */
const registeredValidator = v.object({
  ...registeredFields,
  members: v.optional(
    v.array(v.object({ table: v.string(), id: v.string(), hash: v.optional(v.string()) })),
  ),
});

const registrationValidator = v.object({
  scope: v.object({
    identity: v.optional(v.string()),
    replicaId: v.string(),
    era: v.number(),
  }),
  /**
   * One group an open or a re-run: closed, refused by the read itself, or its pages with the
   * deployment's grant of the group at its place (`Grants`), so a hold refuses only a group its
   * grant does not sign.
   */
  groups: v.array(
    v.union(
      v.object({ closed: v.string() }),
      v.object({ refused: v.string(), code: v.string(), refusal: v.optional(v.string()) }),
      v.object({
        replaces: v.optional(v.string()),
        pages: v.array(registeredValidator),
        grant: v.string(),
      }),
    ),
  ),
});

const ackRowValidator = v.object({ table: v.string(), rowId: v.string() });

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
  /**
   * What a watching replica's store took up of its watched pages' answers, each against the
   * members and part its answer was made against, at the `base` it named: each row whose body it
   * carried, with that body's hash, each row it no longer returns, and the digest of the part it
   * carried. It costs what the answers changed, never the pages, and is answered how many of
   * them, in order, the deployment applied.
   */
  v.object({
    kind: v.literal("ack"),
    ...scope,
    pages: v.array(
      v.object({
        pageId: v.string(),
        base: v.number(),
        changed: v.array(v.object({ ...ackRowValidator.fields, hash: v.string() })),
        removed: v.array(ackRowValidator),
        /** The digest of the result part the answer carried, when it carried one. */
        result: v.optional(v.string()),
      }),
    ),
  }),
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
  removed: v.array(rowValidator),
});

/** An open's or a re-run's page: every row it holds is a member, and its result goes whole. */
export const pageResultValidator = v.union(
  v.object({ pageId: v.string(), pending: v.literal(true) }),
  v.object({
    pageId: v.string(),
    /** The base the page's record is written at. */
    base: v.number(),
    /** {@link Lean} */
    members: v.optional(v.array(rowValidator)),
    ...pageRowsValidator.fields,
    ...resultPartValidator.fields,
  }),
  closedValidator,
  refusedValidator,
);

/** A replica's watch of one page it holds, which Convex keeps current as a subscription. */
export const watchRequestValidator = v.object({
  kind: v.literal("watch"),
  ...scope,
  pageId: v.string(),
});

const watchedRows = {
  pageId: v.string(),
  /** The base of the members and part it was made against (`Pages.acknowledge`). */
  base: v.number(),
  ...pageRowsValidator.fields,
  removed: v.array(rowValidator),
};

/**
 * A watch's answer: what changed of the members the replica last acknowledged (the rows whose
 * hash differs, carried whole, and the rows it no longer returns) and of the result part it last
 * acknowledged (the part whole when its `resultHash` differs, else none), against the base it
 * names, or that the page was closed, refused, or no longer fits one page (`split`), which the
 * replica re-runs through `embedded:page` to tile. A split names the page's base, so a re-run that
 * holds the page pending again, under its own id, is a new answer. It costs what changed, never
 * the page.
 */
export const watchedValidator = v.union(
  v.object({ ...watchedRows, ...resultPartValidator.fields }),
  v.object(watchedRows),
  closedValidator,
  refusedValidator,
  v.object({ pageId: v.string(), split: v.literal(true), base: v.number() }),
  eraValidator,
);

const {
  members: _spanMembers,
  base: _base,
  result: _result,
  dirty: _dirty,
  ...pageSpanFields
} = pageInputValidator.fields;

/**
 * Everything a page's span names of it, as its record does, beside the runtime and the era: no
 * replica, so every device holding the page at the same span holds one key ({@link SpanRule}).
 */
const spanFields = { runtime: runtimeRequestValidator, era: v.number(), ...pageSpanFields };

export const spanRequestValidator = v.object({ kind: v.literal("span"), ...spanFields });

/** {@link RowsRule}: the rows whose fingerprints `asked` packs, and the part unless it is `result`. */
export const rowsRequestValidator = v.object({
  kind: v.literal("rows"),
  ...spanFields,
  asked: v.bytes(),
  result: v.optional(v.string()),
});

const spannedFields = {
  /** Each member's 8-byte fingerprint, in the page's order. */
  fingerprints: v.bytes(),
  resultHash: v.string(),
  continueCursor: v.union(v.string(), v.null()),
  order: pageSpanFields.order,
  lo: pageSpanFields.lo,
  hi: pageSpanFields.hi,
  edge: pageSpanFields.edge,
  built: v.array(v.string()),
};

const spanRefusedValidator = v.object({
  refused: v.string(),
  code: v.optional(v.string()),
  refusal: v.optional(v.string()),
  data: v.optional(v.string()),
});

const splitValidator = v.object({ split: v.literal(true) });

export const spannedValidator = v.union(
  v.object(spannedFields),
  splitValidator,
  spanRefusedValidator,
  eraValidator,
);

const rowsFields = { ...spannedFields, ...pageRowsValidator.fields };

export const rowsAnsweredValidator = v.union(
  v.object({ ...rowsFields, ...resultPartValidator.fields }),
  v.object(rowsFields),
  splitValidator,
  spanRefusedValidator,
  eraValidator,
);

type WatchRequest = Infer<typeof watchRequestValidator>;
type SpanRequest = Infer<typeof spanRequestValidator>;
type RowsRequest = Infer<typeof rowsRequestValidator>;
type Spanned = Infer<typeof spannedValidator>;
type RowsAnswered = Infer<typeof rowsAnsweredValidator>;
type Watched = Infer<typeof watchedValidator>;
type PageRequest = Infer<typeof pageRequestValidator>;
type OpenRequest = Infer<typeof openValidator>;
type Opening = Infer<typeof openingValidator>;
type RerunRequest = Infer<typeof rerunValidator>;
type Registration = Infer<typeof registrationValidator>;
type Registered = Infer<typeof registeredValidator>;
/** A registration group before the read signs it. */
type Unsigned =
  | { closed: string }
  | { refused: string; code: string; refusal?: string }
  | { replaces?: string; pages: Registered[] };
type PageResult = Infer<typeof pageResultValidator>;
/**
 * One page a hold registered, in its read's order: its id, that it closed since the read, or the
 * refusal of its group, which its grant does not sign.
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
  opened: v.array(v.object({ field: v.string(), opened: v.bytes() })),
});

type Held = Infer<typeof heldValidator>;
type Snapshot = Infer<typeof readValidator> | Infer<typeof eraValidator>;
type Answered =
  | { pages: PageResult[] }
  | { held: Held[]; pinned: PinAnswer[] }
  | { acknowledged: number }
  | Infer<typeof eraValidator>;
type Ctx = GenericMutationCtx<GenericDataModel>;
type Reader = GenericQueryCtx<GenericDataModel>;
type HeldPage = { _id: string; members: Member[] } & PageInput;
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
>;
type Scope = { identity?: string; replicaId: string; era: number };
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
  /** A device's boundary the span starts past, while no run has resolved it to `cursor`. */
  boundary?: Boundary;
  /** The collaborative fields its last run read, which a run builds before its handler reads. */
  built?: readonly string[];
  returned?: readonly string[];
  /** {@link Returned} */
  predicted?: true;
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
  rows: Omit<SentRow, "row">[];
  stored: ReadonlyMap<string, StoredFile | null>;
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
 * of its handler each, and leaving what the call cannot take as one pending page its watch
 * splits; the `embedded:page` mutation
 * `hold`s what a read answered, `ack`s what a replica took up of a watch's answer, and `close`s a
 * page; and `watch` answers a held page as it reads now, which Convex runs again whenever what it
 * read changes.
 */
export class Page {
  readonly mutation: RegisteredMutation<"public", { request: PageRequest }, Promise<Answered>>;

  constructor(private readonly installation: Installation) {
    this.mutation = mutationGeneric({
      args: { request: pageRequestValidator },
      returns: v.union(
        v.object({ pages: v.array(pageResultValidator) }),
        v.object({ held: v.array(heldValidator), pinned: v.array(pinAnswerValidator) }),
        v.object({ acknowledged: v.number() }),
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
    if (request.kind === "ack") {
      const { era, acknowledged } = await ctx.runMutation(rows.acknowledge, {
        ...scope,
        pages: request.pages,
      });
      if (era !== request.era) return { kind: "era", era };
      return { acknowledged };
    }
    const held = await this.hold(ctx, scope, request.registration);
    if ("era" in held) return { kind: "era", era: held.era };
    const pinned =
      request.pins.length === 0
        ? []
        : await ctx.runMutation(this.installation.component.sequencer.pin, {
            writer: Writer.replica(scope.replicaId).bytes.slice().buffer,
            ...(scope.identity === undefined ? {} : { identity: scope.identity }),
            pins: request.pins,
          });
    return { held, pinned };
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

  /** The pieces an open tiles its page into, read at `ctx`'s snapshot. */
  private async opened(ctx: Reader, request: Opening, carry: ArrayBuffer) {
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
    let near: ArrayBuffer | undefined;
    let order: Order | undefined;
    let learned: Pick<Span, "built" | "returned" | "predicted"> = {};
    const before = cursor === null ? undefined : request.after;
    if (before !== undefined) {
      near = before.edge ?? undefined;
      order = before.order;
      learned = {
        ...(before.built === undefined ? {} : { built: before.built }),
        ...(before.returned === undefined ? {} : { returned: before.returned }),
        predicted: true,
      };
    }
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
    };
    const pin = typeof numItems === "number" ? request.end : undefined;
    // A page pinned at the range's end reads to it, whatever its count.
    const count = pin === null || typeof numItems !== "number" ? undefined : numItems;
    return await this.tile(ctx, span, count, pin ?? undefined, carry);
  }

  /** Each piece's answer, named by `ids` in order; the first names what the page no longer holds. */
  private async answers(
    ctx: Reader,
    runtime: PageRequest["runtime"],
    pieces: ReadonlyArray<Piece>,
    ids: readonly string[],
    prior: ReadonlyMap<string, Member>,
    removed: Array<{ table: string; rowId: string }>,
  ): Promise<PageResult[]> {
    const results: PageResult[] = [];
    for (const [index, piece] of pieces.entries()) {
      const pageId = ids[index] ?? "";
      const left = index === 0 ? removed : [];
      results.push(
        piece.run === undefined
          ? { pageId, pending: true }
          : piece.run.refused !== undefined
            ? { pageId, ...Page.refused(piece.run.refused), removed: left }
            : await this.paged(ctx, runtime, pageId, piece, prior),
      );
    }
    return results;
  }

  /** {@link Lean} */
  private async paged(
    ctx: Reader,
    runtime: PageRequest["runtime"],
    pageId: string,
    piece: { input: PageInput; run: Run; named: Named; part: Part },
    prior: ReadonlyMap<string, Member>,
  ): Promise<PageResult> {
    const { rows } = piece.run;
    const answer = await this.answer(ctx, runtime, piece, prior);
    const { resultRows, ...part } = piece.part;
    const derived =
      resultRows.length === rows.length &&
      resultRows.every(
        ({ path, table, rowId }, at) =>
          path === `/page/${at}` && rows[at]?.table === table && rows[at]?.rowId === rowId,
      );
    return {
      pageId,
      base: piece.input.base,
      ...(answer.changes.length === rows.length
        ? {}
        : { members: rows.map(({ table, rowId }) => ({ table, rowId })) }),
      ...answer,
      ...part,
      ...(derived ? {} : { resultRows }),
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
    const groups: Unsigned[] = [];
    const pages: PageResult[] = [];
    const carry = Writer.replica(scope.replicaId).bytes.slice().buffer;
    const carried = new Map<string, { seq: number; opened: Opened }>();
    const take = (pieces: readonly Piece[]) => {
      for (const { run } of pieces)
        for (const row of run?.rows ?? [])
          for (const { ref, seq, opened } of row.opened ?? []) carried.set(ref, { seq, opened });
    };
    if (request.kind === "open") {
      // The opens a read leaves past its transaction's limits, or past the one Convex `paginate`
      // a search spent, are answered by no group: the replica asks for them in its next read,
      // where the first open has the whole budget. Only the first can be refused `limitExceeded`,
      // as a lone call is; a later one whose run crossed a limit may have met only what the opens
      // before it spent. A typed Embedded refusal of an open is that open's alone; any other throw
      // fails the query as a lone Convex call does when it is the first open, and defers a later one.
      const meter = new Meter(ctx);
      let most: Partial<Usage> = {};
      for (const [index, opening] of request.opens.entries()) {
        if (index > 0 && !(await meter.reserve(Meter.plus(most, Meter.CALL)))) break;
        const before = await meter.used();
        let pieces: Piece[];
        let answered: PageResult[];
        try {
          pieces = await this.opened(ctx, opening, carry);
          answered = await this.answers(ctx, request.runtime, pieces, [], new Map(), []);
        } catch (error) {
          const why = Page.failed(error);
          if (why === undefined) {
            if (index > 0) break;
            throw error;
          }
          if (index > 0 && why.refusal === "limitExceeded") break;
          groups.push(why);
          pages.push({ pageId: "", ...why, removed: [] });
          most = Meter.most(most, before, await meter.used());
          continue;
        }
        if (index > 0 && pieces.some((piece) => piece.run?.refused?.refusal === "limitExceeded"))
          break;
        take(pieces);
        groups.push({ pages: Page.registered(pieces, answered) });
        pages.push(...answered);
        most = Meter.most(most, before, await meter.used());
        if (pieces.some((piece) => piece.run?.journaled === true)) break;
      }
    } else {
      const {
        era,
        pages: [page],
      } = await ctx.runQuery(rows.read, { ...scope, pageIds: [request.pageId] });
      if (era !== request.era) return { kind: "era", era };
      if (page === null || page === undefined) {
        groups.push({ closed: request.pageId });
        pages.push({ pageId: request.pageId, closed: true });
      } else {
        const { pieces, prior, removed } = await this.reread(ctx, page, request.base);
        const answered = await this.answers(ctx, request.runtime, pieces, [], prior, removed);
        take(pieces);
        groups.push({ replaces: page._id, pages: Page.registered(pieces, answered) });
        pages.push(...answered);
      }
    }
    const digests = groups.map((group, index) =>
      "closed" in group || "refused" in group ? "" : Page.digest(scope, index, group),
    );
    const { era, grants } = await ctx.runQuery(rows.sign, { ...scope, digests });
    if (era !== request.era) return { kind: "era", era };
    if (grants === null) {
      // No registration is granted before the deployment has a key, which the hold this answer
      // asks for makes: the read answers each page closed, and the replica opens it again once
      // the hold is answered.
      const named = request.kind === "open" ? request.opens.map(() => "") : [request.pageId];
      return {
        pages: named.map((pageId) => ({ pageId, closed: true as const })),
        registration: { scope, groups: named.map((closed) => ({ closed })) },
        opened: [],
      };
    }
    const sent = groups.map((group, index) =>
      "closed" in group || "refused" in group
        ? group
        : {
            ...group,
            pages: group.pages.map(({ members: _held, ...page }) => page),
            grant: grants[index] ?? "",
          },
    );
    const answer = {
      pages: await Page.carried(ctx, pages),
      registration: { scope, groups: sent },
    };
    return { ...answer, opened: this.whole(answer, carried) };
  }

  /** {@link Carried} */
  private whole(
    answer: Omit<Infer<typeof readValidator>, "opened">,
    carried: ReadonlyMap<string, { seq: number; opened: Opened }>,
  ): Infer<typeof readValidator>["opened"] {
    const opened: Infer<typeof readValidator>["opened"] = [];
    if (carried.size === 0) return opened;
    const seen = new Set<string>();
    let left = LIMITS.functionResultBytes - DocumentSize.value({ ...answer, opened: [] });
    for (const page of answer.pages) {
      if (!("merge" in page)) continue;
      for (const { ref, seq, cap } of page.merge) {
        const found = carried.get(ref);
        if (seq === undefined || seq === 0 || cap === undefined || found === undefined) continue;
        if (seen.has(ref) || found.seq !== seq) continue;
        seen.add(ref);
        const field = { field: ref, opened: found.opened };
        left -= DocumentSize.value(field);
        if (left < 0) return opened;
        opened.push(field);
      }
    }
    return opened;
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

  /** What a group's grant signs: the group at its place in its registration, under `scope`. */
  private static digest(scope: Scope, index: number, group: Unsigned): string {
    return hashValue(Domain.VALUE, { scope, index, group });
  }

  /**
   * Each piece as the read registers it: its record, its members as the replica rebuilds them
   * from the piece's answer (`registeredValidator`), and no holder.
   */
  private static registered(pieces: ReadonlyArray<Piece>, answered: PageResult[]): Registered[] {
    return pieces.map((piece, index) => {
      const answer = answered[index];
      const { members: _read, ...page } = piece.input;
      if (piece.run === undefined || answer === undefined || !("changes" in answer))
        return { ...page, members: [] };
      const { run, named } = piece;
      const carried = new Set(answer.changes.map(({ table, rowId }) => memberKey(table, rowId)));
      return {
        ...page,
        members: run.rows.map(({ table, rowId }, at) => {
          const hash = carried.has(memberKey(table, rowId)) ? named.rows[at]?.hash : undefined;
          return hash === undefined ? { table, id: rowId } : { table, id: rowId, hash };
        }),
      };
    });
  }

  /**
   * Writes the page records a read tiled, holder-less: it reads only the pages it replaces, never
   * a row the read did, so it never races a writer. Answers each piece's page, or that it closed;
   * or, under a scope of another era than the deployment's, that era.
   */
  private async hold(
    ctx: Ctx,
    scope: Scope,
    registration: Registration,
  ): Promise<Held[] | { era: number }> {
    const read = registration.scope;
    if (
      read.replicaId !== scope.replicaId ||
      read.era !== scope.era ||
      read.identity !== scope.identity
    ) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "An embedded page registration belongs to another replica.",
      );
    }
    const { rows } = this.installation.component;
    const held: Held[] = [];
    const digests = registration.groups.map((group, index) => {
      if ("closed" in group || "refused" in group) return { digest: "", grant: "" };
      const { grant, ...unsigned } = group;
      return { digest: Page.digest(read, index, unsigned), grant };
    });
    // A hold that finds no key makes it, so the reads after it are granted.
    const { era, granted, retired } = await ctx.runMutation(rows.redeem, { ...scope, digests });
    if (era !== scope.era) return { era };
    /** The granted groups, written in one call, each with where its pages' answers go. */
    const writes: {
      at: number;
      group: { replaces?: string; pages: PageInput[]; grant: string };
    }[] = [];
    for (const [index, group] of registration.groups.entries()) {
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
      const digest = digests[index]?.digest ?? "";
      if (granted[index] !== true) {
        // An ungranted group writes nothing and answers closed, a page it re-ran closed too, so the
        // replica opens it again granted. The key a grant was signed with is never removed, so a
        // granted group that fails it is not the one the read answered: that group alone is
        // refused, as Convex fails one query of many alone. A retired replica's groups all close
        // (docs/spec/fields/pins.yaml, Retired).
        if (group.grant === "" || retired) {
          if (group.replaces !== undefined && !retired)
            await ctx.runMutation(rows.close, { ...scope, pageIds: [group.replaces] });
          for (const _ of group.pages) held.push({ pageId: group.replaces ?? "", closed: true });
        } else {
          const refused = "An embedded page registration does not match its grant.";
          for (const _ of group.pages)
            held.push({ pageId: group.replaces ?? "", refused, code: "EMBEDDED_INVALID_ARGUMENT" });
        }
        continue;
      }
      let prior = new Map<string, Member>();
      if (group.replaces !== undefined) {
        const {
          pages: [replaced],
        } = await ctx.runQuery(rows.read, { ...scope, pageIds: [group.replaces] });
        // The read left out the bodies of rows the page held at its base, which it wrote two past;
        // a page that moved since holds them at hashes the read never saw.
        if (
          replaced === null ||
          replaced === undefined ||
          replaced.base + 2 !== group.pages[0]?.base
        ) {
          for (const _ of group.pages) held.push({ pageId: group.replaces, closed: true });
          continue;
        }
        prior = new Map(
          replaced.members.map((member) => [memberKey(member.table, member.id), member]),
        );
      }
      writes.push({
        at: held.length,
        group: {
          ...(group.replaces === undefined ? {} : { replaces: group.replaces }),
          pages: group.pages.map((page) => Page.hashed(page, prior)),
          grant: digest,
        },
      });
      for (const _ of group.pages) held.push({ pageId: "" });
    }
    if (writes.length === 0) return held;
    const written = await ctx.runMutation(rows.write, {
      ...scope,
      groups: writes.map(({ group }) => group),
    });
    for (const [index, { at, group }] of writes.entries())
      for (const offset of group.pages.keys()) {
        const pageId = written[index]?.[offset];
        held[at + offset] =
          pageId === undefined ? { pageId: group.replaces ?? "", closed: true } : { pageId };
      }
    return held;
  }

  /** A registered page with each member's hash, from `prior` where its answer carried no body. */
  private static hashed(page: Registered, prior: ReadonlyMap<string, Member>): PageInput {
    const members = (page.members ?? []).map(({ table, id, hash }) => {
      const held = hash ?? prior.get(memberKey(table, id))?.hash;
      if (held === undefined) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "An embedded page registration names a member with no hash.",
        );
      }
      return { table, id, hash: held };
    });
    return { ...page, members };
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
          input: this.piece(tiled.span, tiled.run, tiled.endCursor, part, named),
          run: tiled.run,
          named,
          part,
        });
      }
      most = Meter.most(most, before, await meter.used());
      if (
        rest !== undefined &&
        (run.journaled === true || !(await meter.reserve(Meter.plus(most, Meter.CALL))))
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
    return { ...rest, span: { ...span, built: Page.built(run), returned: Page.returned(run) } };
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
   * A watched page as it reads now, at the watch's snapshot: its rows against what it was last
   * held with, or `split` when it no longer fits one page and a re-run must tile it. A watch
   * writes nothing, so Convex re-runs it whenever what it read changes.
   */
  async watch(ctx: Reader, request: WatchRequest): Promise<Watched> {
    const scope = await Page.scope(ctx, request);
    const { rows } = this.installation.component;
    const {
      era,
      pages: [page],
    } = await ctx.runQuery(rows.read, { ...scope, pageIds: [request.pageId] });
    if (era !== request.era) return { kind: "era", era };
    const pageId = request.pageId;
    if (page === null || page === undefined) return { pageId, closed: true };
    if (page.dirty && page.members.length === 0) return { pageId, split: true, base: page.base };
    const { pieces, prior, removed } = await this.reread(ctx, page, page.base);
    const [only] = pieces;
    if (pieces.length !== 1 || only?.run === undefined)
      return { pageId, split: true, base: page.base };
    const { run, part } = only;
    if (run.refused !== undefined) return { pageId, ...Page.refused(run.refused), removed };
    if (run.continueCursor !== page.endCursor && page.endCursor !== null) {
      return { pageId, split: true, base: page.base };
    }
    return {
      pageId,
      base: page.base,
      ...(await this.answer(ctx, request.runtime, only, prior)),
      ...(part.resultHash === page.result ? {} : part),
      removed,
    };
  }

  /**
   * A page's span as it reads now ({@link SpanRule}): its members' fingerprints and its part's
   * digest, or `split` or its refusal. It reads the era and the page's query, never a record a
   * device writes, so only a write the page reads runs it again.
   */
  async span(ctx: Reader, request: SpanRequest): Promise<Spanned> {
    const spanned = await this.spanned(ctx, request);
    return "piece" in spanned ? spanned.answer : spanned;
  }

  /**
   * A page's span run again, answering the rows of it whose fingerprints `asked` names
   * ({@link RowsRule}), whole, and its result part unless its digest is the one the device holds.
   */
  async rows(ctx: Reader, request: RowsRequest): Promise<RowsAnswered> {
    const asked = Page.asked(request.asked);
    const spanned = await this.spanned(ctx, request);
    if (!("piece" in spanned)) return spanned;
    const { piece, answer } = spanned;
    const prints = new Uint8Array(answer.fingerprints);
    const rows = await this.sent(ctx, request.runtime, piece, (_row, _hash, index) =>
      asked.has(Hex.encode(prints.subarray(index * 8, index * 8 + 8))),
    );
    return {
      ...answer,
      ...rows,
      ...(piece.part.resultHash === request.result ? {} : piece.part),
    };
  }

  /** The fingerprints `packed` holds, each 8 bytes, by their hex. */
  private static asked(packed: ArrayBuffer): Set<string> {
    const bytes = new Uint8Array(packed);
    if (bytes.length % 8 !== 0)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Embedded page fingerprints are 8 bytes each.",
      );
    const asked = new Set<string>();
    for (let at = 0; at < bytes.length; at += 8) asked.add(Hex.encode(bytes.subarray(at, at + 8)));
    return asked;
  }

  /** The span's one piece and its answer, or why it answers none. */
  private async spanned(
    ctx: Reader,
    request: SpanRequest | RowsRequest,
  ): Promise<
    | {
        piece: { run: Run; named: Named; part: Part };
        answer: Extract<Spanned, { fingerprints: ArrayBuffer }>;
      }
    | Exclude<Spanned, { fingerprints: ArrayBuffer }>
  > {
    currentRuntime(request.runtime);
    const era = await ctx.runQuery(this.installation.component.rows.era, {});
    if (era !== request.era) return { kind: "era", era };
    const pieces = await this.tile(ctx, Page.covered(request), request.rows, request.pin);
    const [only] = pieces;
    if (pieces.length !== 1 || only?.run === undefined) return { split: true };
    const { run, named, part, input } = only;
    if (run.refused !== undefined) return Page.refused(run.refused);
    if (run.continueCursor !== request.endCursor && request.endCursor !== null)
      return { split: true };
    return {
      piece: { run, named, part },
      answer: {
        fingerprints: Page.fingerprints(run.rows, named),
        resultHash: part.resultHash,
        continueCursor: run.continueCursor,
        ...(input.order === undefined ? {} : { order: input.order }),
        ...(input.lo === undefined ? {} : { lo: input.lo }),
        ...(input.hi === undefined ? {} : { hi: input.hi }),
        ...(input.edge === undefined ? {} : { edge: input.edge }),
        built: input.built ?? [],
      },
    };
  }

  /** Each row's fingerprint: the first 8 bytes of the `member` digest of its table, id and hash. */
  private static fingerprints(rows: readonly QueryRow[], named: Named): ArrayBuffer {
    const out = new Uint8Array(rows.length * 8);
    const hasher = new Hasher(Domain.MEMBER);
    rows.forEach((row, index) => {
      hasher
        .reset(Domain.MEMBER)
        .text(row.table)
        .text(row.rowId)
        .text(named.rows[index]?.hash ?? "");
      out.set(hasher.finish().subarray(0, 8), index * 8);
    });
    return out.buffer;
  }

  /** The span a held page, or a span's request, covers. */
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
      order: page.order,
      near: order === "asc" ? page.lo : page.hi,
      end:
        page.endCursor === null || far === undefined
          ? undefined
          : { endCursor: page.endCursor, far, edge: page.edge ?? null },
    };
  }

  /**
   * `page` run again over its span: its pieces, the first at a base no replica holding `page` can
   * hold, the members a replica holding `page` at `base` holds (none at another base, so every
   * body goes), and the rows the pieces no longer return.
   */
  private async reread(ctx: Reader, page: HeldPage, base: number | null) {
    const span = Page.covered(page);
    const pieces = (await this.tile(ctx, span, page.rows, page.pin)).map((piece, index) =>
      index === 0 ? { ...piece, input: { ...piece.input, base: page.base + 2 } } : piece,
    );
    const members = page.members.map(
      (member) => [memberKey(member.table, member.id), member] as const,
    );
    const prior = new Map(base === page.base ? members : []);
    const kept = new Set(
      pieces.flatMap(({ run }) => run?.rows.map((row) => memberKey(row.table, row.rowId)) ?? []),
    );
    const removed = members
      .filter(([key]) => !kept.has(key))
      .map(([, member]) => ({ table: member.table, rowId: member.id }));
    return { pieces, prior, removed };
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
    const { rows, reads, refused, start, measured, journaled, unread, returned, ...ran } =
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
      ...(refused === undefined ? {} : { refused }),
      ...(start === undefined ? {} : { start }),
      ...(measured === undefined ? {} : { measured }),
      ...(journaled === undefined ? {} : { journaled }),
    };
  }

  private piece(
    span: Span,
    run: Run,
    endCursor: string | null,
    part: Part,
    named: Named,
  ): PageInput {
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
      members: run.rows.map((row, index) => ({
        table: row.table,
        id: row.rowId,
        hash: named.rows[index]?.hash ?? "",
      })),
      base: 0,
      ...(run.refused === undefined ? { result: part.resultHash } : {}),
      built: Page.built(run),
      returned: Page.returned(run),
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
      ...(span.built === undefined ? {} : { built: [...span.built] }),
      ...(span.returned === undefined ? {} : { returned: [...span.returned] }),
      ...(rows === undefined ? {} : { rows }),
      ...(pin === undefined ? {} : { pin }),
      members: [],
      base: 0,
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
   * The page's rows as the replica receives them: each row whose member hash differs from what
   * the page held, whole, with its merge manifest and the files it names. A member's hash covers
   * its body, its manifest and what the deployment holds of its files, so a row neither changed
   * nor moved goes nowhere, and an answer costs what changed, never the page.
   */
  private async answer(
    ctx: Reader,
    runtime: PageRequest["runtime"],
    { run, named }: { run: Run; named: Named },
    prior: ReadonlyMap<string, Member>,
  ) {
    return await this.sent(
      ctx,
      runtime,
      { run, named },
      (row, hash) => prior.get(memberKey(row.table, row.rowId))?.hash !== hash,
    );
  }

  /** The rows of `run` that `sends` names by row and member hash, whole, as `answer` sends them. */
  private async sent(
    ctx: Reader,
    runtime: PageRequest["runtime"],
    { run, named }: { run: Run; named: Named },
    sends: (row: QueryRow, hash: string, index: number) => boolean,
  ) {
    const sent = run.rows.flatMap((row, index) => {
      const held = named.rows[index];
      return held !== undefined && sends(row, held.hash, index) ? [{ row, ...held }] : [];
    });
    return {
      ...completeQueryRows(runtime, sent),
      files: await this.files(ctx, sent, named.stored),
    };
  }

  /**
   * What the page names of each of `rows`: its body's hash, its merge manifest, and every file it
   * names where its table's validator types a `v.id("_storage")`, with the member hash covering
   * the three, a file by what the deployment holds of it. Each file is read, which is what the
   * watch depends on: a file deleted later runs it again, and the row naming it changes.
   */
  private async named(ctx: Reader, rows: readonly QueryRow[]): Promise<Named> {
    const stored = new Map<string, StoredFile | null>();
    const named = [];
    for (const row of rows) {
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
      const hash =
        merge.length === 0 && files.length === 0
          ? plainHash
          : hashValue(Domain.VALUE, {
              plainHash,
              merge,
              files: files.map((id) => [id, stored.get(id)?.document.sha256 ?? null]),
            });
      named.push({ plainHash, hash, merge, files });
    }
    return { rows: named, stored };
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
                // A `_storage` document carries its digest base64; the device keeps it hex.
                sha256: Hex.encode(unbase64(held.document.sha256)),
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

  private static returned(run: Run): string[] {
    const built = new Set(Page.built(run));
    return (run.returned ?? []).filter((key) => !built.has(key));
  }
}
