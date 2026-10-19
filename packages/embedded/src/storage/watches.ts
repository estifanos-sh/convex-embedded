import type { Performer } from "./performer";
import type { Host } from "./host";
import type { ReadSet } from "./call";
import type { Running, WatchChange } from "./call";
import { EmbeddedInvariantError } from "../lib/error";
import type { WatchHandler, WatchSurface } from "./types";

/** The watched queries over a host's loop: each call one input, the answers its effects. */
export class CoreWatches implements WatchSurface {
  constructor(
    private readonly loop: Performer,
    private readonly host: Host,
  ) {}

  open(handler: WatchHandler, provider = 0): number {
    const watch = this.host.watching(handler);
    this.loop.give({ kind: "watch", watch, provider });
    return watch;
  }

  close(watch: number): void {
    this.host.unwatch(watch);
    this.loop.give({ kind: "unwatch", watch });
  }

  rerun(watches: readonly number[]): void {
    if (watches.length > 0) this.loop.give({ kind: "rerun", watches: [...watches] });
  }

  ran(watch: number, run: number, reads: ReadSet, answered: boolean): void {
    this.loop.give({ kind: "ran", watch, run, reads, answered });
  }

  async commit(change: WatchChange, running: readonly Running[]): Promise<number> {
    const answer = await this.loop.ask({ kind: "commit", change, running: [...running] });
    if (answer.kind !== "committed")
      throw new EmbeddedInvariantError("the core answered another call");
    return answer.at;
  }

  moved(listener: (tables: ReadonlySet<string>) => void): () => void {
    return this.host.moved(listener);
  }
}
