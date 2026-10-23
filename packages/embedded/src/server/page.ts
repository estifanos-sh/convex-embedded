import { v, type GenericId, type Infer } from "convex/values";
import { hostedError } from "../lib/error";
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
import { ReplicaId } from "../component/replicas";
import { Pages, boundaryValidator, pageInputValidator, type PageInput } from "../component/pages";
import { currentRuntime } from "../contract/wire";
import { WIRE_PAGE_BATCH, WIRE_PAGE_ROWS } from "../contract/generated";
import { hashDocument, hashValue } from "../lib/hash";
import { Domain } from "../lib/domain";
import { Limit, type Usage } from "../lib/limit";
import { DocumentSize } from "../lib/size";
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
} from "./query";
import type { Read } from "./reads";
import { StartCursor } from "./start";
import { runtimeRequestValidator } from "./batch";
import { Identities } from "./identities";

/** Rows per page: a page, opened or re-run, past twice this splits into pieces of this. */
export const PAGE_ROWS = WIRE_PAGE_ROWS;
/** Pages one re-run mutation takes. */
export const PAGE_BATCH = WIRE_PAGE_BATCH;
/** Pieces one re-run of a page writes before it leaves the rest as one pending page. */
export const MAX_PIECES = 8;
/** Pieces one open writes before it leaves the rest as one pending page the inbox lists. */
export const OPEN_PIECES = 32;
/** What one run of a page's handler may read, so `PAGE_BATCH` runs fit one mutation. */
export const PAGE_LIMITS = {
  bytesRead: 2 * 1_024 * 1_024,
  databaseQueries: 512,
  documentsRead: 2_048,
};

const scope = { replicaId: v.string(), epoch: v.number(), runtime: runtimeRequestValidator };

export const openValidator = v.object({
  kind: v.literal("open"),
  ...scope,
  functionName: v.string(),
  args: v.any(),
  /** The page this one continues, when its pagination cursor is not the first. */
  after: v.optional(v.string()),
  /** Where a page past the first starts when its cursor was minted on a device, not here. */
  boundary: v.optional(boundaryValidator),
  /**
   * Where the device pinned the page's end: past this row, or at the end of the range (`null`).
   * The page ends there too, rather than after its first `numItems` rows.
   */
  end: v.optional(v.union(boundaryValidator, v.null())),
  /** The replica watches the page: it registers no holder, and its watch keeps it current. */
  watch: v.optional(v.boolean()),
});

export const rerunValidator = v.object({
  kind: v.literal("rerun"),
  ...scope,
  pageIds: v.array(v.string()),
  /**
   * The base the replica holds each page at, by `pageIds`: a page it holds at another base than
   * the deployment's is answered every body, since the members it was acknowledged at are not
   * the ones its store holds.
   */
  bases: v.array(v.union(v.number(), v.null())),
  watch: v.optional(v.boolean()),
});

const { members: _members, ...registeredFields } = pageInputValidator.fields;

/**
 * A page a read registers, as `embedded:page` `hold` names it: its record but for its members,
 * which the replica rebuilds from the page's answer, each row its `members` names and, for a row
 * whose body the answer carried, that body's `plainHash`. A row the answer left out is held at the
 * hash the page it replaces holds it at. The read's answer carries no `members`, so each fact goes
 * down once, in the answer, and up once, in the hold.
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
    epoch: v.number(),
  }),
  /** The deployment's grant of this registration (`Grants`); empty before it has a key. */
  grant: v.string(),
  groups: v.array(
    v.union(
      v.object({ closed: v.string() }),
      v.object({ replaces: v.optional(v.string()), pages: v.array(registeredValidator) }),
    ),
  ),
});

const ackRowValidator = v.object({ table: v.string(), rowId: v.string() });

const pageRequestValidator = v.union(
  openValidator,
  rerunValidator,
  /**
   * Holds the pages a watched read answered at its snapshot: page records only, with no holder,
   * so the registration reads nothing a writer writes.
   */
  v.object({ kind: v.literal("hold"), ...scope, registration: registrationValidator }),
  v.object({ kind: v.literal("close"), ...scope, pageId: v.string() }),
  /**
   * What a watching replica's store took up of a watched page's answer, against the members and
   * part the answer was made against, at the `base` it named: each row whose body it carried,
   * with that body's hash, each row it no longer returns, and the digest of the part it carried.
   * It costs what the answer changed, never the page.
   */
  v.object({
    kind: v.literal("ack"),
    ...scope,
    pageId: v.string(),
    base: v.number(),
    changed: v.array(v.object({ ...ackRowValidator.fields, hash: v.string() })),
    removed: v.array(ackRowValidator),
    /** The digest of the result part the answer carried, when it carried one. */
    result: v.optional(v.string()),
  }),
  /** Releases every page of the replica named, as a cleared store's leftover. */
  v.object({ kind: v.literal("remove"), ...scope }),
);

/**
 * A replica whose epoch is not the deployment's holds no page there: it is answered the epoch, and
 * opens its pages again at it.
 */
export const epochValidator = v.object({ kind: v.literal("epoch"), epoch: v.number() });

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
    members: v.array(rowValidator),
    ...pageRowsValidator.fields,
    ...resultPartValidator.fields,
    continueCursor: v.union(v.string(), v.null()),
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
  continueCursor: v.union(v.string(), v.null()),
};

/**
 * A watch's answer: what changed of the members the replica last acknowledged (the rows whose
 * hash differs, carried whole, and the rows it no longer returns) and of the result part it last
 * acknowledged (the part whole when its `resultHash` differs, else none), against the base it
 * names, or that the page was closed, refused, or no longer fits one page (`split`), which the
 * replica re-runs through `embedded:page` to tile. It costs what changed, never the page.
 */
export const watchedValidator = v.union(
  v.object({ ...watchedRows, ...resultPartValidator.fields }),
  v.object(watchedRows),
  closedValidator,
  refusedValidator,
  v.object({ pageId: v.string(), split: v.literal(true) }),
  epochValidator,
);

type WatchRequest = Infer<typeof watchRequestValidator>;
type Watched = Infer<typeof watchedValidator>;
type PageRequest = Infer<typeof pageRequestValidator>;
type OpenRequest = Infer<typeof openValidator>;
type RerunRequest = Infer<typeof rerunValidator>;
type Registration = Infer<typeof registrationValidator>;
type Registered = Infer<typeof registeredValidator>;
type PageResult = Infer<typeof pageResultValidator>;
/** One page a hold registered, in its read's order: its id, or that it closed since the read. */
const heldValidator = v.union(
  v.object({ pageId: v.string() }),
  v.object({ pageId: v.string(), closed: v.literal(true) }),
);

/**
 * What a watching replica's read answers: its pages' rows at the snapshot, before any is held,
 * and the registration `embedded:page` holds them by.
 */
export const readValidator = v.object({
  pages: v.array(pageResultValidator),
  registration: registrationValidator,
});

type Held = Infer<typeof heldValidator>;
type Snapshot = Infer<typeof readValidator> | Infer<typeof epochValidator>;
type Answered = { pages: PageResult[] } | { held: Held[] } | Infer<typeof epochValidator>;
type Ctx = GenericMutationCtx<GenericDataModel>;
type Reader = GenericQueryCtx<GenericDataModel>;
type HeldPage = { _id: string; members: Member[] } & Omit<PageInput, "holders" | "shapes">;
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
  /** A device's boundary the span starts past, while no run has resolved it to `cursor`. */
  boundary?: Boundary;
  /** The collaborative fields its last run read, which a run builds before its handler reads. */
  built?: readonly string[];
  /** A watch's span: its runs register nothing, so they record only their paginated read. */
  watch?: true;
}

/** One run of a page's handler, its paginated read resolved against the span it ran over. */
interface Run {
  span: Span;
  numItems: number | undefined;
  result: unknown;
  rows: QueryRow[];
  reads: Read[];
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

/** A piece of a tiling read by one run, ending at `endCursor`. */
interface Tiled {
  span: Span;
  run: Run;
  endCursor: string | null;
}

/**
 * The hosted endpoint a replica holds pages through: `open` runs a page and registers what it
 * read, `rerun` runs dirty pages again and answers only the rows that changed, and `close`
 * releases a page. Both tile what they run into pieces of at most twice `PAGE_ROWS`, and each
 * leaves what one mutation should not hold as a pending page the inbox lists. Registration and
 * result are one mutation, so any later write finds the page's holders.
 */
export class Page {
  readonly mutation: RegisteredMutation<"public", { request: PageRequest }, Promise<Answered>>;

  constructor(private readonly installation: Installation) {
    this.mutation = mutationGeneric({
      args: { request: pageRequestValidator },
      returns: v.union(
        v.object({ pages: v.array(pageResultValidator) }),
        v.object({ held: v.array(heldValidator) }),
        epochValidator,
      ),
      handler: async (ctx, { request }) => await this.serve(ctx, request),
    });
  }

  /** The replica a request names, under the caller's identity, its runtime checked current. */
  private static async scope(
    ctx: Reader,
    request: { replicaId: string; epoch: number; runtime: PageRequest["runtime"] },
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
      epoch: request.epoch,
    };
  }

  private async serve(ctx: Ctx, request: PageRequest): Promise<Answered> {
    const scope = await Page.scope(ctx, request);
    const { rows } = this.installation.component;
    if (request.kind === "remove") {
      const { epoch: _any, ...replica } = scope;
      await ctx.runMutation(rows.remove, replica);
      return { pages: [] };
    }
    if (request.kind !== "rerun") {
      const epoch = await ctx.runQuery(rows.epoch, {});
      if (epoch !== request.epoch) return { kind: "epoch", epoch };
      if (request.kind === "close") {
        await ctx.runMutation(rows.close, { ...scope, pageId: request.pageId });
        return { pages: [{ pageId: request.pageId, closed: true }] };
      }
      if (request.kind === "ack") {
        await ctx.runMutation(rows.acknowledge, {
          ...scope,
          pageId: request.pageId,
          base: request.base,
          changed: request.changed,
          removed: request.removed,
          ...(request.result === undefined ? {} : { result: request.result }),
        });
        return { pages: [] };
      }
      if (request.kind === "hold")
        return { held: await this.hold(ctx, scope, request.registration) };
      return { pages: await Page.carried(ctx, await this.open(ctx, scope, request)) };
    }
    if (request.pageIds.length > PAGE_BATCH) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `An embedded page re-run takes at most ${PAGE_BATCH} pages.`,
      );
    }
    const { epoch, pages } = await ctx.runQuery(rows.read, { ...scope, pageIds: request.pageIds });
    if (epoch !== request.epoch) return { kind: "epoch", epoch };
    const results: PageResult[] = [];
    for (const [index, page] of pages.entries()) {
      const pageId = request.pageIds[index] ?? "";
      if (page === null) results.push({ pageId, closed: true });
      else
        results.push(
          ...(await this.rerun(
            ctx,
            scope,
            request.runtime,
            page,
            request.bases[index] ?? null,
            request.watch === true,
          )),
        );
    }
    return { pages: await Page.carried(ctx, results) };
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

  /** Opens a page, in the pieces `tile` leaves, and registers what they read. */
  private async open(ctx: Ctx, scope: Scope, request: OpenRequest): Promise<PageResult[]> {
    const pieces = await this.opened(ctx, scope, request);
    const ids = await ctx.runMutation(this.installation.component.rows.write, {
      ...scope,
      pages: pieces.map(({ input }) => Page.held(input, request.watch === true)),
    });
    return await this.answers(ctx, request.runtime, pieces, ids, new Map(), []);
  }

  /** The pieces an open tiles its page into, read at `ctx`'s snapshot. */
  private async opened(ctx: Reader, scope: Scope, request: OpenRequest) {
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
    if (cursor !== null && request.after !== undefined) {
      const {
        pages: [before],
      } = await ctx.runQuery(this.installation.component.rows.read, {
        ...scope,
        pageIds: [request.after],
      });
      if (before?.endCursor === cursor && typeof before.edge === "object") {
        near = before.edge ?? undefined;
        order = before.order;
      }
    }
    const boundary = cursor === null ? request.boundary : StartCursor.decode(cursor).boundary;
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
    return await this.tile(ctx, span, count, OPEN_PIECES, pin ?? undefined);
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
            : {
                pageId,
                base: piece.input.base,
                members: piece.run.rows.map(({ table, rowId }) => ({ table, rowId })),
                ...(await this.answer(ctx, runtime, piece, prior)),
                ...piece.part,
              },
      );
    }
    return results;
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
    if (!(await ctx.runQuery(rows.keyed, {}))) {
      // No registration is granted before the deployment has a key, which the hold this answer
      // asks for makes: the read runs no page and answers each closed, and the replica opens it
      // again once the hold is answered.
      const named = request.kind === "open" ? [""] : request.pageIds;
      return {
        pages: named.map((pageId) => ({ pageId, closed: true as const })),
        registration: { scope, grant: "", groups: named.map((closed) => ({ closed })) },
      };
    }
    const groups: Registration["groups"] = [];
    const pages: PageResult[] = [];
    if (request.kind === "open") {
      const epoch = await ctx.runQuery(rows.epoch, {});
      if (epoch !== request.epoch) return { kind: "epoch", epoch };
      const pieces = await this.opened(ctx, scope, request);
      const answered = await this.answers(ctx, request.runtime, pieces, [], new Map(), []);
      groups.push({ pages: Page.registered(pieces, answered) });
      pages.push(...answered);
    } else {
      if (request.pageIds.length > PAGE_BATCH) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `An embedded page re-run takes at most ${PAGE_BATCH} pages.`,
        );
      }
      const { epoch, pages: held } = await ctx.runQuery(rows.read, {
        ...scope,
        pageIds: request.pageIds,
      });
      if (epoch !== request.epoch) return { kind: "epoch", epoch };
      for (const [index, page] of held.entries()) {
        const pageId = request.pageIds[index] ?? "";
        if (page === null) {
          groups.push({ closed: pageId });
          pages.push({ pageId, closed: true });
          continue;
        }
        const { pieces, prior, removed } = await this.reread(
          ctx,
          page,
          request.bases[index] ?? null,
        );
        const answered = await this.answers(ctx, request.runtime, pieces, [], prior, removed);
        groups.push({ replaces: page._id, pages: Page.registered(pieces, answered) });
        pages.push(...answered);
      }
    }
    const digest = hashValue(Domain.VALUE, { scope, groups });
    const grant = (await ctx.runQuery(rows.sign, { ...scope, digest })) ?? "";
    const sent = groups.map((group) =>
      "closed" in group
        ? group
        : { ...group, pages: group.pages.map(({ members: _held, ...page }) => page) },
    );
    return { pages: await Page.carried(ctx, pages), registration: { scope, grant, groups: sent } };
  }

  /**
   * Each piece as the read registers it: its record, its members as the replica rebuilds them
   * from the piece's answer (`registeredValidator`), and no holder.
   */
  private static registered(pieces: ReadonlyArray<Piece>, answered: PageResult[]): Registered[] {
    return pieces.map(({ input }, index) => {
      const answer = answered[index];
      const { members: _read, ...page } = Page.held(input, true);
      if (answer === undefined || !("members" in answer)) return { ...page, members: [] };
      const carried = new Map(
        answer.changes.map((change) => [
          memberKey(change.table, change.rowId),
          change.hash ?? change.plainHash,
        ]),
      );
      return {
        ...page,
        members: answer.members.map(({ table, rowId }) => {
          const hash = carried.get(memberKey(table, rowId));
          return hash === undefined ? { table, id: rowId } : { table, id: rowId, hash };
        }),
      };
    });
  }

  /**
   * Writes the page records a read tiled, holder-less: it reads only the pages it replaces, never
   * a row the read did, so it never races a writer. Answers each piece's page, or that it closed.
   */
  private async hold(ctx: Ctx, scope: Scope, registration: Registration): Promise<Held[]> {
    const read = registration.scope;
    if (
      read.replicaId !== scope.replicaId ||
      read.epoch !== scope.epoch ||
      read.identity !== scope.identity
    ) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "An embedded page registration belongs to another replica.",
      );
    }
    const { rows } = this.installation.component;
    const held: Held[] = [];
    const digest = hashValue(Domain.VALUE, { scope: read, groups: registration.groups });
    if (!(await ctx.runMutation(rows.redeem, { ...scope, digest, grant: registration.grant }))) {
      // An ungranted registration writes nothing: each page it names answers closed, and a page it
      // re-ran is closed here too, so the replica opens its entries again and reads them granted.
      for (const group of registration.groups) {
        if ("closed" in group) {
          held.push({ pageId: group.closed, closed: true });
          continue;
        }
        if (group.replaces !== undefined)
          await ctx.runMutation(rows.close, { ...scope, pageId: group.replaces });
        for (const _ of group.pages) held.push({ pageId: group.replaces ?? "", closed: true });
      }
      return held;
    }
    for (const [index, group] of registration.groups.entries()) {
      if ("closed" in group) {
        held.push({ pageId: group.closed, closed: true });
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
      const ids = await ctx.runMutation(this.installation.component.rows.write, {
        ...scope,
        ...(group.replaces === undefined ? {} : { replaces: group.replaces }),
        pages: group.pages.map((page) => Page.held(Page.hashed(page, prior), true)),
        grant: `${digest}:${index}`,
      });
      for (const [index] of group.pages.entries()) {
        held.push({ pageId: ids[index] ?? "" });
      }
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
   * The pieces `span` is held in, `rows` long when a count bounds it: it is read `PAGE_ROWS` at a
   * time from its start, each run a piece, until a run reaches its end (the count, the range's
   * end, the pinned end it may read past, or the row `pin` names, which each run counts its rows
   * up to); the runs that fit twice `PAGE_ROWS` with that last one are run again as one final
   * piece, pinned where the span ends. A run that holds the pin's row before its last is read
   * again to exactly it, and a pin no run can count to (the handler refuses to, or it stands
   * before the span) bounds nothing: the span is held by its count. A span longer than `budget`
   * pieces holds `budget` of them and leaves the rest as one pending page, owing what is left of
   * the count. Each row is read at most twice, but for the run read again to the pin's row, and
   * no run starts before the span does, so a tiling costs what it covers. A span whose end is
   * pinned is run once to its end, as Convex runs a page with its `endCursor` again, and tiled only
   * when that run holds more rows than one piece does.
   */
  private async tile(
    ctx: Reader,
    span: Span,
    rows: number | undefined,
    budget: number,
    pin?: Boundary,
  ): Promise<Piece[]> {
    return await Promise.all(
      (await this.pieces(ctx, span, rows, budget, pin)).map(async (piece) => {
        if ("input" in piece) return piece;
        const { run } = piece;
        const part = resultPart(run.result, run.rows);
        const named = await this.named(ctx, run.rows);
        return {
          input: this.piece(piece.span, run, piece.endCursor, part, named),
          run,
          named,
          part,
        };
      }),
    );
  }

  /** The runs `tile` holds `span` in, each with where it ends, before any is hashed. */
  private async pieces(
    ctx: Reader,
    span: Span,
    rows: number | undefined,
    budget: number,
    pin: Boundary | undefined,
  ): Promise<Array<Tiled | { input: PageInput }>> {
    if (span.end !== undefined && rows === undefined && pin === undefined) {
      const run = await this.run(ctx, span, undefined);
      if (run.refused === undefined && run.count <= 2 * PAGE_ROWS)
        return [{ span, run, endCursor: span.end.endCursor }];
    }
    const runs: Array<{ span: Span; run: Run }> = [];
    let at: Span = { ...span, end: undefined };
    let left = rows;
    let last: Run | undefined;
    let pinned = pin;
    let found: Span["end"];
    const asked = record(span.args.paginationOpts)?.numItems;
    const size = typeof asked === "number" ? Math.min(asked, PAGE_ROWS) : PAGE_ROWS;
    const meter = new Meter(ctx);
    let before = await meter.used();
    let most: Partial<Usage> = {};
    for (;;) {
      const numItems = left === undefined || pinned !== undefined ? size : Math.min(left, size);
      const run = await this.run(ctx, at, numItems, { measure: pinned });
      const after = await meter.used();
      most = Meter.most(most, before, after);
      before = after;
      if (pinned !== undefined) {
        const { measured } = run;
        if (measured === undefined || run.refused !== undefined) pinned = undefined;
        else if (measured.reached || measured.rows < run.count) {
          const previous = measured.rows === 0 ? runs.pop() : undefined;
          const ending =
            previous?.run ??
            (measured.rows === 0
              ? undefined
              : measured.rows === run.count
                ? run
                : await this.run(ctx, at, measured.rows));
          found = ending === undefined ? undefined : Page.ending(ending);
          if (found !== undefined && ending !== undefined) {
            if (previous !== undefined) at = previous.span;
            last = ending;
            break;
          }
          if (previous !== undefined) runs.push(previous);
          pinned = undefined;
        }
      }
      const { paged, continueCursor } = run;
      if (
        paged === undefined ||
        continueCursor === null ||
        run.refused !== undefined ||
        run.isDone ||
        run.count === 0 ||
        (pinned === undefined && left !== undefined && run.count >= left) ||
        (span.end !== undefined && Page.reaches(paged, span.end))
      ) {
        last = run;
        break;
      }
      runs.push({ span: at, run });
      left = left === undefined ? undefined : left - run.count;
      at = { ...at, cursor: continueCursor, order: paged.order, near: paged.edge ?? undefined };
      if (runs.length === budget) break;
      // The next run, and the final piece read again over up to two runs' rows, must fit what the
      // transaction has left of Convex's limits; the rest of the span is left pending.
      if (!(await meter.reserve(Meter.plus(Meter.plus(most, most), Meter.plus(most, Meter.CALL)))))
        break;
    }
    const whole = ({ span: piece, run }: { span: Span; run: Run }): Tiled => ({
      span: piece,
      run,
      endCursor: run.continueCursor,
    });
    if (last === undefined) {
      return [
        ...runs.map(whole),
        { input: this.pending({ ...at, end: span.end }, at.order ?? "asc", left) },
      ];
    }
    const exact =
      span.end === undefined &&
      found === undefined &&
      (last.paged === undefined ||
        last.continueCursor === null ||
        last.refused !== undefined ||
        last.isDone ||
        (left !== undefined && last.count >= left));
    let tail = runs.length;
    let rest = last.count;
    while (tail > 0 && rest + (runs[tail - 1]?.run.count ?? 0) <= 2 * PAGE_ROWS) {
      tail -= 1;
      rest += runs[tail]?.run.count ?? 0;
    }
    const { paged, continueCursor, isDone } = last;
    const end =
      span.end ??
      found ??
      (!exact || isDone || paged === undefined || continueCursor === null
        ? undefined
        : {
            endCursor: continueCursor,
            far: paged.order === "asc" ? paged.hi : paged.lo,
            edge: paged.edge,
          });
    const head = runs.slice(0, tail).map(whole);
    if (end === undefined || (exact && tail === runs.length)) {
      // A tail that reaches the range's end has no end to pin, so it merges only into one run the
      // device's own `numItems` reads to that end; otherwise its pieces stay as they were read.
      const most = Math.min(2 * PAGE_ROWS + 1, typeof asked === "number" ? asked : Infinity);
      if (tail < runs.length && rest <= most) {
        const merged = runs[tail]?.span ?? at;
        const final = await this.run(ctx, merged, most);
        if (final.isDone && final.refused === undefined) {
          return [...head, { span: merged, run: final, endCursor: null }];
        }
      }
      const endCursor = last.isDone ? null : last.continueCursor;
      return [...head, ...runs.slice(tail).map(whole), { span: at, run: last, endCursor }];
    }
    const merged = { ...(runs[tail]?.span ?? at), end };
    const final = await this.run(ctx, merged, undefined);
    return [...head, { span: merged, run: final, endCursor: end.endCursor }];
  }

  /** The end a run that stops at a pinned row gives a span: past its last row. */
  private static ending(run: Run): Span["end"] {
    const { paged, continueCursor } = run;
    if (paged === undefined || continueCursor === null || run.refused !== undefined)
      return undefined;
    const far = paged.order === "asc" ? paged.hi : paged.lo;
    return { endCursor: continueCursor, far, edge: paged.edge };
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

  /** Runs a held page again over its span, in the pieces `tile` leaves. */
  private async rerun(
    ctx: Ctx,
    scope: Scope,
    runtime: PageRequest["runtime"],
    page: HeldPage,
    base: number | null,
    watch: boolean,
  ): Promise<PageResult[]> {
    const { pieces, prior, removed } = await this.reread(ctx, page, base);
    const ids = await ctx.runMutation(this.installation.component.rows.write, {
      ...scope,
      replaces: page._id,
      pages: pieces.map(({ input }) => Page.held(input, watch)),
    });
    return await this.answers(ctx, runtime, pieces, ids, prior, removed);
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
      epoch,
      pages: [page],
    } = await ctx.runQuery(rows.read, { ...scope, pageIds: [request.pageId] });
    if (epoch !== request.epoch) return { kind: "epoch", epoch };
    const pageId = request.pageId;
    if (page === null || page === undefined) return { pageId, closed: true };
    if (page.dirty && page.members.length === 0) return { pageId, split: true };
    const { pieces, prior, removed } = await this.reread(ctx, page, page.base, true);
    const [only] = pieces;
    if (pieces.length !== 1 || only?.run === undefined) return { pageId, split: true };
    const { run, part } = only;
    if (run.refused !== undefined) return { pageId, ...Page.refused(run.refused), removed };
    if (run.continueCursor !== page.endCursor && page.endCursor !== null) {
      return { pageId, split: true };
    }
    return {
      pageId,
      base: page.base,
      ...(await this.answer(ctx, request.runtime, only, prior)),
      ...(part.resultHash === page.result ? {} : part),
      removed,
    };
  }

  /** The span a held page covers. */
  private static span(page: HeldPage): Span {
    const order = page.order ?? "asc";
    const far = order === "asc" ? page.hi : page.lo;
    return {
      query: page.query,
      args: record(page.args) ?? {},
      cursor: page.cursor,
      ...(page.boundary === undefined ? {} : { boundary: page.boundary }),
      ...(page.built === undefined ? {} : { built: page.built }),
      order: page.order,
      near: order === "asc" ? page.lo : page.hi,
      end:
        page.endCursor === null || far === undefined
          ? undefined
          : { endCursor: page.endCursor, far, edge: page.edge ?? null },
    };
  }

  /** A held page's span run again, and what it held that the run no longer returns. */
  /**
   * `page` run again over its span: its pieces, the first at a base no replica holding `page` can
   * hold, the members a replica holding `page` at `base` holds (none at another base, so every
   * body goes), and the rows the pieces no longer return.
   */
  private async reread(ctx: Reader, page: HeldPage, base: number | null, watch = false) {
    const span = Page.span(page);
    const pieces = (
      await this.tile(ctx, watch ? { ...span, watch: true as const } : span, page.rows, MAX_PIECES)
    ).map((piece, index) =>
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

  /** A page as it is written: a watched one registers no holder, so no write fans to it. */
  private static held(input: PageInput, watch: boolean): PageInput {
    return watch ? { ...input, holders: [] } : input;
  }

  /**
   * Runs the page's query over `span`, asking `numItems` rows unless the span is pinned, and
   * counting its rows up to `measure` when one is named.
   */
  private async run(
    ctx: Reader,
    span: Span,
    numItems: number | undefined,
    { measure }: { measure?: Boundary } = {},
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
        reads: [],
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
              cursor: span.cursor === null ? null : StartCursor.decode(span.cursor).cursor,
              numItems: numItems ?? options.numItems,
              ...(span.end === undefined
                ? {}
                : { endCursor: StartCursor.decode(span.end.endCursor).cursor }),
            },
          };
    const { rows, reads, refused, start, measured, ...ran } = await invokeQueryCapture(
      ctx,
      this.installation.component,
      span.query,
      args,
      PAGE_LIMITS,
      true,
      span.boundary,
      measure,
      span.built,
      span.watch === true,
    );
    const answered = record(ran.result);
    const continueCursor =
      typeof answered?.continueCursor === "string"
        ? StartCursor.encode(answered.continueCursor, span.boundary)
        : null;
    const result =
      answered === undefined || continueCursor === null
        ? ran.result
        : { ...answered, continueCursor };
    const isDone = answered?.isDone !== false;
    let paged: Run["paged"];
    let count = 0;
    const resolved = reads.map((read) => {
      if (read.page === undefined) return read;
      const { order } = read.page;
      count = read.page.rows;
      const asc = order === "asc";
      const near = span.cursor === null ? (start?.near ?? undefined) : span.near;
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
    // A page whose reads cannot be registered is refused, typed and naming the limit, before the
    // write that would cross it. Its watch's run still read them, so Convex runs the watch again,
    // and the page answers anew, once what it read changes.
    const oversize =
      refused === undefined
        ? Pages.oversize(
            resolved.map(({ topic, table, lo, hi }) => ({ topic, table, lo, hi })),
            resolved.flatMap(({ shape }) => (shape === undefined ? [] : [shape])),
          )
        : undefined;
    if (oversize !== undefined) {
      return {
        span,
        numItems,
        result: null,
        rows: [],
        reads: [],
        paged,
        count,
        continueCursor,
        isDone,
        refused: { message: oversize, code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded" },
      };
    }
    return {
      span,
      numItems,
      result,
      rows,
      reads: resolved,
      paged,
      count,
      continueCursor,
      isDone,
      ...(refused === undefined ? {} : { refused }),
      ...(start === undefined ? {} : { start }),
      ...(measured === undefined ? {} : { measured }),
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
      built: Page.built(run.rows),
      dirty: false,
      holders: run.reads.map(({ topic, table, lo, hi }) => ({ topic, table, lo, hi })),
      shapes: run.reads.flatMap(({ shape }) => (shape === undefined ? [] : [shape])),
    };
  }

  /** The rest of a tiling too long for one mutation: held dirty, with nothing registered yet. */
  private pending(span: Span, order: Order, rows: number | undefined): PageInput {
    return {
      query: span.query,
      args: span.args,
      cursor: span.cursor,
      ...(span.boundary === undefined ? {} : { boundary: span.boundary }),
      endCursor: span.end?.endCursor ?? null,
      ...this.bounds(span, order),
      ...(rows === undefined ? {} : { rows }),
      members: [],
      base: 0,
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
    const sent = run.rows.flatMap((row, index) => {
      const held = named.rows[index];
      return held !== undefined && prior.get(memberKey(row.table, row.rowId))?.hash !== held.hash
        ? [{ row, ...held }]
        : [];
    });
    return {
      ...completeQueryRows(runtime, sent),
      files: await this.files(ctx, sent, named.stored),
      continueCursor: run.continueCursor,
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
  private static built(rows: readonly QueryRow[]): string[] {
    const read = new Set<string>();
    for (const row of rows)
      for (const field of row.disclosedFields ?? row.mergeFields)
        read.add(memberKey(row.table, field));
    return [...read].sort();
  }
}
