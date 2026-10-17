import { EmbeddedError } from "../lib/error";
import { record, text } from "../lib/record";
import { getTimerTime } from "../lib/time";
import { failed } from "../runtime/connection";
import type { Worker } from "./runtime";

/**
 * How long a socket under a held lane may stay silent before it is closed and reconnected. A
 * half-open socket raises no event: Convex's client closes one silent for 60 s the same way
 * (`serverInactivityThreshold`), and the deployment pings an idle socket every 15 s.
 */
export const RECOVERY_IDLE_MS = 20_000;

export type RecoveryLane = "pull" | "remote-start" | "wal-write";

interface Lane {
  /** Whether a silent transport already reconnected once for this hold. */
  reconnected: boolean;
}

type Timeout = ReturnType<typeof setTimeout>;

type RecoveryState = { kind: "idle" } | { kind: "armed"; silence: Timeout } | { kind: "closed" };

const LANES: readonly RecoveryLane[] = ["pull", "remote-start", "wal-write"];

interface TrapScope {
  addEventListener?: (type: string, listener: (event: unknown) => void) => void;
  removeEventListener?: (type: string, listener: (event: unknown) => void) => void;
}

/**
 * The wasm trap an error on the worker global is, if it is one: the engine throws a trap as
 * `WebAssembly.RuntimeError`, this realm's or, crossing from another, one named so. An
 * application's own error is not one, whatever its message says.
 */
function trap(candidate: unknown): Error | undefined {
  if (candidate instanceof WebAssembly.RuntimeError) return candidate;
  return candidate instanceof Error && candidate.name === "RuntimeError" ? candidate : undefined;
}

/**
 * The trap an `error` event on the worker global reports. An error thrown in this realm comes with
 * its object and is judged by it; an error event with none is an uncaught error of another realm,
 * one of the store's threads, whose panic aborts the module, so it fails the store too. Its
 * message is only shown, never read for a verdict.
 */
function trapped(event: unknown): Error | undefined {
  const fields = record(event);
  const error = fields?.error;
  if (error !== undefined && error !== null) return trap(error);
  return new EmbeddedError("EMBEDDED_RUNTIME", text(fields?.message) ?? "a store thread failed");
}

/**
 * One store instance's supervisor. `idle` holds no lane; `armed` holds one timer, due when the
 * socket will have been silent for the idle interval, while any lane is held, and closes a
 * socket silent under a hosted lane once, so the actor reconnects: a retry, whose outcome is the
 * same whenever it runs, and the one timer it keeps, since a silent socket has no event. Elapsed time never ends the instance. Only an event does:
 * a trap on the worker global, a thread's `error` or `messageerror`, which fail the page's local
 * connection, abandon the instance through `abandon` and close the recovery. A store slow by
 * any amount is waited for, and one that stops with no event (a deadlock) hangs, as a page's own
 * infinite loop would.
 *
 * It runs the store's maintenance as the store's own machine asks, with no timer: each step it
 * asks for is one store job, issued after the jobs already queued, so an author's job waits
 * behind at most one step. Every commit's wake, whatever committed (a write, an open, a pulled
 * page, the store's own bookkeeping), names the step its debt is owed, which the module hands
 * this worker as it returns; each step names the next; and once a run of steps ends, one idle
 * wake asks whether more work is worth a step.
 *
 * A Rust panic traps the wasm instance, and the job that panicked never reports back. The trap
 * surfaces on the worker global — on `error` or `unhandledrejection`, since the napi lane
 * delivers store jobs on either path — and is failed the moment it does, with the panic message
 * the artifact wrote to stderr.
 */
export class Recovery {
  state: RecoveryState = { kind: "idle" };
  private readonly lanes: { [L in RecoveryLane]?: Lane } = {};
  /** Whether a run of maintenance steps is under way, and whether the store changed since. */
  private pacing = false;
  private changedSince = false;
  private lastTransportActivityAt: number;
  private readonly unwatch: () => void;

  constructor(
    private readonly worker: Worker,
    private readonly abandon: (error: Error) => void,
  ) {
    this.lastTransportActivityAt = getTimerTime();
    this.unwatch = this.watch();
  }

  private watch(): () => void {
    const scope: TrapScope = globalThis;
    if (scope.addEventListener === undefined) return () => undefined;
    const onError = (event: unknown) => {
      const error = trapped(event);
      if (error) this.trapped(error);
    };
    const onRejection = (event: unknown) => {
      const trapped = trap(record(event)?.reason);
      if (trapped) this.trapped(trapped);
    };
    scope.addEventListener("error", onError);
    scope.addEventListener("unhandledrejection", onRejection);
    return () => {
      scope.removeEventListener?.("error", onError);
      scope.removeEventListener?.("unhandledrejection", onRejection);
    };
  }

  /** Only a listener calls it, and closing removes the listeners first. */
  private trapped(error: Error): void {
    const stderr = this.worker.wasm?.stderr;
    this.fail(
      new EmbeddedError("EMBEDDED_RUNTIME", `embedded store panicked: ${stderr || error.message}`),
    );
  }

  /** Holds `lane` until the returned disarm runs; a lane already held stays held as it was. */
  arm(lane: RecoveryLane): () => void {
    if (this.state.kind === "closed" || this.lanes[lane] !== undefined) return () => undefined;
    const held: Lane = { reconnected: false };
    this.lanes[lane] = held;
    if (this.state.kind === "idle") this.state = { kind: "armed", silence: this.silence() };
    return () => {
      if (this.lanes[lane] !== held) return;
      this.lanes[lane] = undefined;
      this.settle();
    };
  }

  /** Ingress on `lane`, which the transport carried. */
  progress(_lane: RecoveryLane): void {
    this.active();
  }

  /** The socket opened, spoke, or was spoken to. */
  active(): void {
    this.lastTransportActivityAt = getTimerTime();
  }

  /** A WASM thread died, by its own `error` or `messageerror`: the instance is ended. */
  crashed(): void {
    if (this.state.kind === "closed") return;
    const context = this.worker.wasm?.stderr;
    this.fail(
      new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `embedded store thread crashed${context ? `: ${context}` : ""}`,
      ),
    );
  }

  /**
   * The store changed: `step`, a commit's maintenance, is the budget in frames of the step it
   * asks for, or 0. A run of steps already under way takes the change in; otherwise one starts,
   * with that step or an idle wake.
   */
  changed(step = 0): void {
    if (this.pacing) {
      this.changedSince = true;
      return;
    }
    this.pacing = true;
    void this.pace(step);
  }

  close(): void {
    if (this.state.kind === "closed") return;
    if (this.state.kind !== "idle") clearTimeout(this.state.silence);
    this.state = { kind: "closed" };
    for (const lane of LANES) this.lanes[lane] = undefined;
    this.unwatch();
  }

  /** Closes a silent socket once for `held`; the actor reconnects, and the lane starts afresh. */
  private reconnect(held: Lane): void {
    held.reconnected = true;
    this.worker.remote.error("embedded remote replication offline; reconnecting");
    void this.worker.remote.transport.close();
  }

  private fail(error: Error): void {
    this.worker.page?.frame(failed(error));
    this.close();
    this.abandon(error);
  }

  /** Disarms once no lane is held; a suspicion with no lane left has nothing to retry. */
  private settle(): void {
    if (this.state.kind === "idle" || this.state.kind === "closed") return;
    if (LANES.some((lane) => this.lanes[lane] !== undefined)) return;
    clearTimeout(this.state.silence);
    this.state = { kind: "idle" };
  }

  /** The timer due once the socket, active last at `lastTransportActivityAt`, is silent too long. */
  private silence(): Timeout {
    const silent = getTimerTime() - this.lastTransportActivityAt;
    return setTimeout(() => this.check(), Math.max(0, RECOVERY_IDLE_MS - silent));
  }

  /**
   * Closes a socket silent for the idle interval under a held hosted lane, once per hold, and
   * arms again for the silence still to come.
   */
  private check(): void {
    if (this.state.kind !== "armed") return;
    if (getTimerTime() - this.lastTransportActivityAt >= RECOVERY_IDLE_MS) {
      const held = LANES.map((lane) => (lane === "wal-write" ? undefined : this.lanes[lane])).find(
        (lane) => lane !== undefined && !lane.reconnected,
      );
      if (held !== undefined) this.reconnect(held);
      this.active();
    }
    this.state = { kind: "armed", silence: this.silence() };
  }

  /**
   * Runs the steps the store's maintenance asks for, each its own store job and
   * `store.checkpoint` span, starting with `step` when a commit named one. Once a step names no
   * next, one idle wake asks whether the work left is worth another; a change during the run
   * asks once more before it ends. A failed step ends the run, and the next change starts one.
   */
  private async pace(step: number): Promise<void> {
    const { store, trace } = this.worker;
    const disarm = this.arm("wal-write");
    try {
      let budget = step;
      for (;;) {
        if (this.state.kind === "closed") return;
        if (budget === 0) {
          this.changedSince = false;
          budget = await store.maintenance.wake("idle");
          this.progress("wal-write");
          if (budget === 0 && !this.changedSince) return;
          continue;
        }
        const frames = budget;
        const done = await trace.span("store.checkpoint", {}, async (live) => {
          const stepped = await store.maintenance.step(frames);
          live.set({ frames: stepped.frames, remaining: stepped.remaining });
          return stepped;
        });
        this.progress("wal-write");
        budget = done.next;
      }
    } catch (error) {
      trace.close(trace.open("store.maintenance", {}), error);
    } finally {
      disarm();
      this.pacing = false;
    }
  }
}
