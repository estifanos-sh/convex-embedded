import type { GenericDataModel, GenericQueryCtx } from "convex/server";
import { v, type Infer } from "convex/values";

import { EntropyStream, withEntropy } from "../lib/entropy";
import { getWallTime } from "../lib/time";
import type { Drawn as DrawnLaw } from "../../../../docs/spec/runtime/globals.yaml";
import type { Random } from "../../../../docs/spec/mutations/nested.yaml";
import type { Chunked } from "../../../../docs/spec/sync/pages.yaml";

/** {@link DrawnLaw} */
export const drawValidator = () =>
  v.object({ seed: v.number(), clock: v.number(), upTo: v.optional(v.int64()) });
export type Draw = Infer<ReturnType<typeof drawValidator>>;

/** {@link DrawnLaw} */
export class Evaluation {
  constructor(
    readonly stream: EntropyStream,
    private readonly clock: number,
    /** {@link Chunked} */
    private readonly upTo?: bigint,
  ) {}

  static decode(this: void, draw: Draw | undefined): Evaluation | undefined {
    return draw === undefined
      ? undefined
      : new Evaluation(new EntropyStream(draw.seed), draw.clock, draw.upTo);
  }

  /** {@link Random} */
  static drawn(this: void): Draw {
    return { seed: Math.floor(Math.random() * 4_294_967_296), clock: getWallTime() };
  }

  /** {@link Random} */
  draw(): Draw {
    const { clock, upTo } = this;
    return { seed: this.stream.word(), clock, ...(upTo === undefined ? {} : { upTo }) };
  }

  async run<T>(body: () => T | Promise<T>): Promise<T> {
    return await withEntropy(this.clock, this.stream, body);
  }

  /** {@link Chunked} */
  pin(meta: GenericQueryCtx<GenericDataModel>["meta"]): GenericQueryCtx<GenericDataModel>["meta"] {
    const { upTo } = this;
    return upTo === undefined ? meta : { ...meta, getSnapshotTs: () => upTo };
  }
}
