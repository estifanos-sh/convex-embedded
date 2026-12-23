import type { GenericDataModel, GenericQueryCtx } from "convex/server";
import { Loaded } from "../component/loaded";
import { v, type Infer } from "convex/values";

import { Meter } from "../component/meter";
import { Value } from "../client/value";
import { builtData, redacted } from "../lib/error";
import { record } from "../lib/record";
import { LIMITS } from "../lib/limits";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { Answer, askValidator, type Answered } from "./answer";
import { type Bounds, keysValidator } from "./bounds";
import type { Evaluation } from "./evaluation";
import { componentIdentity, type QueryRun, type Ran, type transportResultValidator } from "./query";
import { Transport } from "./transport";
import type { Results } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Replaced } from "../../../../docs/spec/errors/redaction.yaml";
import type { Reduced, Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";

export type QueryTransport = Infer<ReturnType<typeof transportValidator>>;
export type QueryTransportResult = Infer<ReturnType<typeof transportResultValidator>>;

export const transportValidator = () =>
  v.object({
    installation: v.string(),
    stack: v.array(v.string()),
    page: v.optional(v.boolean()),
    keys: v.optional(keysValidator()),
    /** docs/spec/sync/pages.yaml, Reduced */
    ask: v.optional(askValidator()),
  });

/** {@link TransportLaw} */
export class Queried {
  constructor(
    private readonly run: QueryRun,
    private readonly visibility: "public" | "internal",
    private readonly name: string,
  ) {}

  /** {@link Reduced} */
  async inline(
    called: GenericQueryCtx<GenericDataModel>,
    transport: QueryTransport,
    authored: unknown,
    evaluation: Evaluation,
    bounds: Bounds,
  ): Promise<QueryTransportResult> {
    const { meta } = called;
    const getTransactionMetrics = async () =>
      Meter.less(await meta.getTransactionMetrics(), Meter.CALL);
    return await this.#handle(
      { ...called, meta: { ...meta, getTransactionMetrics } },
      transport,
      authored,
      evaluation,
      bounds,
    );
  }

  async #ran(
    called: GenericQueryCtx<GenericDataModel>,
    transport: QueryTransport,
    authored: unknown,
    evaluation: Evaluation,
    bounds: Bounds,
  ): Promise<
    { ran: Ran; ctx: GenericQueryCtx<GenericDataModel>; name: string } | "foreign" | "cycle"
  > {
    const { installation } = this.run;
    const ctx = Transport.ctx(
      Meter.guard(
        called,
        new Loaded(called.meta, installation.loads, { kind: "handed", mask: "" }),
      ),
      this.visibility,
      this.name,
    );
    const { name } = await ctx.meta.getFunctionMetadata();
    if (transport.stack.includes(name)) return "cycle";
    if (componentIdentity(installation.component) !== transport.installation) return "foreign";
    const stack = [...transport.stack, name];
    return {
      ran: await this.run.carried(ctx, authored, transport, stack, evaluation, undefined, bounds),
      ctx,
      name,
    };
  }

  async #handle(
    called: GenericQueryCtx<GenericDataModel>,
    transport: QueryTransport,
    authored: unknown,
    evaluation: Evaluation,
    bounds: Bounds,
  ): Promise<QueryTransportResult> {
    const { installation } = this.run;
    const held = await this.#ran(called, transport, authored, evaluation, bounds);
    if (typeof held === "string") return { embeddedResult: "ineligible", reason: held };
    const { ctx, name } = held;
    let { ran } = held;
    let answered: Answered | undefined;
    if (ran.kind === "returned" && transport.ask !== undefined) {
      try {
        const held = ran.capture.read(ran.value);
        const returned = ran.capture.returned(ran.value, held);
        answered = await new Answer(ctx, installation).read(
          ran.value,
          ran.capture.derived(held.filter((row) => returned.has(row))),
          held.flatMap((row) => (returned.has(row) ? [] : [row.kind === "read" ? row : row.row])),
          ran.capture.minted,
          { ...transport.ask, withheld: await bounds.withheld(ctx, transport.ask.withheld) },
        );
      } catch (thrown) {
        ran = {
          kind: "thrown",
          error: (await new Meter(ctx).refuse(thrown)) ?? thrown,
          capture: ran.capture,
        };
      }
    }
    if (ran.kind === "thrown") {
      const { error } = ran;
      return await evaluation.run(() => {
        const embedded = builtData(error) !== undefined;
        const disclosed = redacted(error);
        const kept = "data" in disclosed ? carried(name, disclosed.data) : {};
        return {
          embeddedResult: "refused" as const,
          message: disclosed.message,
          ...kept,
          ...(embedded || kept.embedded === true ? { embedded: true as const } : {}),
        };
      });
    }
    const result = record(ran.value);
    return {
      embeddedResult: "answered",
      ...(answered === undefined ? {} : { answered }),
      continueCursor: typeof result?.continueCursor === "string" ? result.continueCursor : null,
      isDone: result?.isDone !== false,
      ...(ran.capture.paging === undefined ? {} : { paged: true as const }),
    };
  }
}

/** {@link Replaced} */
function errorData(data: unknown): { data?: string } {
  try {
    return { data: JSON.stringify(Value.json(data)) };
  } catch {
    return {};
  }
}

/** {@link Results} */
function carried(name: string, data: unknown): { data?: string; embedded?: true } {
  const kept = errorData(data);
  if (kept.data === undefined) return kept;
  const bytes = DocumentSize.value(kept.data);
  if (bytes <= LIMITS.functionResultBytes) return kept;
  const message = Limit.result(name, bytes);
  return {
    ...errorData({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", message }),
    embedded: true,
  };
}
