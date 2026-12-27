import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import { type Infer, v } from "convex/values";

import { UnitPlacement } from "../component/placing";
import { Room, roomFrameValidator } from "../component/room";
import { checkpointValidator, type Locator } from "../component/viewed";
import { EntropyStream } from "../lib/entropy";
import { Checkpoints } from "./checkpoints";
import { Evaluation } from "./evaluation";
import { Frames } from "./frames";
import { filedValidator, Stored } from "./stored";
import type { Recorded } from "./writer";
import type { Drawn } from "../../../../docs/spec/runtime/globals.yaml";
import type { Framed, Random } from "../../../../docs/spec/mutations/nested.yaml";
import type { Made } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Carried } from "../../../../docs/spec/mutations/admission.yaml";
import type { Members } from "../../../../docs/spec/runtime/meta.yaml";

/** {@link Drawn}, {@link Framed} */
export const pushedRunValidator = () =>
  v.object({
    seed: v.string(),
    time: v.number(),
    counter: v.number(),

    writer: v.string(),
    inserts: v.string(),
    frames: v.optional(v.array(roomFrameValidator())),
    watches: v.boolean(),
    /** {@link Random} */
    entropy: v.optional(v.number()),
    checkpoints: v.array(checkpointValidator()),
    files: v.array(filedValidator()),

    stored: v.number(),
    /** docs/spec/mutations/admission.yaml, Carried */
    carried: v.optional(v.literal(true)),
  });
export type PushedRun = Infer<ReturnType<typeof pushedRunValidator>>;

/** {@link Drawn}, {@link Made}, {@link Framed} */
export class Pushed {
  readonly evaluation: Evaluation;
  readonly stored: Stored;
  readonly #checkpoints: Checkpoints;
  readonly #taken: number[] = [];
  /** {@link Framed} */
  readonly #counted = new Map<string, number>();

  constructor(
    ctx: GenericMutationCtx<GenericDataModel>,
    private readonly run: PushedRun,
  ) {
    const { seed, time, entropy } = run;
    this.evaluation = new Evaluation(
      entropy === undefined ? EntropyStream.seeded(seed) : new EntropyStream(entropy),
      time,
    );
    this.stored = new Stored(ctx, run.files);
    this.stored.hold(run.stored);
    this.#checkpoints = new Checkpoints(run.checkpoints);
  }

  /** {@link Carried}, {@link Members} */
  static carried<Ctx extends Pick<GenericMutationCtx<GenericDataModel>, "meta">>(
    this: void,
    ctx: Ctx,
  ): Ctx {
    const { meta } = ctx;
    return {
      ...ctx,
      meta: {
        ...meta,
        getRequestMetadata: async () => ({
          ...(await meta.getRequestMetadata()),
          authToken: null,
          ip: null,
          userAgent: null,
        }),
      },
    };
  }

  get recorded(): Recorded {
    const { inserts, writer, counter, frames = [], watches } = this.run;
    const read = frames.flatMap(({ room, header }) => {
      const frame = Room.read(room, header);
      return frame === undefined ? [] : [{ room, bytes: frame.bytes }];
    });
    return { inserts, watches, placing: new UnitPlacement(writer, counter, read, frames.length) };
  }

  /** {@link Made} */
  get mutationTime(): number {
    return this.run.time;
  }

  get mutationId(): string {
    return String(this.run.counter);
  }

  /** {@link Made} */
  async take(sought: Locator) {
    const checkpoint = this.#checkpoints.take(sought);
    if (checkpoint !== undefined) this.#taken.push(checkpoint.ordinal);
    return checkpoint;
  }

  get taken(): number[] {
    return [...this.#taken];
  }

  /** {@link Framed}, {@link Random} */
  nested(name: string, entropy: number): PushedRun {
    const callee = Frames.function(name);
    const index = this.#counted.get(callee) ?? 0;
    this.#counted.set(callee, index + 1);
    const key = Frames.key(callee, index);
    return {
      ...this.run,
      entropy,
      checkpoints: this.#checkpoints.within(key),
      files: this.stored.within(key),
      stored: this.stored.count,
    };
  }

  /** {@link Framed} */
  absorb({ stored, taken }: { stored: number; taken: readonly number[] }): void {
    this.stored.hold(stored);
    this.#checkpoints.drop(taken);
    this.#taken.push(...taken);
  }
}
