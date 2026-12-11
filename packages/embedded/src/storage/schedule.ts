import type { Performer } from "./performer";
import type { StoreReads } from "./reads";
import type { ScheduleSurface } from "./types";
import type { Receivers } from "../../../../docs/spec/runtime/port.yaml";
import type { Scheduler } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Receivers} {@link Scheduler} */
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
