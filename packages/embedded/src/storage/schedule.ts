import { EmbeddedInvariantError } from "../lib/error";
import type { Host } from "./host";
import type { Performer } from "./performer";
import type { StoreReads } from "./reads";
import type { JobHandler, ScheduleSurface } from "./types";

/** The scheduler over a host's loop: each call one input, the leased jobs its effects. */
export class CoreSchedule implements ScheduleSurface {
  readonly job: ScheduleSurface["job"];

  constructor(
    private readonly loop: Performer,
    private readonly host: Host,
    private readonly reads: StoreReads,
  ) {
    this.job = { read: async (jobId) => reads.one({ kind: "job", jobId }, "job").job };
  }

  async write(job: Parameters<ScheduleSurface["write"]>[0]): Promise<void> {
    await this.loop.ask({ kind: "schedule", edit: { kind: "write", job } });
  }

  async read(walk: Parameters<ScheduleSurface["read"]>[0]) {
    return this.reads.one({ kind: "jobs", walk }, "jobs").jobs;
  }

  async cancel(jobId: string, local: boolean): Promise<boolean> {
    const answer = await this.loop.ask({
      kind: "schedule",
      edit: { kind: "cancel", jobId, local },
    });
    if (answer.kind !== "canceled")
      throw new EmbeddedInvariantError("the core answered another call");
    return answer.canceled;
  }

  changed(): void {
    this.loop.give({ kind: "scheduled" });
  }

  run(handler: JobHandler, local: boolean): void {
    this.host.running(handler);
    this.loop.give({ kind: "jobs", local });
  }

  finish(job: string, outcome: Parameters<ScheduleSurface["finish"]>[1]): void {
    this.loop.give({ kind: "finished", job, outcome });
  }
}
