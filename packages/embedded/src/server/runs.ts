import type { GenericDataModel, GenericMutationCtx, TransactionMetrics } from "convex/server";
import { Loaded } from "../component/loaded";

import { Meter, type Opened } from "../component/meter";
import type { Refused } from "../component/sequenced/answers";
import { Unfiled } from "../component/unfiled";
import { WIRE_REASON_CHARS, WIRE_SURFACE } from "../contract/generated";
import { builtData, hostedError, redacted, vouched } from "../lib/error";
import { record as recordOf } from "../lib/record";
import type { CrossingArgs, Push, Pushed, Step, Stepped, Thrown } from "./batch";
import { Replays } from "./replays";
import type { Passing } from "./run";
import { GET_SESSION } from "./session";
import { Transport } from "./transport";
import type { Runs as RunsLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";
import type {
  Guarded,
  Replay,
  Started,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";
import { Limit, type Usage } from "../lib/limit";
import { Minted } from "../lib/minted";
import type { Installation } from "./installation";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** {@link Hold}, docs/spec/fields/sealed.yaml, Rooted */
export type Ran =
  | { readonly kind: "prepare" }
  /** docs/spec/sync/push.yaml, Refused */
  | { readonly kind: "before"; readonly wrote: boolean }
  | { readonly kind: "ran"; readonly ran: Stepped; readonly wrote: boolean }
  | { readonly kind: "thrown"; readonly thrown: Thrown; readonly wrote: boolean };

/** {@link RunsLaw}, {@link Hold} */
export class Runs {
  constructor(
    private readonly ctx: Ctx,
    private readonly replaying: ReadonlyMap<string, Replays>,
  ) {}

  /** {@link Hold} */
  static step(
    this: void,
    crossing: CrossingArgs,
    pushed: Pushed,
    { prepared, first }: Pick<Step, "prepared"> & { readonly first: boolean },
  ): Step {
    const { args, ...rest } = pushed;
    const { from, succeeds } = crossing;
    return {
      replicaId: crossing.replicaId,
      replicaRoot: crossing.replicaRoot,
      ...(crossing.identity === undefined ? {} : { identity: crossing.identity }),
      epoch: crossing.epoch,
      acked: crossing.acked,
      ...(from === undefined || succeeds === undefined || !first
        ? {}
        : { moved: { from, succeeds } }),
      ...(crossing.carried === true ? { carried: true as const } : {}),
      seq: pushed.counter + 1,
      pushed: rest,
      functionName: pushed.functionName,
      args,
      ...(crossing.held === undefined
        ? {}
        : { held: { writer: crossing.held.writer, whole: crossing.held.whole } }),
      ...(prepared === undefined ? {} : { prepared }),
    };
  }

  /** {@link Hold} */
  async run(step: Step, passing: Passing): Promise<Ran> {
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
    const standing = await ctx.meta.getTransactionMetrics();
    const { standing: laid, behind } = passing;
    const { written } = laid;
    const wrote = async (): Promise<boolean> =>
      laid.torn || (await Runs.#wrote(ctx, standing, laid.written - written));
    const { pushed, functionName, args } = step;
    const roots = pushed.roots?.length ?? 0;
    const reserve = Runs.#reserve(step, functionName, args, roots, target.installation);
    const crossing = behind?.kept ?? Runs.crossing(target.installation);
    // docs/spec/mutations/replay.yaml, Budget
    try {
      const ran = await target.replay(guarded, step.args, step, opened, passing);
      const { beyond } = ran.push;
      await Runs.#held(ctx, standing, reserve, crossing);
      return {
        kind: "ran",
        ran,
        wrote: (beyond?.files ?? 0) + (beyond?.removed ?? 0) > 0 || (await wrote()),
      };
    } catch (error) {
      const unfiled = Unfiled.decode(error);
      if (unfiled?.kind === "alone")
        return { kind: "before", wrote: unfiled.wrote || (await wrote()) };
      try {
        if (unfiled?.kind !== "thrown") throw error;
        await Runs.#held(ctx, standing, reserve, crossing);
        return { ...unfiled, wrote: unfiled.wrote || (await wrote()) };
      } catch (error) {
        if (Unfiled.decode(error) !== undefined) throw error;
        // docs/spec/runtime/limits/transactions.yaml, Started
        const limit = await Runs.limit(new Meter(ctx), vouched(error));
        throw Unfiled.encode({
          kind: "judged",
          judgment: { kind: "refused", error: await Runs.refusal(ctx, error, limit) },
        });
      }
    }
  }

  /** docs/spec/sync/push.yaml, Refused */
  static async #wrote(
    this: void,
    ctx: Ctx,
    standing: TransactionMetrics,
    laid: number,
  ): Promise<boolean> {
    const { documentsWritten, functionsScheduled } = await ctx.meta.getTransactionMetrics();
    return (
      documentsWritten.used > standing.documentsWritten.used + laid ||
      functionsScheduled.used > standing.functionsScheduled.used
    );
  }

  /** docs/spec/sync/push.yaml, Batch */
  static names(this: void, value: unknown, ids: ReadonlySet<string>): boolean {
    if (ids.size === 0) return false;
    const minted = new Map<string, string>();
    Runs.#minted(value, minted);
    return [...minted.keys()].some((id) => ids.has(id));
  }

  /** {@link Started} */
  static starting(
    this: void,
    push: Pick<Push, "epoch" | "acked">,
    { functionName, args, fields, held, roots }: Pushed,
    installation: Installation,
  ): Partial<Usage> {
    const { loads } = installation;
    return Meter.plus(
      Runs.#reserve(push, functionName, [args, fields, held], roots?.length ?? 0, installation),
      Meter.plus(loads.of(GET_SESSION), loads.of(new Transport(functionName).run)),
    );
  }

  /** {@link Guarded}, {@link Started} */
  static crossing(this: void, { loads, component }: Installation): Partial<Usage> {
    return Meter.plus(loads.of(component.fields.push), { databaseQueries: 1 });
  }

  /** {@link Replay} */
  static #reserve(
    this: void,
    push: Pick<Push, "epoch" | "acked">,
    functionName: string,
    naming: unknown,
    roots: number,
    installation: Installation,
  ): Partial<Usage> {
    const { loads, component } = installation;
    const minted = new Map<string, string>();
    Runs.#minted(naming, minted);
    return Meter.replays(
      { epoch: push.epoch !== null, answered: push.acked >= 0 },
      {
        context: loads.context(Meter.module(new Transport(functionName).run)),
        fields: loads.context(Meter.module(component.fields.push)),
        push: loads.context(WIRE_SURFACE.endpoints.push),
      },
      [...minted.values()],
      roots,
    );
  }

  /** {@link Replay} */
  static #minted(this: void, value: unknown, out: Map<string, string>): void {
    if (typeof value === "string") {
      const table = Minted.owner(value);
      if (table !== undefined && Minted.decode(value) !== undefined) out.set(value, table);
    } else if (Array.isArray(value)) for (const item of value) Runs.#minted(item, out);
    else {
      const fields = recordOf(value);
      if (fields === undefined) return;
      for (const [key, item] of Object.entries(fields)) {
        Runs.#minted(key, out);
        Runs.#minted(item, out);
      }
    }
  }

  /** {@link Replay}, {@link Started} */
  static async #held(
    this: void,
    ctx: Ctx,
    standing: TransactionMetrics,
    reserve: Partial<Usage>,
    crossing: Partial<Usage>,
  ): Promise<void> {
    const metrics = await ctx.meta.getTransactionMetrics();
    const over = Limit.METRICS.find(
      (metric) =>
        metrics[metric].used - standing[metric].used + (reserve[metric] ?? 0) > Limit.OF[metric] ||
        metrics[metric].remaining < (crossing[metric] ?? 0),
    );
    if (over !== undefined) throw Runs.past(Limit.text(over));
  }

  /** {@link Replay} */
  static past(this: void, reason: string): ReturnType<typeof Unfiled.encode> {
    return Unfiled.encode({
      kind: "judged",
      judgment: { kind: "refused", error: Runs.limited(reason) },
    });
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
