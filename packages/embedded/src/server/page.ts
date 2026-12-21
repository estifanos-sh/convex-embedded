import { v, type Infer } from "convex/values";
import { EMBEDDED_ERROR_CODES, builtData, hostedError } from "../lib/error";
import { type GenericQueryCtx, type GenericDataModel } from "convex/server";

import { LIMITS } from "../lib/limits";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { record } from "../lib/record";
import type { Installation } from "./installation";
import { pageRowsValidator, resultPartValidator, type Answered } from "./answer";
import { invokeQueryCapture, type Refused, unplaced } from "./query";
import { Bounds } from "./bounds";
import type { Queries } from "./queries";
import { Paged } from "./paged";
import type { Results } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Disclose } from "../../../../docs/spec/fields/feeds.yaml";
import type {
  Caller,
  Fingerprint,
  Lean,
  Reduced,
  Stateless,
  Transport as TransportLaw,
  Watch,
  Withheld,
} from "../../../../docs/spec/sync/pages.yaml";
import type { Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Refused as Reset } from "../../../../docs/spec/sync/reset.md";
import type { Scope } from "../../../../docs/spec/sync/peers.yaml";
import type { Unplaced } from "../../../../docs/spec/queries/watches.yaml";

const rowValidator = () => v.object({ table: v.string(), rowId: v.string() });

/** {@link TransportLaw}, {@link Watch}, {@link Scope} */
export const readRequestValidator = () =>
  v.object({
    kind: v.literal("open"),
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

/** {@link Stateless}, {@link Withheld} */
export const readAnsweredValidator = () =>
  v.union(
    v.object({ ...pageRowsValidator().fields, ...resultPartValidator().fields }),
    refusedValidator(),
    v.object({
      withheld: v.string(),
      code: v.string(),
      refusal: v.optional(v.string()),
    }),
  );

type Reader = GenericQueryCtx<GenericDataModel>;
type Request = Infer<ReturnType<typeof readRequestValidator>>;
type Read = Infer<ReturnType<typeof readAnsweredValidator>>;

/** {@link Stateless}, {@link Watch}, {@link Single} */
export class Page {
  constructor(
    private readonly installation: Installation,
    /** {@link Reduced} */
    private readonly queries: Queries,
  ) {}

  /** {@link TransportLaw}, {@link Reset} */
  async serve(
    ctx: Reader,
    name: string,
    args: Record<string, unknown>,
    request: Request,
  ): Promise<Read> {
    const { page } = this.installation.component.rows;
    const bounds = new Bounds(ctx, page, await ctx.runQuery(page, {}));
    /** {@link Unplaced} */
    const missing = unplaced(this.installation.manifest, name, "query");
    if (missing !== undefined) return Page.refused(missing);
    try {
      const { answered, refused, bytes } = await invokeQueryCapture(
        bounds.observe(ctx),
        this.installation.component,
        name,
        args,
        request.scoped === undefined ? {} : { scoped: request.scoped },
        this.queries,
        await bounds.ring(),
      );
      if (refused !== undefined) return await Page.carried(ctx, Page.refused(refused), bytes ?? 0);
      if (answered === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "A page's run answered no page.");
      return await this.paged(ctx, bounds, answered);
    } catch (error) {
      const why = Page.failed(error);
      if (why === undefined) throw error;
      return why;
    }
  }

  /** {@link Results} */
  private static async carried(
    ctx: Reader,
    page: ReturnType<typeof Page.refused>,
    bytes: number,
  ): Promise<Read> {
    if (page.data === undefined) return page;
    const size = bytes + DocumentSize.value(page.data);
    if (size <= LIMITS.functionResultBytes) return page;
    const { name } = await ctx.meta.getFunctionMetadata();
    const { data: _dropped, ...refused } = page;
    return { ...refused, refused: Limit.result(name, size) };
  }

  /** {@link Lean} */
  private async paged(ctx: Reader, bounds: Bounds, answered: Answered): Promise<Read> {
    const { part } = answered;
    if (part === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A page's run answered no part of its result.");
    return { ...(await this.answer(ctx, bounds, answered)), ...part };
  }

  private static failed(
    error: unknown,
  ): { withheld: string; code: string; refusal?: string } | undefined {
    const data = record(builtData(error));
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

  private static refused({ message, ...typed }: Refused) {
    return { refused: message, ...typed };
  }

  /** {@link Fingerprint}, {@link Disclose}, {@link Caller} */
  private async answer(ctx: Reader, bounds: Bounds, { changes, files }: Answered) {
    const capped = changes.some((row) => typeof row !== "string" && (row.merged?.length ?? 0) > 0);
    const upTo = capped ? ctx.meta.getSnapshotTs() : 0n;
    const identity = capped ? await bounds.identity(ctx) : undefined;
    const seal = capped ? await bounds.caps() : undefined;
    return {
      changes: Paged.encode(
        changes.map((row) => {
          if (typeof row === "string") return row;
          const { merged, ...change } = row;
          if (seal === undefined || merged === undefined || merged.length === 0) return change;
          const sealing = seal.row(identity, row);
          return {
            ...change,
            caps: merged.map(({ field, digest }) => ({
              field,
              cap: sealing.field(field, upTo, digest),
              upTo,
            })),
          };
        }),
      ),
      files: Paged.encode(files),
    };
  }
}
