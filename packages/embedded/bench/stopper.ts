/**
 * Registers a watch whose callback may end it. A callback can run before the registration returns
 * its unsubscriber (an answer already held), so a `stop` before then ends the watch on return.
 */
export class Stopper {
  private stopped = false;
  private end: (() => void) | undefined;

  watch(register: (stop: () => void) => () => void): void {
    this.end = register(() => this.stop());
    if (this.stopped) this.end();
  }

  stop(): void {
    this.stopped = true;
    this.end?.();
  }
}
