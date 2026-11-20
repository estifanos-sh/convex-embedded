import type { Objects } from "./objects";

/**
 * One evaluation's hold on the URLs it was handed, taken before `getUrl` returns each, so no
 * other holder's release gives up a URL the evaluation is about to answer with. The evaluation
 * that lands passes its lease to the read set it installs; every other one (abandoned for a newer
 * run, errored, stale, or of a closed watch) releases it.
 */
export class Lease {
  private locals = new Set<string>();

  constructor(private readonly objects: Objects) {}

  take(local: string): void {
    if (this.locals.has(local)) return;
    this.locals.add(local);
    this.objects.hold([local]);
  }

  /**
   * Takes over what `from` holds, letting go of `dropped` instead, and leaves `from` holding
   * nothing: the smaller of the two is merged into the larger, so a lease handed down an answer's
   * edits costs what they touched.
   */
  adopt(from: Lease, dropped: Iterable<string>): void {
    from.drop(dropped);
    const [small, large] =
      from.locals.size < this.locals.size ? [from.locals, this.locals] : [this.locals, from.locals];
    for (const local of small) {
      if (large.has(local)) this.objects.release([local]);
      else large.add(local);
    }
    this.locals = large;
    from.locals = new Set();
  }

  /** Lets go of each of `locals` the lease holds. */
  drop(locals: Iterable<string>): void {
    for (const local of locals) if (this.locals.delete(local)) this.objects.release([local]);
  }

  /** Lets go of every URL the lease holds; releasing it again does nothing. */
  release(): void {
    this.objects.release(this.locals);
    this.locals.clear();
  }
}
