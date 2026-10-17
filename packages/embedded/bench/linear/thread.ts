/**
 * What a workload costs the page's main thread, measured in a pass of its own (SPEC.md,
 * "Main-thread cost"): a chain of `MessageChannel` tasks runs beside the workload, each one
 * posting the next, so the gap between two of them is how long the thread was busy with anything
 * else. That gap is also how long an input event arriving then would have waited.
 */
export interface MainThreadCost {
  /** Wall time of the pass. */
  readonly wallMs: number;
  /** The thread's time on anything but the probe: each gap past an idle gap, summed. */
  readonly busyMs: number;
  /** The longest gap: the worst wait an input event would have had. */
  readonly maxGapMs: number;
  /** Time past 50 ms in each gap, summed: what Total Blocking Time counts. */
  readonly blockingMs: number;
  /** Long tasks the browser reported, where it reports them (Chromium); else null. */
  readonly longTasks: number | null;
  readonly longTaskMs: number | null;
}

export class MainThread {
  private readonly channel = new MessageChannel();
  private running = false;
  private last = 0;
  private started = 0;
  private busy = 0;
  private max = 0;
  private blocking = 0;
  private tasks = 0;
  private taskMs = 0;
  private observer: PerformanceObserver | undefined;

  /**
   * `idle` is the mean gap between two probe tasks on an otherwise idle thread: a mean, since a
   * gap is often below the clock's resolution (5 µs in a cross-origin isolated page).
   */
  private constructor(private readonly idle: number) {
    this.channel.port1.onmessage = () => this.tick();
  }

  /** A probe, after measuring the idle gap for 100 ms. */
  static async open(): Promise<MainThread> {
    const channel = new MessageChannel();
    const began = performance.now();
    let ticks = 0;
    const ended = await new Promise<number>((resolve) => {
      channel.port1.onmessage = () => {
        ticks += 1;
        const now = performance.now();
        if (now < began + 100) channel.port2.postMessage(null);
        else resolve(now);
      };
      channel.port2.postMessage(null);
    });
    channel.port1.close();
    return new MainThread((ended - began) / Math.max(1, ticks));
  }

  start(): void {
    this.running = true;
    this.started = this.last = performance.now();
    this.busy = this.max = this.blocking = this.tasks = this.taskMs = 0;
    if (PerformanceObserver.supportedEntryTypes.includes("longtask")) {
      this.observer = new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
          this.tasks += 1;
          this.taskMs += entry.duration;
        }
      });
      this.observer.observe({ type: "longtask" });
    }
    this.channel.port2.postMessage(null);
  }

  async stop(): Promise<MainThreadCost> {
    // The work since the last tick held the thread too: work that never yields to a task (a
    // chain of microtasks) shows only here.
    this.tick();
    const wall = performance.now() - this.started;
    this.running = false;
    // The browser reports a long task once it ends, after the task that stops the probe.
    await new Promise((resolve) => setTimeout(resolve, 0));
    const observed = this.observer !== undefined;
    this.observer?.disconnect();
    this.observer = undefined;
    return {
      wallMs: wall,
      busyMs: this.busy,
      maxGapMs: this.max,
      blockingMs: this.blocking,
      longTasks: observed ? this.tasks : null,
      longTaskMs: observed ? this.taskMs : null,
    };
  }

  /** Lets go of the probe's channel, which would otherwise keep a Node or Bun process running. */
  close(): void {
    this.channel.port1.close();
  }

  private tick(): void {
    if (!this.running) return;
    const now = performance.now();
    const gap = now - this.last;
    this.last = now;
    this.busy += Math.max(0, gap - this.idle);
    this.max = Math.max(this.max, gap);
    this.blocking += Math.max(0, gap - 50);
    this.channel.port2.postMessage(null);
  }
}
