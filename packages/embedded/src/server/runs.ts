import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import { ConvexError } from "convex/values";
import { Loaded } from "../component/loaded";

import { Meter, type Opened } from "../component/meter";
import type { Refused } from "../component/sequenced/answers";
import { Unpushed } from "../component/chunked/unpushed";
import { WIRE_REASON_CHARS } from "../contract/generated";
import { builtData, hostedError, redacted } from "../lib/error";
import { record as recordOf } from "../lib/record";
import type { Step, Stepped } from "./batch";
import { Replays } from "./replays";
import { Transport } from "./transport";
import type { Runs as RunsLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** {@link RunsLaw}, {@link Hold} */
export class Runs {
  constructor(
    private readonly ctx: Ctx,
    private readonly replaying: ReadonlyMap<string, Replays>,
  ) {}

  /** {@link Hold} */
  async run(step: Step): Promise<Stepped> {
    const target = this.replaying.get(step.functionName);
    if (target === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `a push's step names ${step.functionName} unrun`);
    const opened: Opened = { count: 1, state: { kind: "open" } };
    const guarded = Transport.ctx(
      Meter.guard(
        this.ctx,
        new Loaded(this.ctx.meta, target.installation.loads, { kind: "handed", mask: "" }),
        opened,
        [],
      ),
      "public",
      new Transport(step.functionName).spelled,
    );
    const authored = recordOf(step.args) ?? {};
    return await target.replay(guarded, step.functionName, authored, step, opened);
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
