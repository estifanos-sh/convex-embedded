import type { GenericDataModel, GenericMutationCtx } from "convex/server";

import type { Ran } from "./ran";
import type { Nested } from "../../../../docs/spec/mutations/nested.yaml";

type Scheduler = GenericMutationCtx<GenericDataModel>["scheduler"];

/** {@link Nested}; `ctx.scheduler` of a write, which records each job's id. */
export class Scheduled implements Scheduler {
  constructor(
    private readonly scheduler: Scheduler,
    private readonly effects: Pick<Ran, "schedules" | "removed">,
  ) {}

  readonly runAfter: Scheduler["runAfter"] = async (delay, reference, ...args) => {
    const id = await this.scheduler.runAfter(delay, reference, ...args);
    this.effects.schedules.push(id);
    return id;
  };

  readonly runAt: Scheduler["runAt"] = async (at, reference, ...args) => {
    const id = await this.scheduler.runAt(at, reference, ...args);
    this.effects.schedules.push(id);
    return id;
  };

  readonly cancel: Scheduler["cancel"] = async (id) => {
    this.effects.removed = true;
    await this.scheduler.cancel(id);
  };
}
