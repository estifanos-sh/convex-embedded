import { ConvexError } from "convex/values";
import type { Scheduler } from "convex/server";

import { effectReferencesMatch } from "./replay";

type ScheduleRef = { mutationId: string; ordinal: number };

export class ScheduleCapture {
  private readonly allocated: string[] = [];

  constructor(
    private readonly real: Scheduler,
    private readonly mutationId: string,
    private readonly expected?: ScheduleRef[],
  ) {}

  writer(): Scheduler {
    const real = this.real;
    return {
      runAfter: (delay, reference, ...args) => this.noted(real.runAfter(delay, reference, ...args)),
      runAt: (at, reference, ...args) => this.noted(real.runAt(at, reference, ...args)),
      cancel: (id) => real.cancel(id),
    };
  }

  private async noted<Id extends string>(scheduled: Promise<Id>): Promise<Id> {
    const id = await scheduled;
    this.allocated.push(id);
    return id;
  }

  finish(): void {
    if (!effectReferencesMatch(this.expected, this.mutationId, this.allocated.length)) {
      throw new ConvexError({
        code: "EMBEDDED_SCHEDULE_EFFECT",
        message: "Mutation produced missing, reordered, or unexpected scheduled functions.",
      });
    }
  }

  ids(): string[] {
    return [...this.allocated];
  }

  settled(): Array<{ ordinal: number; id: string }> {
    return this.allocated.map((id, ordinal) => ({ ordinal, id }));
  }
}
