import type { GenericDataModel, GenericQueryCtx } from "convex/server";
import { v, type Infer, type Value as ConvexValue } from "convex/values";

import { Meter } from "../component/meter";
import { Value } from "../client/value";
import { validateJson } from "../client/validate";
import { builtData, hostedError, inadmissible, redacted } from "../lib/error";
import { record } from "../lib/record";
import { LIMITS } from "../lib/limits";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { Answer, askValidator, type Answered } from "./answer";
import { keysValidator } from "./bounds";
import type { Capture } from "./capture";
import type { Queries } from "./queries";
import {
  componentIdentity,
  type QueryRun,
  type Ran,
  type TransactionLimits,
  type transportResultValidator,
} from "./query";
import { Transport } from "./transport";
import type { Results } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Replaced } from "../../../../docs/spec/errors/redaction.yaml";
import type {
  Nested,
  Reduced,
  Transport as TransportLaw,
} from "../../../../docs/spec/sync/pages.yaml";

export type QueryTransport = Infer<ReturnType<typeof transportValidator>>;
export type QueryTransportResult = Infer<ReturnType<typeof transportResultValidator>>;

const transportValidator = () =>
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
    private readonly queries: Queries,
  ) {}

  /** {@link Reduced} */
  async inline(
    called: GenericQueryCtx<GenericDataModel>,
    transport: QueryTransport,
    authored: Record<string, unknown>,
  ): Promise<QueryTransportResult> {
    const { meta } = called;
    const getTransactionMetrics = async () =>
      Meter.less(await meta.getTransactionMetrics(), Meter.CALL);
    return await this.#handle(
      { ...called, meta: { ...meta, getTransactionMetrics } },
      transport,
      authored,
    );
  }

  /** {@link Nested} */
  async nested(
    called: GenericQueryCtx<GenericDataModel>,
    transport: QueryTransport,
    args: Record<string, unknown>,
    budget: TransactionLimits | undefined,
    caller: Capture,
  ): Promise<unknown> {
    const crossed = Queried.#crossed(args, LIMITS.functionArgumentBytes, (bytes) =>
      Limit.arguments(this.name, bytes),
    );
    validateJson(crossed, this.run.declared.args, "args", caller);
    const { meta } = called;
    const from = budget === undefined ? undefined : await new Meter(called).used();
    const metered = async () => {
      const metrics = await meta.getTransactionMetrics();
      return budget === undefined || from === undefined
        ? metrics
        : Meter.handed(metrics, budget, from);
    };
    const ran = await this.#ran(
      { ...called, meta: { ...meta, getTransactionMetrics: metered } },
      transport,
      Value.object(crossed),
    );
    if (typeof ran === "string")
      throw hostedError("EMBEDDED_DEFINITION", "nested query is not local-capable.");
    const { paging } = ran.ran.capture ?? {};
    if (paging !== undefined) caller.carry(paging);
    if (budget !== undefined) Meter.held(await metered(), {});
    if (ran.ran.kind === "thrown") throw ran.ran.error;
    const { value, capture } = ran.ran;
    const rows = capture.read(value);
    const returned = Queried.#crossed(value, LIMITS.functionResultBytes, (bytes) =>
      Limit.result(this.name, bytes),
    );
    const { returns } = this.run.declared;
    if (returns !== undefined) validateJson(returned, returns, "return value", caller);
    caller.add(rows);
    caller.minted.push(...capture.minted);
    return returned;
  }

  /** {@link Nested} */
  static #crossed(
    this: void,
    value: unknown,
    limit: number,
    text: (bytes: number) => string,
  ): ConvexValue {
    const json = Value.json(value);
    const bytes = DocumentSize.value(value);
    if (bytes > limit) throw inadmissible("limitExceeded", text(bytes));
    return Value.convex(json);
  }

  async #ran(
    called: GenericQueryCtx<GenericDataModel>,
    transport: QueryTransport,
    authored: Record<string, unknown>,
  ): Promise<
    { ran: Ran; ctx: GenericQueryCtx<GenericDataModel>; name: string } | "foreign" | "cycle"
  > {
    const { installation } = this.run;
    const ctx = Transport.ctx(Meter.guard(called, installation.loads), this.visibility, this.name);
    const { name } = await ctx.meta.getFunctionMetadata();
    if (transport.stack.includes(name)) return "cycle";
    if (componentIdentity(installation.component) !== transport.installation) return "foreign";
    const stack = [...transport.stack, name];
    return {
      ran: await this.run.carried(ctx, authored, transport, stack, this.queries),
      ctx,
      name,
    };
  }

  async #handle(
    called: GenericQueryCtx<GenericDataModel>,
    transport: QueryTransport,
    authored: Record<string, unknown>,
  ): Promise<QueryTransportResult> {
    const { installation } = this.run;
    const held = await this.#ran(called, transport, authored);
    if (typeof held === "string") return { embeddedResult: "ineligible", reason: held };
    const { ctx, name } = held;
    let { ran } = held;
    let answered: { answered: Answered; bytes: number } | undefined;
    if (ran.kind === "returned" && transport.ask !== undefined) {
      try {
        const rows = ran.capture.read(ran.value);
        const returned = Answer.disclosed(ran.value, rows);
        answered = await new Answer(ctx, installation).read(
          ran.value,
          rows,
          returned,
          ran.capture.minted,
          transport.ask,
          ran.capture.paging,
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
      const embedded = builtData(ran.error) !== undefined;
      const disclosed = redacted(ran.error);
      const kept = "data" in disclosed ? carried(name, disclosed.data) : {};
      return {
        embeddedResult: "refused",
        message: disclosed.message,
        ...kept,
        ...(embedded || kept.embedded === true ? { embedded: true as const } : {}),
      };
    }
    const result = record(ran.value);
    return {
      embeddedResult: "answered",
      ...(answered === undefined ? {} : answered),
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
