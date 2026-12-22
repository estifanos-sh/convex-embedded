import { v, type Infer } from "convex/values";
import { EMBEDDED_ERROR_CODES, builtData, hostedError } from "../lib/error";
import { type GenericQueryCtx, type GenericDataModel } from "convex/server";

import { record } from "../lib/record";
import type { Installation } from "./installation";
import { askValidator, pageRowsValidator, resultPartValidator, type Answered } from "./answer";
import { invokeQueryCapture, type Refused, unplaced } from "./query";
import { Bounds } from "./bounds";
import { Evaluation } from "./evaluation";
import type { Queries } from "./queries";
import { Value } from "../client/value";
import { type Chunk, Chunks, drawnValidator } from "./chunks";
import { EntropyStream } from "../lib/entropy";
import { Hasher, Hex } from "../lib/digest";
import { Keyed } from "../lib/domain";
import { canonicalText } from "../lib/hash";
import { Seal } from "../lib/seal";
import { u64 } from "../component/sequenced/bytes";
import type { Capability, Compared } from "../../../../docs/spec/fields/disclosure.yaml";
import { getWallTime } from "../lib/time";
import type { Disclose } from "../../../../docs/spec/fields/feeds.yaml";
import type {
  Caller,
  Chunked,
  Fingerprint,
  Lean,
  Reduced,
  Stateless,
  Transport as TransportLaw,
  Watch,
  Withheld,
} from "../../../../docs/spec/sync/pages.yaml";
import type { Pass, Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Refused as Reset } from "../../../../docs/spec/sync/reset.md";
import type { Scope } from "../../../../docs/spec/sync/peers.yaml";
import type { Unplaced } from "../../../../docs/spec/queries/watches.yaml";

/** {@link TransportLaw}, {@link Watch}, {@link Scope}, {@link Chunked} */
export const readRequestValidator = () =>
  v.object({
    kind: v.literal("open"),
    ...askValidator().fields,
    /** {@link Chunked} */
    chunk: v.optional(v.number()),
    /** {@link Chunked}, {@link Pass} */
    drawn: v.optional(drawnValidator()),
  });

const refusedValidator = () =>
  v.object({
    refused: v.string(),
    code: v.optional(v.string()),
    refusal: v.optional(v.string()),
    data: v.optional(v.string()),
  });

/** {@link Stateless}, {@link Withheld}, {@link Chunked} */
export const readAnsweredValidator = () =>
  v.union(
    v.object({
      ...pageRowsValidator().fields,
      ...resultPartValidator().fields,
      /** {@link Chunked} */
      result: v.string(),
    }),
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

  /** {@link TransportLaw}, {@link Reset}, {@link Chunked}, {@link Pass} */
  async serve(
    ctx: Reader,
    name: string,
    args: Record<string, unknown>,
    request: Request,
  ): Promise<Chunk> {
    const { page } = this.installation.component.rows;
    const bounds = new Bounds(ctx, page, await ctx.runQuery(page, {}));
    const asked = request.drawn;
    if (
      asked !== undefined &&
      (!Number.isSafeInteger(asked.clock) ||
        asked.clock < 0 ||
        !/^(0|[1-9][0-9]{0,19})$/.test(asked.upTo))
    )
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A read's seed or clock is not its open's.");
    const seed = asked?.seed ?? Hex.encode(globalThis.crypto.getRandomValues(new Uint8Array(16)));
    const clock = asked?.clock ?? Math.trunc(getWallTime());
    const upTo = asked === undefined ? ctx.meta.getSnapshotTs() : BigInt(asked.upTo);
    const answer = await this.#answer(ctx, bounds, name, args, request, { seed, clock, upTo });
    const caller = bounds.observed;
    const chunk = Chunks.encode(answer, request.chunk ?? 0);
    if (asked !== undefined) {
      const mac = await Page.#mac(ctx, bounds, name, args, request, chunk.digest, asked);
      /** {@link Compared} */
      let difference = (mac.length ^ asked.mac.length) | Number(asked.caller !== caller);
      for (let at = 0; at < mac.length; at += 1)
        difference |= mac.charCodeAt(at) ^ asked.mac.charCodeAt(at);
      if (difference !== 0)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A read's seed or clock is not its open's.");
      return { ...chunk, drawn: asked };
    }
    if (chunk.chunks === 1) return chunk;
    const minted = { seed, clock, upTo: upTo.toString(), caller };
    const drawn = {
      ...minted,
      mac: await Page.#mac(ctx, bounds, name, args, request, chunk.digest, minted),
    };
    return { ...chunk, drawn };
  }

  /** {@link Chunked}, {@link Pass} */
  static async #mac(
    this: void,
    ctx: Reader,
    bounds: Bounds,
    name: string,
    args: Record<string, unknown>,
    { chunk: _chunk, drawn: _drawn, ...open }: Request,
    digest: string,
    { seed, clock, upTo, caller }: { seed: string; clock: number; upTo: string; caller: boolean },
  ): Promise<string> {
    const { caps } = await bounds.ring();
    const sealed = Hasher.keyed(Keyed.DRAWN, new Uint8Array(caps))
      .text(seed)
      .fixed(u64(BigInt(clock)))
      .fixed(u64(BigInt(upTo)))
      .text(name)
      .text(canonicalText(Value.convexJson(args)))
      .text(canonicalText(Value.convexJson(open)))
      .text(caller ? `1${(await ctx.auth.getUserIdentity())?.tokenIdentifier ?? ""}` : "0")
      .text(digest)
      .finish();
    return Hex.encode(sealed.subarray(0, Seal.BYTES));
  }

  async #answer(
    ctx: Reader,
    bounds: Bounds,
    name: string,
    args: Record<string, unknown>,
    request: Request,
    { seed, clock, upTo }: { seed: string; clock: number; upTo: bigint },
  ): Promise<Read> {
    /** {@link Unplaced} */
    const missing = unplaced(this.installation.manifest, name, "query");
    if (missing !== undefined) return Page.refused(missing);
    try {
      const { answered, refused } = await invokeQueryCapture(
        bounds.observe(ctx),
        this.installation.component,
        name,
        args,
        {
          ...(request.scoped === undefined ? {} : { scoped: request.scoped }),
          ...(request.withheld === undefined ? {} : { withheld: request.withheld }),
        },
        this.queries,
        new Evaluation(EntropyStream.seeded(seed), clock, upTo),
        await bounds.ring(),
      );
      if (refused !== undefined) return Page.refused(refused);
      if (answered === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "A page's run answered no page.");
      return await this.paged(ctx, bounds, answered, upTo);
    } catch (error) {
      const why = Page.failed(error);
      if (why === undefined) throw error;
      return why;
    }
  }

  /** {@link Lean} */
  private async paged(
    ctx: Reader,
    bounds: Bounds,
    answered: Answered,
    upTo: bigint,
  ): Promise<Read> {
    const { part } = answered;
    if (part === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A page's run answered no part of its result.");
    return {
      ...(await this.answer(ctx, bounds, answered, upTo)),
      ...part,
      result: JSON.stringify(Value.convexJson(part.result)),
    };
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

  /** {@link Fingerprint}, {@link Disclose}, {@link Caller}, {@link Capability} */
  private async answer(ctx: Reader, bounds: Bounds, { changes, files }: Answered, upTo: bigint) {
    if (!changes.some((row) => (row.merged?.length ?? 0) > 0))
      return { changes: changes.map(({ merged: _none, ...rest }) => rest), files };
    const identity = await bounds.identity(ctx);
    const seal = await bounds.caps();
    return {
      changes: changes.map((row) => {
        const sealing = seal.row(identity, row);
        return Page.#wire(row, (field, digest) => sealing.tag(field, upTo, digest));
      }),
      files,
      upTo,
    };
  }

  /** {@link Lean} */
  static #wire(
    this: void,
    change: Answered["changes"][number],
    sealed: (field: string, digest: string) => string,
  ) {
    const { merged, ...rest } = change;
    if (merged === undefined || merged.length === 0) return rest;
    return {
      ...rest,
      caps: merged.map(({ field, digest }) => ({ field, tag: sealed(field, digest) })),
    };
  }
}
