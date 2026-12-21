import {
  internalQueryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";
import { v, type Infer } from "convex/values";

import { Meter } from "../component/meter";
import { Value } from "../client/value";
import { builtData, redacted } from "../lib/error";
import { record } from "../lib/record";
import { LIMITS } from "../lib/limits";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { Answer, askValidator, type Answered } from "./answer";
import { keysValidator } from "./bounds";
import { boundaryValidator } from "../component/pages";
import { Crossed } from "./crossed";
import { componentIdentity, QueryRun, transportResultValidator } from "./query";
import { Transport } from "./transport";
import type { Results } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Replaced } from "../../../../docs/spec/errors/redaction.yaml";
import type { Reduced, Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";

export type QueryTransport = Infer<ReturnType<typeof transportValidator>>;
export type QueryTransportResult = Infer<ReturnType<typeof transportResultValidator>>;

const transportValidator = () =>
  v.object({
    installation: v.string(),
    stack: v.array(v.string()),
    page: v.optional(v.boolean()),
    /** docs/spec/queries/pagination.yaml, Seeked */
    boundary: v.optional(boundaryValidator()),
    /** docs/spec/queries/pagination.yaml, Position */
    measure: v.optional(boundaryValidator()),
    keys: v.optional(keysValidator()),
    /** docs/spec/sync/pages.yaml, Reduced */
    ask: v.optional(askValidator()),
    /** docs/spec/sync/pages.yaml, Reduced */
    validate: v.optional(v.literal(true)),
  });

/** {@link TransportLaw} */
export class Queried {
  constructor(
    private readonly run: QueryRun,
    private readonly visibility: "public" | "internal",
    private readonly name?: string,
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

  registered(): RegisteredQuery<"internal", Record<string, unknown>, unknown> {
    const { args } = this.run;
    return internalQueryGeneric({
      get args() {
        return args.extend({ [Transport.FIELD]: transportValidator() });
      },
      handler: async (
        called: GenericQueryCtx<GenericDataModel>,
        {
          [Transport.FIELD]: transport,
          ...authored
        }: Record<string, unknown> & { [Transport.FIELD]: QueryTransport },
      ): Promise<unknown> =>
        transport.validate === true
          ? null
          : Crossed.encode(
              transportResultValidator(),
              await this.#handle(called, transport, authored),
            ),
    });
  }

  async #handle(
    called: GenericQueryCtx<GenericDataModel>,
    transport: QueryTransport,
    authored: Record<string, unknown>,
  ): Promise<QueryTransportResult> {
    const { installation } = this.run;
    const ctx = Transport.ctx(Meter.guard(called, installation.loads), this.visibility, this.name);
    const { name } = await ctx.meta.getFunctionMetadata();
    if (transport.stack.includes(name)) return ineligible("cycle");
    if (componentIdentity(installation.component) !== transport.installation)
      return ineligible("foreign");
    const stack = [...transport.stack, name];
    let ran = await this.run.carried(ctx, authored, transport, stack);
    let answered: Answered | undefined;
    if (
      ran.kind === "returned" &&
      transport.ask !== undefined &&
      !QueryRun.discards(ran, transport)
    ) {
      try {
        const rows = ran.capture.read(ran.value);
        const returned = Answer.disclosed(ran.value, rows);
        answered = await new Answer(ctx, installation).read(
          ran.value,
          rows,
          returned,
          ran.capture.minted,
          transport.ask,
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
      if (transport.page !== true && !embedded) throw ran.error;
      const disclosed = redacted(ran.error);
      const kept = "data" in disclosed ? carried(name, disclosed.data) : {};
      return {
        embeddedResult: "refused",
        message: disclosed.message,
        ...kept,
        ...(embedded || kept.embedded === true ? { embedded: true as const } : {}),
        reads: ran.capture?.reads?.list() ?? [],
        ...(ran.capture?.journaled === true ? { journaled: true as const } : {}),
      };
    }
    const { capture } = ran;
    if (transport.ask !== undefined) {
      const result = record(ran.value);
      return {
        embeddedResult: "answered",
        ...(answered === undefined ? {} : { answered }),
        ...(answered === undefined ? {} : { bytes: DocumentSize.value(answered) }),
        continueCursor: typeof result?.continueCursor === "string" ? result.continueCursor : null,
        isDone: result?.isDone !== false,
        reads: capture.reads?.list() ?? [],
        ...(capture.started === undefined ? {} : { start: capture.started }),
        ...(capture.measured === undefined ? {} : { measured: capture.measured }),
        ...(capture.journaled ? { journaled: true as const } : {}),
      };
    }
    return {
      embeddedResult: "eligible",
      result: ran.value,
      rows: capture.read(ran.value),
      reads: capture.reads?.list() ?? [],
      ...(capture.started === undefined ? {} : { start: capture.started }),
      ...(capture.measured === undefined ? {} : { measured: capture.measured }),
      ...(capture.journaled ? { journaled: true as const } : {}),
      ...(capture.minted.length === 0 ? {} : { minted: capture.minted }),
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

function ineligible(
  reason: Extract<QueryTransportResult, { embeddedResult: "ineligible" }>["reason"],
): QueryTransportResult {
  return { embeddedResult: "ineligible", reason };
}
