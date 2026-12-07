import {
  internalQueryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";
import { v, type Infer } from "convex/values";

import { Meter } from "../component/meter";
import { Value } from "../client/value";
import { redacted } from "../lib/error";
import { record } from "../lib/record";
import { LIMITS } from "../lib/limits";
import { Limit } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { Writer } from "../lib/writer";
import { Answer, askValidator, type Answered } from "./answer";
import { keysValidator } from "./bounds";
import { boundaryValidator } from "../component/pages";
import { Crossed } from "./crossed";
import { componentIdentity, QueryRun, type QueryRow, transportResultValidator } from "./query";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import { Lease } from "./lease";
import { Principal } from "./principal";
import { Stream } from "./stream";
import type { Projected, Ranked } from "../../../../docs/spec/sync/peers.yaml";
import { Transport } from "./transport";

export type QueryTransport = Infer<ReturnType<typeof transportValidator>>;
export type QueryTransportResult = Infer<ReturnType<typeof transportResultValidator>>;

const transportValidator = () =>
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
        Crossed.encode(transportResultValidator(), await this.#handle(called, transport, authored)),
    });
  }

  async #handle(
    called: GenericQueryCtx<GenericDataModel>,
    transport: QueryTransport,
    authored: Record<string, unknown>,
  ): Promise<QueryTransportResult> {
    const { installation } = this.run;
    const ctx = Transport.ctx(Meter.guard(called, installation.loads), this.visibility);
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
        answered = await Answer.of(
          ctx,
          installation,
          ran.value,
          rows,
          returned,
          ran.capture.minted,
          transport.ask,
        );
        if (transport.keys !== undefined)
          answered = await Queried.#leased(ctx, installation, name, authored, ran.capture, rows, {
            answered,
            returned,
            caps: new Uint8Array(transport.keys.caps),
          });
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
        continueCursor: typeof result?.continueCursor === "string" ? result.continueCursor : null,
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
  }

  /**
   * {@link Projected}, {@link Ranked}: every answer returning a room's rows, a row of a table with
   * an audience, sealed or keyless, carries each such row's fold units, whether or not its part
   * moved, so a moved mark always reaches the device, one component read for them all; and one
   * signed lease of what its run read for each room its rows are in or its streams' equality
   * prefixes name, bound to its caller. The leases name the units the answer carries in place of a
   * snapshot time, so the answer observes no time. An answer of no room row carries neither and
   * costs nothing more.
   */
  static async #leased(
    this: void,
    ctx: GenericQueryCtx<GenericDataModel>,
    installation: Installation,
    query: string,
    args: Record<string, unknown>,
    capture: Capture,
    rows: readonly QueryRow[],
    {
      answered,
      returned,
      caps,
    }: { answered: Answered; returned: ReadonlySet<QueryRow>; caps: Uint8Array },
  ): Promise<Answered> {
    const roomed = rows.filter(({ table }) => installation.roomed(table));
    const streams = capture.reads?.streams() ?? [];
    const streamed = streams.some((each) =>
      installation.roomed(each instanceof Stream ? each.read.table : each.table),
    );
    if (roomed.length === 0 && !streamed) return answered;
    const units =
      roomed.length === 0
        ? []
        : await ctx.runQuery(installation.component.rooms.units, {
            rows: roomed.map(({ table, rowId }) => ({ table, rowId })),
          });
    const rooms = Answer.rooms(units);
    const parts = Lease.split(installation, streams, roomed);
    const caller = parts.size === 0 ? undefined : await Principal.open(ctx);
    // The encoding's own bytes: `Writer.encode` answers a view of a buffer with room to spare.
    const room = { ...answered, rooms: rooms.slice().buffer };
    if (caller === undefined) return room;
    const principal = caller.user ?? caller.identity.tokenIdentifier;
    const digest = Lease.units(rooms);
    const leases: Uint8Array[] = [];
    for (const [audience, part] of parts)
      leases.push(
        new Uint8Array(
          await new Lease(
            audience,
            principal,
            query,
            args,
            digest,
            part.streams,
            part.rows,
            returned,
            capture.fields,
          ).sign(caps),
        ),
      );
    const carried = Writer.encode((out) => {
      out.count(leases.length);
      for (const lease of leases) out.bytes(lease);
    });
    return { ...room, leases: carried.slice().buffer };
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
