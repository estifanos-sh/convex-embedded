import type { Objects } from "./objects";

/**
 * One evaluation's hold on the URLs it was handed, taken before `getUrl` returns each, so no
 * other holder's release gives up a URL the evaluation is about to answer with. The evaluation
 * that lands passes its lease to the read set it installs; every other one (abandoned for a newer
 * run, errored, stale, or of a closed watch) releases it.
 */
export class Lease {
  private readonly locals = new Set<string>();

  constructor(private readonly objects: Objects) {}

  take(local: string): void {
    if (this.locals.has(local)) return;
    this.locals.add(local);
    this.objects.hold([local]);
  }

  /** Lets go of every URL the lease holds; releasing it again does nothing. */
  release(): void {
    this.objects.release(this.locals);
    this.locals.clear();
  }
}
