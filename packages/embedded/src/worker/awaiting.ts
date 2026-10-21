/**
 * Whether a page may be waiting on a remote turn. A page's blocked route (`Client.route`) ends on
 * the next turn or change, so a turn is posted to the pages that may wait on it and to no other:
 * one with a route running, or whose last blocked route has seen no turn since. A page the leader
 * has not heard a route from may have waited on its predecessor, so it begins waiting.
 */
export class Awaiting {
  private routing = 0;
  private blocked = true;

  get waits(): boolean {
    return this.routing > 0 || this.blocked;
  }

  begin(): void {
    this.routing += 1;
  }

  end(blocked: boolean): void {
    this.routing -= 1;
    if (blocked) this.blocked = true;
  }

  /** A turn reached the page, which wakes every route waiting and runs each again. */
  settle(): void {
    this.blocked = false;
  }
}
