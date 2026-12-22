import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import { ConvexError } from "convex/values";
import { Loaded } from "../component/loaded";

import { Meter, type Opened } from "../component/meter";
import type { Refused } from "../component/sequenced/answers";
import { Unpushed } from "../component/chunked/unpushed";
import { Unfiled } from "../component/unfiled";
import { WIRE_REASON_CHARS } from "../contract/generated";
import { builtData, hostedError, redacted } from "../lib/error";
import { record as recordOf } from "../lib/record";
import type { CrossingArgs, Step, Stepped } from "./batch";
import { Paged } from "./paged";
import { Rows } from "../lib/rows";
import { Replays } from "./replays";
import { Transport } from "./transport";
import type { Runs as RunsLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** {@link Hold}, docs/spec/fields/sealed.yaml, Rooted */
export type Running =
  | { readonly kind: "prepare" }
  | { readonly kind: "ran"; readonly ran: Stepped };

/** {@link RunsLaw}, {@link Hold} */
export class Runs {
  constructor(
    private readonly ctx: Ctx,
    private readonly replaying: ReadonlyMap<string, Replays>,
  ) {}

  /** {@link Hold}: the step of the record its crossing carries, run on what that crossing
   * prepared where it was prepared first. */
  static step(this: void, crossing: CrossingArgs, prepared: Step["prepared"]): Step {
    const pushed = crossing.record?.pushed;
    if (pushed === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a transport was handed a crossing of no record");
    const { args, ...rest } = pushed;
    const { from, succeeds } = crossing;
    const named = new Rows<true>();
    for (const { table, rowId } of pushed.fields) named.set(table, rowId, true);
    return {
      replicaId: crossing.replicaId,
      replicaRoot: crossing.replicaRoot,
      ...(crossing.identity === undefined ? {} : { identity: crossing.identity }),
      contractId: crossing.contractId,
      epoch: crossing.epoch,
      acked: crossing.acked,
      ...(from === undefined || succeeds === undefined ? {} : { moved: { from, succeeds } }),
      ...(crossing.carried === true ? { carried: true as const } : {}),
      seq: pushed.counter + 1,
      pushed: rest,
      functionName: pushed.functionName,
      args,
      rows: Paged.decode(crossing.rows).filter(({ table, rowId }) => named.has(table, rowId)),
      ...(crossing.held === undefined
        ? {}
        : { held: { writer: crossing.held.writer, forget: [], whole: crossing.held.whole } }),
      ...(prepared === undefined ? {} : { prepared }),
    };
  }

  /** {@link Hold} */
  async run(step: Step): Promise<Running> {
    const { ctx } = this;
    const target = this.replaying.get(step.functionName);
    if (target === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `a push's step names ${step.functionName} unrun`);
    // docs/spec/fields/sealed.yaml, Rooted
    if (step.prepared === undefined && target.invalid(ctx, step.args)) return { kind: "prepare" };
    const opened: Opened = { count: 1, state: { kind: "open" } };
    const guarded = Transport.ctx(
      Meter.guard(
        ctx,
        new Loaded(ctx.meta, target.installation.loads, { kind: "handed", mask: "" }),
        opened,
        [],
      ),
      "public",
      new Transport(step.functionName).spelled,
    );
    // docs/spec/mutations/replay.yaml, Budget
    try {
      const authored = recordOf(step.args) ?? {};
      return {
        kind: "ran",
        ran: await target.replay(guarded, step.functionName, authored, step, opened),
      };
    } catch (error) {
      if (Unfiled.decode(error) !== undefined || Runs.passes(error)) throw error;
      const limit = await Runs.limit(new Meter(ctx), error);
      throw Unfiled.encode({
        kind: "judged",
        judgment: { kind: "refused", error: await Runs.refusal(ctx, error, limit) },
      });
    }
  }

  /** {@link RunsLaw} */
  static passes(this: void, error: unknown): boolean {
    const data = error instanceof ConvexError ? recordOf(error.data) : undefined;
    return data?.[Transport.REKEY] === true || Unpushed.decode(error) !== undefined;
  }

  static async limit(this: void, meter: Meter, error: unknown): Promise<string | undefined> {
    const crossed = (await meter.refuse(error))?.data.message;
    if (crossed !== undefined) return crossed;
    const data = recordOf(builtData(error));
    return data?.code === "EMBEDDED_INADMISSIBLE" && data.refusal === "limitExceeded"
      ? typeof data.message === "string"
        ? data.message
        : "limitExceeded"
      : undefined;
  }

  static limited(this: void, reason: string): Refused {
    return {
      code: "EMBEDDED_INADMISSIBLE",
      refusal: "limitExceeded",
      reason: Runs.bounded(reason),
    };
  }

  static async refusal(
    this: void,
    ctx: Pick<Ctx, "meta">,
    error: unknown,
    limit: string | undefined,
  ): Promise<Refused> {
    if (limit !== undefined) return Runs.limited(limit);
    const { requestId } = await ctx.meta.getRequestMetadata();
    const disclosed = redacted(error, requestId);
    return {
      code: "EMBEDDED_REJECTED",
      reason: Runs.bounded(disclosed.message),
      ...("data" in disclosed ? { data: disclosed.data } : {}),
    };
  }

  static bounded(this: void, reason: string): string {
    return Array.from(reason).slice(0, WIRE_REASON_CHARS).join("");
  }
}
