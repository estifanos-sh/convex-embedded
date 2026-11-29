import {
  internalQueryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";
import { v, type Infer } from "convex/values";

import { Meter } from "../component/meter";
import { readValidator } from "../component/pages";
import { Value } from "../client/value";
import { redacted } from "../lib/error";
import { record } from "../lib/record";
import { LIMITS } from "../lib/limits";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { Answer, answeredValidator, askValidator, type Answered } from "./answer";
import { keysValidator } from "./bounds";
import { boundaryValidator } from "../component/pages";
import {
  componentIdentity,
  measuredValidator,
  mintedValidator,
  QueryRun,
  startValidator,
  trackedRowValidator,
} from "./query";
import { Transport } from "./transport";

export type QueryTransport = Infer<ReturnType<typeof transportValidator>>;
export type QueryTransportResult = Infer<ReturnType<typeof transportResultValidator>>;

export const transportValidator = () =>
  v.object({
    installation: v.string(),
    stack: v.array(v.string()),
    /** A page's run: a handler that throws answers the reads it made before the throw. */
    page: v.optional(v.boolean()),
    /** Where the run's first paginated read starts, when no hosted cursor names it. */
    boundary: v.optional(boundaryValidator()),
    /** The boundary a page's end is pinned past: the run's paginated read counts its rows up to it. */
    measure: v.optional(boundaryValidator()),
    keys: v.optional(keysValidator()),
    /** {@link Reduced}: a page's own run, never a nested one, answers what its read is built from. */
    ask: v.optional(askValidator()),
  });

export const transportResultValidator = () =>
  v.union(
    v.object({
      embeddedResult: v.literal("answered"),
      answered: v.optional(answeredValidator()),
      /** `answered` as Convex sizes a return. */
      bytes: v.optional(v.number()),
      continueCursor: v.union(v.string(), v.null()),
      isDone: v.boolean(),
      reads: v.array(readValidator()),
      start: v.optional(startValidator()),
      measured: v.optional(measuredValidator()),
      journaled: v.optional(v.literal(true)),
    }),
    v.object({
      embeddedResult: v.literal("eligible"),
      result: v.any(),
      rows: v.array(trackedRowValidator()),
      reads: v.array(readValidator()),
      start: v.optional(startValidator()),
      measured: v.optional(measuredValidator()),
      journaled: v.optional(v.literal(true)),
      minted: v.optional(v.array(mintedValidator())),
    }),
    v.object({
      embeddedResult: v.literal("refused"),
      message: v.string(),
      /** A `ConvexError`'s data as its Convex JSON text, which its caller rethrows whole. */
      data: v.optional(v.string()),
      reads: v.array(readValidator()),
      /** The run spent its call's one Convex `paginate` (`Capture.journaled`). */
      journaled: v.optional(v.literal(true)),
    }),
    v.object({
      embeddedResult: v.literal("ineligible"),
      reason: v.union(v.literal("foreign"), v.literal("cycle")),
    }),
  );

/**
 * A replicated query's transport: the internal query a page's run calls, which runs the same
 * handler and answers what it read with its result, and which a nested query inside a page's run
 * calls.
 */
export class Queried {
  constructor(
    private readonly run: QueryRun,
    private readonly visibility: "public" | "internal",
  ) {}

  registered(): RegisteredQuery<"internal", Record<string, unknown>, unknown> {
    const { installation, args } = this.run;
    return internalQueryGeneric({
      get args() {
        return args.extend({ [Transport.FIELD]: transportValidator() });
      },
      get returns() {
        return transportResultValidator();
      },
      handler: async (
        called: GenericQueryCtx<GenericDataModel>,
        {
          [Transport.FIELD]: transport,
          ...authored
        }: Record<string, unknown> & { [Transport.FIELD]: QueryTransport },
      ): Promise<QueryTransportResult> => {
        const ctx = Transport.ctx(Meter.guard(called), this.visibility);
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
            answered = await Answer.of(
              ctx,
              installation,
              ran.value,
              ran.capture.read(ran.value),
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
          if (transport.page !== true) throw ran.error;
          // A query cannot read its request's id, so its redaction names none.
          const disclosed = redacted(ran.error);
          return {
            embeddedResult: "refused",
            message: disclosed.message,
            ...("data" in disclosed ? carried(name, disclosed.data) : {}),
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
            continueCursor:
              typeof result?.continueCursor === "string" ? result.continueCursor : null,
            isDone: result?.isDone !== false,
            reads: capture.reads?.list() ?? [],
            ...(capture.start === undefined ? {} : { start: capture.start }),
            ...(capture.measured === undefined ? {} : { measured: capture.measured }),
            ...(capture.journaled ? { journaled: true as const } : {}),
          };
        }
        return {
          embeddedResult: "eligible",
          result: ran.value,
          rows: capture.read(ran.value),
          reads: capture.reads?.list() ?? [],
          ...(capture.start === undefined ? {} : { start: capture.start }),
          ...(capture.measured === undefined ? {} : { measured: capture.measured }),
          ...(capture.journaled ? { journaled: true as const } : {}),
          ...(capture.minted.length === 0 ? {} : { minted: capture.minted }),
        };
      },
    });
  }
}

/**
 * A `ConvexError`'s data as Convex hands it from a function to its caller (convex-js
 * `serializeConvexErrorData`, convex-backend `deserialize_udf_custom_error`): its Convex JSON as
 * text, so an answer carrying it nests no deeper than the data itself. Data that is no Convex value
 * within Convex's bounds (64 levels of nesting, 1,024 fields an object, 8,192 items an array)
 * Convex replaces with its own error, which redacts to the same message and carries none.
 */
function errorData(data: unknown): { data?: string } {
  try {
    return { data: JSON.stringify(Value.json(data)) };
  } catch {
    return {};
  }
}

/**
 * `data` as the refused run of `name` carries it ({@link errorData}), or in its place Convex's
 * refusal of a return of `name` it would make too large, `limitExceeded`: a refused run returns
 * its data alone, which the read's answer sizes beside what its runs returned (`Page.carried`).
 */
function carried(name: string, data: unknown): { data?: string } {
  const kept = errorData(data);
  if (kept.data === undefined) return kept;
  const bytes = DocumentSize.value(kept.data);
  if (bytes <= LIMITS.functionResultBytes) return kept;
  const message = Limit.result(name, bytes);
  return errorData({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", message });
}

function ineligible(
  reason: Extract<QueryTransportResult, { embeddedResult: "ineligible" }>["reason"],
): QueryTransportResult {
  return { embeddedResult: "ineligible", reason };
}
