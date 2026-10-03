import { EmbeddedError } from "../lib/error";
import { record } from "../lib/record";
import { getTimerTime } from "../lib/time";
import { failed } from "../runtime/connection";
import { Calls } from "./calls";
import type { Worker } from "./runtime";

export const RECOVERY_IDLE_MS = 20_000;
/** The actor's own deadline for one hosted call, unless its remote client names another. */
export const RECOVERY_CALL_MS = 30_000;
export const RECOVERY_POLL_MS = 1_000;

export type RecoveryLane = "pull" | "remote-start" | "wal-write";

export interface RecoveryOptions {
  idleMs?: number;
  callMs?: number;
  pollMs?: number;
}

interface Lane {
  armedAt: number;
  progressAt: number;
  /** Whether a silent transport already reconnected once for this hold; the next wedge is terminal. */
  reconnected: boolean;
}

type Interval = ReturnType<typeof setInterval>;

type RecoveryState =
  | { kind: "idle" }
  | { kind: "armed"; poll: Interval }
  | { kind: "suspect"; poll: Interval }
  | { kind: "closed" };

const LANES: readonly RecoveryLane[] = ["pull", "remote-start", "wal-write"];

const WASM_TRAP = /unreachable|out of bounds|null function|indirect call|panicked|RuntimeError/i;

interface TrapScope {
  addEventListener?: (type: string, listener: (event: unknown) => void) => void;
  removeEventListener?: (type: string, listener: (event: unknown) => void) => void;
}

/** The wasm trap an event on the worker global carries, if it is one. */
function trap(candidate: unknown): Error | undefined {
  const error =
    candidate instanceof Error
      ? candidate
      : typeof candidate === "string"
        ? new EmbeddedError("EMBEDDED_RUNTIME", candidate)
        : undefined;
  if (error === undefined) return undefined;
  const runtimeError = record(Reflect.get(globalThis, "WebAssembly"))?.RuntimeError;
  const isRuntimeError = typeof runtimeError === "function" && error instanceof runtimeError;
  return isRuntimeError || WASM_TRAP.test(error.message) ? error : undefined;
}

/**
 * One store instance's supervisor. `idle` holds no lane; `armed` polls while any lane is held;
 * `suspect` has told one wedge and stays quiet until that lane retries. A wedge behind a silent
 * transport reconnects once; any other wedge fails the page's local connection, abandons the
 * instance through `abandon`, and closes the recovery.
 *
 * It runs the store's maintenance as the store's own machine asks, with no timer: each step it
 * asks for is one store job, issued after the jobs already queued, so an author's job waits
 * behind at most one step. A commit's result names the first step; each step names the next;
 * and once a run of steps ends, one idle wake asks whether more work is worth a step.
 *
 * A Rust panic traps the wasm instance: the job that panicked never reports back, and the lanes
 * would read the silence as a wedge twenty seconds later. The trap surfaces on the worker global
 * first — on `error` or `unhandledrejection`, since the napi lane delivers store jobs on either
 * path — and is failed the moment it does, with the panic message the artifact wrote to stderr.
 */
export class Recovery {
  state: RecoveryState = { kind: "idle" };
  /** The hosted calls in flight: transport, which a lane waits on without being wedged. */
  readonly calls = new Calls();
  private readonly lanes: { [L in RecoveryLane]?: Lane } = {};
  private readonly idleMs: number;
  private callMs: number;
  private readonly pollMs: number;
  /** Whether a run of maintenance steps is under way, and whether the store changed since. */
  private pacing = false;
  private changedSince = false;
  private lastTransportActivityAt: number;
  private readonly unwatch: () => void;

  constructor(
    private readonly worker: Worker,
    private readonly abandon: (error: Error) => void,
    options: RecoveryOptions = {},
  ) {
    this.idleMs = options.idleMs ?? RECOVERY_IDLE_MS;
    this.callMs = options.callMs ?? RECOVERY_CALL_MS;
    this.pollMs = options.pollMs ?? RECOVERY_POLL_MS;
    this.lastTransportActivityAt = getTimerTime();
    this.unwatch = this.watch();
  }

  private watch(): () => void {
    const scope: TrapScope = globalThis;
    if (scope.addEventListener === undefined) return () => undefined;
    const onError = (event: unknown) => {
      const { error, message } = record(event) ?? {};
      const trapped = trap(error) ?? trap(message);
      if (trapped) this.trapped(trapped);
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

  private trapped(error: Error): void {
    if (this.state.kind === "closed") return;
    const stderr = this.worker.wasm?.stderr;
    this.fail(
      new EmbeddedError("EMBEDDED_RUNTIME", `embedded store panicked: ${stderr || error.message}`),
    );
  }

  /** Holds `lane` until the returned disarm runs; a lane already held keeps its older deadline. */
  arm(lane: RecoveryLane): () => void {
    if (this.state.kind === "closed" || this.lanes[lane] !== undefined) return () => undefined;
    const at = getTimerTime();
    const held: Lane = { armedAt: at, progressAt: at, reconnected: false };
    this.lanes[lane] = held;
    if (this.state.kind === "idle") {
      this.state = { kind: "armed", poll: setInterval(() => this.check(), this.pollMs) };
    }
    return () => {
      if (this.lanes[lane] !== held) return;
      this.lanes[lane] = undefined;
      this.settle();
    };
  }

  /** Ingress on `lane`: its deadline and the transport's liveness both move. */
  progress(lane: RecoveryLane): void {
    const held = this.lanes[lane];
    if (held !== undefined) held.progressAt = getTimerTime();
    this.active();
  }

  /** The socket opened, spoke, or was spoken to. */
  active(): void {
    this.lastTransportActivityAt = getTimerTime();
  }

  /** The actor sent `message`; a call it opens ends by the actor's own deadline for it. */
  sent(message: string): void {
    this.calls.sent(message, getTimerTime() + this.callMs);
    this.active();
  }

  /** The deployment sent `message`. */
  received(message: string): void {
    this.calls.received(message);
    this.active();
  }

  /** The socket went away with every call on it. */
  dropped(): void {
    this.calls.reset();
  }

  /** The actor's deadline for one hosted call, as its remote client was started with. */
  bound(callMs: number): void {
    this.callMs = callMs;
  }

  /** A WASM thread died: the instance is wedged wherever it was. */
  crashed(): void {
    this.suspect("wal-write");
  }

  /**
   * The store changed: `step`, a commit's maintenance, is the budget in frames of the step it
   * asks for, or 0. A run of steps already under way takes the change in; otherwise one starts,
   * with that step or an idle wake.
   */
  changed(step = 0): void {
    if (this.state.kind === "closed") return;
    if (this.pacing) {
      this.changedSince = true;
      return;
    }
    this.pacing = true;
    void this.pace(step);
  }

  close(): void {
    if (this.state.kind === "closed") return;
    if (this.state.kind !== "idle") clearInterval(this.state.poll);
    this.state = { kind: "closed" };
    for (const lane of LANES) this.lanes[lane] = undefined;
    this.unwatch();
  }

  private suspect(lane: RecoveryLane): void {
    if (this.state.kind === "closed") return;
    const held = this.lanes[lane];
    if (
      lane !== "wal-write" &&
      held !== undefined &&
      !held.reconnected &&
      getTimerTime() - this.lastTransportActivityAt >= this.idleMs
    ) {
      this.reconnect(held);
      return;
    }
    const context = this.worker.wasm?.stderr;
    this.fail(
      new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `embedded store instance wedged on ${lane} lane${context ? `: ${context}` : ""}`,
      ),
    );
  }

  /** Closes a silent socket once for `held`; the actor reconnects, and the lane starts afresh. */
  private reconnect(held: Lane): void {
    held.reconnected = true;
    held.armedAt = held.progressAt = getTimerTime();
    if (this.state.kind === "suspect") this.state = { kind: "armed", poll: this.state.poll };
    this.worker.remote.error("embedded remote replication offline; reconnecting");
    void this.worker.remote.transport.close();
  }

  private fail(error: Error): void {
    this.worker.page?.frame(failed(error));
    this.close();
    this.abandon(error);
  }

  /** Stops polling once no lane is held; a suspicion with no lane left has nothing to retry. */
  private settle(): void {
    if (this.state.kind === "idle" || this.state.kind === "closed") return;
    if (LANES.some((lane) => this.lanes[lane] !== undefined)) return;
    clearInterval(this.state.poll);
    this.state = { kind: "idle" };
  }

  /**
   * Tells a wedge on a lane that made no local progress for the idle deadline. A lane waiting on
   * a hosted call is waiting on the transport, which the actor's own deadline for the call bounds
   * and the connection reports; its idle deadline counts from the call's end. A call the actor
   * keeps past its own deadline is a dead actor's, and the lane is judged from that deadline.
   */
  private check(): void {
    if (this.state.kind !== "armed") return;
    const now = getTimerTime();
    const cutoff = now - this.idleMs;
    const due = this.calls.due;
    const waiting = due !== undefined && now < due;
    for (const lane of LANES) {
      const held = this.lanes[lane];
      if (held !== undefined && lane !== "wal-write" && waiting) {
        // A call waits on the transport, but a socket silent for the idle deadline is dead
        // whatever it carries: it reconnects, as a silent socket under any lane does.
        if (now - this.lastTransportActivityAt >= this.idleMs && !held.reconnected) {
          this.reconnect(held);
          return;
        }
        held.progressAt = now;
        continue;
      }
      if (held !== undefined && Math.max(held.armedAt, held.progressAt) <= cutoff) {
        this.state = { kind: "suspect", poll: this.state.poll };
        this.suspect(lane);
        return;
      }
    }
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
    } catch {
    } finally {
      disarm();
      this.pacing = false;
    }
  }
}
