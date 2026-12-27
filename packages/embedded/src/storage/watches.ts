import type { CallRequest, WatchChange } from "./call";
import type { Host } from "./host";
import type { Performer } from "./performer";
import { EmbeddedInvariantError } from "../lib/error";
import type { WatchHandler, WatchSurface } from "./types";
import type { Receivers } from "../../../../docs/spec/runtime/port.yaml";
import type { Watch } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Receivers} {@link Watch} */
export class CoreWatches implements WatchSurface {
  constructor(
    private readonly loop: Performer,
    private readonly host: Host,
  ) {}

  open(handler: WatchHandler, provider: number, request: CallRequest, hosted: boolean): number {
    const watch = this.host.watching(handler);
    this.loop.give({ kind: "watch", watch, provider, request, hosted });
    return watch;
  }

  close(watch: number): void {
    this.host.unwatch(watch);
    this.loop.give({ kind: "unwatch", watch });
  }

  unheld(watch: number): void {
    this.loop.give({ kind: "unheld", watch });
  }

  shown(watch: number, owed: number): void {
    this.loop.give({ kind: "shown", watch, owed });
  }

  leased(listener: (held: readonly string[], released: readonly string[]) => void): () => void {
    return this.host.leases.on(listener);
  }

  async commit(change: WatchChange): Promise<number> {
    const answer = await this.loop.ask({ kind: "commit", change });
    if (answer.kind !== "committed")
      throw new EmbeddedInvariantError("the core answered another call");
    return answer.at;
  }
}
