import type { Performer } from "./performer";
import type { StoreReads } from "./reads";
import type { ScheduleSurface } from "./types";

/** The scheduler over a host's loop: the core runs the jobs, the host only says whether it may. */
export class CoreSchedule implements ScheduleSurface {
  constructor(
    private readonly loop: Performer,
    private readonly reads: StoreReads,
  ) {}

  run(local: boolean): void {
    this.loop.give({ kind: "jobs", local });
  }

  async read(walk: Parameters<ScheduleSurface["read"]>[0]) {
    return (await this.reads.one({ kind: "jobs", walk }, "jobs")).jobs;
  }
}
